//! Spare workers: the hold on waking them, standing them down, and the
//! operator's limits (ADR 0250).
//!
//! The rule is the domain's ([`swarm_domain::spare_wake`]). The plan's usage
//! is held in memory (ADR 0238), so the hold is decided here, where both the
//! reading and the store are, and handed to the store as the workers it holds.
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use swarm_domain::{SpareWorkerLimits, WeeklyUsage, WorkerId, spare_wake, stand_down_usage};
use swarm_persistence::{SpareWorker, TaskStore};

use crate::{ApiError, AppState, authorize, task_store, task_store_error, unix_timestamp};

/// The plan's weekly window as a worker's status line last gave it.
pub(crate) async fn weekly_usage(state: &AppState) -> Option<WeeklyUsage> {
    let held = state.plan_usage.read().await;
    held.as_ref().and_then(|usage| {
        usage.seven_day.map(|window| WeeklyUsage {
            used_percent: window.used_percent,
            read_at: usage.read_at,
            resets_at: window.resets_at,
        })
    })
}

/// Why `spare` is not woken now, or `None` when it may be.
fn hold(
    spare: &SpareWorker,
    usage: Option<WeeklyUsage>,
    limits: SpareWorkerLimits,
    now: i64,
) -> Option<String> {
    spare_wake(&spare.facts, usage, limits, now)
        .err()
        .map(|hold| hold.message(&spare.facts, now))
}

/// Why Swarm will not start `worker` now, or `None` when nothing holds it:
/// nobody put it to sleep (ADR 0295), and it is a main worker or a spare one
/// every condition allows. Queen's start and the operator's Start end a sleep
/// before they ask.
///
/// # Errors
/// Returns the store's failure.
pub(crate) async fn start_refusal(
    state: &AppState,
    store: &TaskStore,
    worker: WorkerId,
) -> Result<Option<String>, ApiError> {
    start_refusal_at(state, store, worker, unix_timestamp()).await
}

async fn start_refusal_at(
    state: &AppState,
    store: &TaskStore,
    worker: WorkerId,
    now: i64,
) -> Result<Option<String>, ApiError> {
    if let Some(sleep) = store
        .worker_sleep(worker)
        .map_err(|error| task_store_error(&error))?
    {
        return Ok(Some(format!("{}.", sleep.held_because())));
    }
    let Some(spare) = store
        .spare_worker(worker, now)
        .map_err(|error| task_store_error(&error))?
    else {
        return Ok(None);
    };
    let limits = store
        .spare_worker_limits()
        .map_err(|error| task_store_error(&error))?;
    Ok(hold(&spare, weekly_usage(state).await, limits, now)
        .map(|reason| format!("{} is a spare worker: {reason}.", spare.name)))
}

/// The workers whose wakes this pass holds: the spare workers Swarm holds,
/// and the workers Queen or the operator put to sleep (ADR 0295). Each held
/// wake is recorded where Queen and the operator see it, saying why; a wake
/// no longer held is cleared.
///
/// # Errors
/// Returns the store's failure. The caller then wakes nobody this pass.
pub(crate) async fn held_this_pass(
    state: &AppState,
    store: &TaskStore,
    now: i64,
) -> Result<Vec<WorkerId>, ApiError> {
    let mut held = store
        .worker_sleeps()
        .map_err(|error| task_store_error(&error))?
        .into_iter()
        .filter(|sleep| !sleep.standing_down)
        .map(|sleep| {
            (
                sleep.worker_id,
                format!("{}. The work waits for it.", sleep.held_because()),
            )
        })
        .collect::<Vec<_>>();
    for (spare, reason) in holds(state, store, now).await? {
        if held.iter().any(|(worker, _)| *worker == spare.worker_id) {
            continue;
        }
        held.push((
            spare.worker_id,
            format!(
                "{} is a spare worker, so it is not woken for this work: {reason}. The work waits for it; assigning it to {} has it done sooner.",
                spare.name, spare.facts.main_worker
            ),
        ));
    }
    store
        .reconcile_held_spare_wakes(&held, now)
        .map_err(|error| task_store_error(&error))?;
    Ok(held.into_iter().map(|(worker, _)| worker).collect())
}

/// The spare workers Swarm holds at `now`. Reads, and records nothing.
///
/// # Errors
/// Returns the store's failure.
pub(crate) async fn held_workers(
    state: &AppState,
    store: &TaskStore,
    now: i64,
) -> Result<Vec<WorkerId>, ApiError> {
    Ok(holds(state, store, now)
        .await?
        .into_iter()
        .map(|(spare, _)| spare.worker_id)
        .collect())
}

/// Every spare worker held at `now`, with why.
async fn holds(
    state: &AppState,
    store: &TaskStore,
    now: i64,
) -> Result<Vec<(SpareWorker, String)>, ApiError> {
    let limits = store
        .spare_worker_limits()
        .map_err(|error| task_store_error(&error))?;
    let usage = weekly_usage(state).await;
    Ok(store
        .spare_workers(now)
        .map_err(|error| task_store_error(&error))?
        .into_iter()
        .filter_map(|spare| hold(&spare, usage, limits, now).map(|reason| (spare, reason)))
        .collect())
}

/// Keeps the list of spare workers Swarm would refuse to wake at `now`, which
/// decides whose a queue past its limit is (ADR 0273): the same rule that
/// refuses the wake. A pass that cannot read it leaves the last list standing.
pub(crate) async fn record_held(state: &AppState, store: &TaskStore, now: i64) {
    let held = match held_workers(state, store, now).await {
        Ok(held) => held,
        Err(error) => {
            tracing::warn!(message = %error.message, "held spare workers could not be read; whose their queues are stays as it was");
            return;
        }
    };
    match store.set_held_spare_workers(&held) {
        Ok(true) => state.control_room_notify.notify_waiters(),
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(message = %error, "held spare workers could not be recorded; whose their queues are stays as it was");
        }
    }
}

/// The resting spare workers to stand down at `now`, and why; empty while a
/// trusted reading of the plan's weekly usage is at or under the operator's
/// stand-down limit. An unknown reading stops nobody. Resting is running
/// with no Active work.
fn standing_down(
    store: &TaskStore,
    usage: Option<WeeklyUsage>,
    now: i64,
) -> Result<(String, Vec<SpareWorker>), swarm_persistence::TaskStoreError> {
    let limits = store.spare_worker_limits()?;
    let Some(used) = stand_down_usage(usage, now, limits) else {
        return Ok((String::new(), Vec::new()));
    };
    let resting = store
        .spare_workers(now)?
        .into_iter()
        .filter(|spare| spare.running && !spare.holds_active)
        .collect();
    Ok((
        format!(
            "The plan's weekly usage is at {used}%, above the {}% at which resting spare workers stand down.",
            limits.stand_down_above_percent
        ),
        resting,
    ))
}

/// Stands down the resting spare workers [`standing_down`] names, the same
/// way the operator's Stop button does.
pub(crate) async fn stand_down_above_limit(state: &AppState) {
    let Ok(store) = task_store(state) else {
        return;
    };
    let now = unix_timestamp();
    let (reason, resting) = match standing_down(store, weekly_usage(state).await, now) {
        Ok(chosen) => chosen,
        Err(error) => {
            tracing::warn!(message = %error, "spare workers could not be read to stand down");
            return;
        }
    };
    for spare in resting {
        // Read again at the last moment: work that went Active since the
        // list was read is not interrupted.
        let still_resting = store
            .spare_worker(spare.worker_id, now)
            .is_ok_and(|now| now.is_some_and(|now| now.running && !now.holds_active));
        if !still_resting {
            continue;
        }
        match crate::workers::stand_worker_down(state, spare.worker_id, Some((&reason, "swarm")))
            .await
        {
            Ok(_) => tracing::info!(
                worker_id = %spare.worker_id,
                worker = %spare.name,
                reason,
                "stood a resting spare worker down above the usage limit"
            ),
            Err(error) => tracing::warn!(
                worker_id = %spare.worker_id,
                message = %error.message,
                "a resting spare worker could not be stood down"
            ),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetLimitsRequest {
    run_below_percent: u8,
    stand_down_above_percent: u8,
}

/// The operator's two numbers for spare workers.
pub(super) async fn limits(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let limits = task_store(&state)?
        .spare_worker_limits()
        .map_err(|error| task_store_error(&error))?;
    Ok(Json(limits).into_response())
}

/// The operator changing them. Raising them lets Swarm spend more of the
/// operator's plan, so it needs the operator's own credential: a worker on
/// this machine must not be able to.
pub(super) async fn set_limits(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetLimitsRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let limits =
        SpareWorkerLimits::new(request.run_below_percent, request.stand_down_above_percent)
            .map_err(|error| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_spare_worker_limits",
                    error.to_string(),
                )
            })?;
    let limits = task_store(&state)?
        .set_spare_worker_limits(limits, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(Json(limits).into_response())
}

#[cfg(test)]
mod tests {
    use swarm_domain::{OrderEnd, OrderKind, ProviderKind, TaskActivityActor, TaskState};
    use swarm_terminal::{PlanUsage, PlanUsageWindow};

    use super::*;

    const REPOSITORY: &str = "/projects/petal/.git";

    struct Petal {
        store: TaskStore,
        state: AppState,
        queen: TaskActivityActor,
        main: WorkerId,
        spare: WorkerId,
    }

    fn petal() -> Petal {
        let store = TaskStore::in_memory().unwrap();
        let queen = TaskActivityActor::worker(store.ensure_queen("/projects/hive").unwrap().id);
        let mut ids = Vec::new();
        for (name, position) in [("Petal", 1), ("Petal 2", 2)] {
            let worker = store
                .create_worker(
                    name,
                    ProviderKind::ClaudeCode,
                    "/projects/petal",
                    false,
                    position,
                )
                .unwrap();
            store
                .set_worker_repository(worker.id, Some(REPOSITORY))
                .unwrap();
            ids.push(worker.id);
        }
        Petal {
            state: AppState::default().with_task_store(store.clone()),
            store,
            queen,
            main: ids[0],
            spare: ids[1],
        }
    }

    async fn weekly(state: &AppState, used_percent: u8, read_at: i64) {
        *state.plan_usage.write().await = Some(PlanUsage {
            read_at,
            five_hour: None,
            seven_day: Some(PlanUsageWindow {
                used_percent,
                resets_at: read_at + 3 * 24 * 3600,
            }),
            account: None,
            plan: None,
        });
    }

    /// Shares a Ready task with the repository: its queue head from now.
    fn queued(petal: &Petal) {
        let task = petal
            .store
            .create_task("Queued work", "/projects/petal")
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        petal
            .store
            .route_task_as(task.id, petal.main, None, &petal.queen)
            .unwrap();
        assert!(petal.store.task_is_shared(task.id).unwrap());
    }

    /// The operator's rulings of 2026-12-11, one hold at a time: the main
    /// worker is never held, and a spare one starts only for a late head, with
    /// no order and usage under the limit.
    #[tokio::test]
    async fn queen_starts_a_spare_worker_only_when_every_condition_allows() {
        let petal = petal();
        let at = unix_timestamp();
        let late = at + 3 * 3600;
        let refusal = |worker, now| start_refusal_at(&petal.state, &petal.store, worker, now);
        assert_eq!(refusal(petal.main, at).await.unwrap(), None);

        let empty = refusal(petal.spare, at).await.unwrap().unwrap();
        assert!(empty.starts_with("Petal 2 is a spare worker: "), "{empty}");
        assert!(empty.contains("nothing waits"), "{empty}");

        queued(&petal);
        let early = refusal(petal.spare, at + 30 * 60).await.unwrap().unwrap();
        assert!(
            early.contains("only once the head has waited 120 minutes"),
            "{early}"
        );

        let unread = refusal(petal.spare, late).await.unwrap().unwrap();
        assert!(unread.contains("no worker has read"), "{unread}");

        weekly(&petal.state, 75, late).await;
        let spent = refusal(petal.spare, late).await.unwrap().unwrap();
        assert!(spent.contains("at 75%"), "{spent}");

        weekly(&petal.state, 50, late).await;
        assert_eq!(refusal(petal.spare, late).await.unwrap(), None);

        petal
            .store
            .record_operator_order(
                "No spare workers until the system is shown to work",
                OrderEnd::UntilLifted,
                Some(OrderKind::NoSpareWorkers),
                at,
            )
            .unwrap();
        let ordered = refusal(petal.spare, late).await.unwrap().unwrap();
        assert!(ordered.contains("an order from the operator"), "{ordered}");
        assert_eq!(
            refusal(petal.main, late).await.unwrap(),
            None,
            "the order holds spare workers only"
        );
    }

    /// ADR 0288: the board's Lift button sends one request with the operator's
    /// credential. Once it lands, a spare worker the order held can be woken.
    #[tokio::test]
    async fn one_lift_press_on_the_board_frees_a_spare_worker_the_order_held() {
        use axum::{
            body::Body,
            http::{Method, Request},
        };
        use tower::ServiceExt;

        let petal = petal();
        let at = unix_timestamp();
        let late = at + 3 * 3600;
        queued(&petal);
        weekly(&petal.state, 50, late).await;
        let order = petal
            .store
            .record_operator_order(
                "No spare workers until the system is shown to work",
                OrderEnd::UntilLifted,
                Some(OrderKind::NoSpareWorkers),
                at,
            )
            .unwrap();
        let held = start_refusal_at(&petal.state, &petal.store, petal.spare, late)
            .await
            .unwrap()
            .unwrap();
        assert!(held.contains("an order from the operator"), "{held}");

        let board = crate::router(
            AppState::default()
                .with_terminal_host(crate::HostClient::new("/unreachable/socket"), "secret")
                .with_task_store(petal.store.clone()),
        );
        let press = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/operator-orders/{}/lift", order.id))
            .header("authorization", "Bearer secret")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            board.oneshot(press).await.unwrap().status(),
            axum::http::StatusCode::OK
        );
        assert_eq!(
            start_refusal_at(&petal.state, &petal.store, petal.spare, late)
                .await
                .unwrap(),
            None,
            "nothing else holds it"
        );
    }

    /// ADR 0273: the recorded list is the workers the wake is refused for, so
    /// an order, and usage past the limit, each put the spare worker on it, and
    /// lifting the last of them takes it off. The main worker is never on it.
    #[tokio::test]
    async fn the_held_list_is_the_workers_whose_wake_is_refused() {
        let petal = petal();
        queued(&petal);
        let late = unix_timestamp() + 3 * 3600;
        // Setting the list it already is changes nothing, which reads it.
        let recorded =
            |expected: &[WorkerId]| !petal.store.set_held_spare_workers(expected).unwrap();
        assert!(recorded(&[]));

        weekly(&petal.state, 50, late).await;
        record_held(&petal.state, &petal.store, late).await;
        assert!(recorded(&[]), "nothing holds the wake");

        weekly(&petal.state, 75, late).await;
        record_held(&petal.state, &petal.store, late).await;
        assert!(recorded(&[petal.spare]), "usage holds it");

        weekly(&petal.state, 50, late).await;
        let order = petal
            .store
            .record_operator_order(
                "No spare workers until the system is shown to work",
                OrderEnd::UntilLifted,
                Some(OrderKind::NoSpareWorkers),
                late,
            )
            .unwrap();
        record_held(&petal.state, &petal.store, late).await;
        assert!(recorded(&[petal.spare]), "the order holds it");

        petal.store.lift_operator_order(order.id, late).unwrap();
        record_held(&petal.state, &petal.store, late).await;
        assert!(recorded(&[]), "lifted, the wake is allowed again");
    }

    /// Above 85%, the resting spare workers stand down: running, with no
    /// Active work. A main worker, a spare one mid-task and an unknown
    /// reading are left alone.
    #[test]
    fn only_resting_spare_workers_stand_down_and_only_above_the_limit() {
        let petal = petal();
        let third = petal
            .store
            .create_worker(
                "Petal 3",
                ProviderKind::ClaudeCode,
                "/projects/petal",
                false,
                3,
            )
            .unwrap();
        petal
            .store
            .set_worker_repository(third.id, Some(REPOSITORY))
            .unwrap();
        let mut sessions = Vec::new();
        for worker in [petal.main, petal.spare, third.id] {
            let session = swarm_domain::WorkerSessionId::new();
            petal.store.bind_worker_session(worker, session).unwrap();
            sessions.push(session);
        }
        let task = petal
            .store
            .create_task("Mid-task", "/projects/petal")
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        petal.store.assign_task(task.id, sessions[2]).unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        let at = unix_timestamp();
        let reading = |used_percent| {
            Some(WeeklyUsage {
                used_percent,
                read_at: at,
                resets_at: at + 3600,
            })
        };
        let chosen = |usage| {
            standing_down(&petal.store, usage, at)
                .unwrap()
                .1
                .into_iter()
                .map(|spare| spare.worker_id)
                .collect::<Vec<_>>()
        };

        assert!(chosen(reading(85)).is_empty(), "at the limit, nobody");
        assert!(chosen(None).is_empty(), "unknown stops nobody");
        assert_eq!(
            chosen(reading(86)),
            vec![petal.spare],
            "not the main worker, and not the spare one mid-task"
        );
        let (reason, _) = standing_down(&petal.store, reading(86), at).unwrap();
        assert!(reason.contains("86%") && reason.contains("85%"), "{reason}");
    }

    /// Both real start paths hold a spare worker: Queen's start refuses it
    /// with the reason, and a claimed assignment wake waits rather than
    /// reaching the engine. No engine is configured here, so reaching it would
    /// fail instead of returning a hold.
    #[tokio::test]
    async fn queens_start_and_a_claimed_wake_both_hold_a_spare_worker() {
        let mut petal = petal();
        petal.state.test_start_admission = Some(crate::runtime::CoordinatorStartAdmission::Allowed);
        let refused = crate::worker_runtime::start_queen_worker_process(
            &petal.state,
            petal.spare,
            swarm_terminal::TerminalSize::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.code, "spare_worker_held");
        assert!(
            refused
                .message
                .starts_with("Petal 2 is a spare worker: nothing waits"),
            "{}",
            refused.message
        );

        let task = petal
            .store
            .create_task("Pinned to the spare worker", "/projects/petal")
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        petal
            .store
            .assign_task_to_worker_as(task.id, petal.spare, &petal.queen)
            .unwrap();
        // Claimed as though nothing held it, as a claim made just before an
        // order was recorded would be.
        let wake = petal
            .store
            .claim_coordinator_worker_wakes(unix_timestamp(), &[])
            .unwrap()
            .remove(0);
        let started = crate::worker_runtime::start_coordinator_worker_process(
            &petal.state,
            &wake,
            swarm_terminal::TerminalSize::default(),
        )
        .await
        .unwrap();
        assert!(started.is_none(), "held under lifecycle ownership");
    }

    /// Work assigned to a sleeping spare worker is not woken for while held,
    /// and the wake says why on the board instead of sitting silent.
    ///
    /// A pass claims one wake, the oldest. The held one is oldest here, and
    /// the main worker's wake behind it is still attempted in the same pass.
    /// No engine is configured, so that attempt ends uncertain, which is how
    /// this test sees it was made.
    #[tokio::test]
    async fn a_held_assignment_wake_is_recorded_and_not_attempted() {
        let mut petal = petal();
        petal.state.test_start_admission = Some(crate::runtime::CoordinatorStartAdmission::Allowed);
        let task = petal
            .store
            .create_task("Pinned to the spare worker", "/projects/petal")
            .unwrap();
        petal
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        petal
            .store
            .assign_task_to_worker_as(task.id, petal.spare, &petal.queen)
            .unwrap();
        let fern = petal
            .store
            .create_worker("Fern", ProviderKind::ClaudeCode, "/projects/fern", false, 3)
            .unwrap();
        let behind = petal
            .store
            .create_task("Assigned after it, to a main worker", "/projects/fern")
            .unwrap();
        petal
            .store
            .transition_task(behind.id, TaskState::Ready)
            .unwrap();
        petal
            .store
            .assign_task_to_worker_as(behind.id, fern.id, &petal.queen)
            .unwrap();

        petal
            .state
            .run_deterministic_worker_wakes(
                &petal.store,
                crate::runtime::CoordinatorStartAdmission::Allowed,
            )
            .await;

        let held = petal
            .store
            .standing_coordinator_refusals(unix_timestamp(), 0)
            .unwrap()
            .into_iter()
            .filter(|refusal| refusal.kind == swarm_persistence::REFUSAL_SPARE_WAKE_HELD)
            .collect::<Vec<_>>();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].subject, format!("wake:{}", task.id));
        assert!(
            held[0].reason.starts_with("Petal 2 is a spare worker")
                && held[0].reason.contains("assigning it to Petal"),
            "{}",
            held[0].reason
        );
        let still_queued = petal
            .store
            .claim_coordinator_worker_wakes(unix_timestamp(), &[])
            .unwrap();
        assert_eq!(still_queued.len(), 1, "held, not attempted or dropped");
        assert_eq!(still_queued[0].task_id, task.id);
        assert!(
            petal
                .store
                .standing_coordinator_refusals(unix_timestamp(), 0)
                .unwrap()
                .iter()
                .any(
                    |refusal| refusal.kind == swarm_persistence::REFUSAL_WAKE_UNCERTAIN
                        && refusal.subject == format!("wake:{}", behind.id)
                ),
            "the wake behind the held one was attempted in the same pass"
        );
    }

    /// Answering a card a held spare worker filed does not start it: the
    /// answer waits for its next run (ADR 0252). The same answer on the main
    /// worker's card is still a wake. No engine is reachable here, so an
    /// attempted wake leaves an error on the worker, which is how this test
    /// sees it was made.
    #[tokio::test]
    async fn answering_a_held_spare_workers_card_does_not_wake_it() {
        use tower::ServiceExt as _;
        let petal = petal();
        let state = AppState::default()
            .with_terminal_host(
                swarm_terminal::HostClient::new("/unreachable/terminal.sock"),
                "secret",
            )
            .with_task_store(petal.store.clone());
        let actions = vec!["Go ahead".to_owned()];
        for worker in [petal.spare, petal.main] {
            let card = petal
                .store
                .create_decision_request(&swarm_persistence::NewDecisionRequest {
                    requesting_worker_id: worker,
                    task_id: None,
                    kind: swarm_domain::DecisionRequestKind::Approval,
                    urgency: swarm_domain::DecisionUrgency::Normal,
                    title: "Go ahead?",
                    summary: "Whether to go ahead with the change.",
                    reason: "It is ready",
                    risk: "",
                    evidence: "",
                    suggested_action: "Go ahead",
                    allowed_actions: &actions,
                    operator_actions: &[],
                    questions: &[],
                    deadline: None,
                    requested_command: None,
                    requested_script: None,
                })
                .unwrap();
            let answered = crate::router(state.clone())
                .oneshot(
                    axum::http::Request::builder()
                        .method("PATCH")
                        .uri(format!("/api/v1/decisions/{}/resolution", card.id))
                        .header("authorization", "Bearer secret")
                        .header("content-type", "application/json")
                        .body(axum::body::Body::from(r#"{"action":"Go ahead","note":""}"#))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(answered.status(), StatusCode::OK);
        }
        let errors = state.worker_errors.read().await;
        assert!(
            !errors.contains_key(&petal.spare),
            "the held spare worker was not started"
        );
        assert!(
            errors.contains_key(&petal.main),
            "the main worker's wake was attempted"
        );
    }

    /// A message waiting for a sleeping spare worker Swarm holds does not wake
    /// it; the same wait for the main worker still does (ADR 0252).
    #[tokio::test]
    async fn a_waiting_message_wakes_the_main_worker_and_not_a_held_spare_one() {
        let petal = petal();
        let sent_at = unix_timestamp() - 11 * 60;
        for worker in [petal.main, petal.spare] {
            let task = petal
                .store
                .create_task("Under review", "/projects/petal")
                .unwrap();
            petal
                .store
                .transition_task(task.id, TaskState::Ready)
                .unwrap();
            petal.store.assign_task_to_worker(task.id, worker).unwrap();
            petal
                .store
                .transition_task(task.id, TaskState::Active)
                .unwrap();
            petal
                .store
                .transition_task(task.id, TaskState::Review)
                .unwrap();
            petal
                .store
                .send_task_message(
                    task.id,
                    swarm_persistence::MessageEnd::queen(),
                    swarm_persistence::MessageEnd::worker(worker),
                    "Which SHA?",
                    sent_at,
                )
                .unwrap();
        }
        petal
            .state
            .observe_workers_owed_a_delivery(&petal.store)
            .await;
        assert!(petal.store.worker_revival_pending(petal.main).unwrap());
        assert!(
            !petal.store.worker_revival_pending(petal.spare).unwrap(),
            "held: the message waits for its next run"
        );
    }

    /// ADR 0295: a worker Queen put to sleep is not started by Swarm's own
    /// wakes, though it is the main worker Swarm would otherwise always wake.
    /// A revival recorded in the moment before the sleep, as happened when
    /// one was recorded in the same second, does not bring it back; Queen's
    /// start ending the sleep frees it again.
    #[tokio::test]
    async fn a_worker_put_to_sleep_is_held_until_queen_wakes_it() {
        let petal = petal();
        petal
            .store
            .record_worker_revival_intents(&[petal.main], unix_timestamp())
            .unwrap();
        assert!(
            petal
                .store
                .put_worker_to_sleep(
                    petal.main,
                    swarm_persistence::SleepBy::Queen,
                    Some("Under 15 shared tasks."),
                    unix_timestamp(),
                )
                .unwrap()
        );

        let revived = crate::worker_runtime::revive_worker_process(
            &petal.state,
            petal.main,
            swarm_terminal::TerminalSize::default(),
        )
        .await
        .unwrap();
        assert!(revived.is_none());
        assert!(
            !petal.store.worker_revival_pending(petal.main).unwrap(),
            "the intent is cleared, not left to fire later"
        );
        let refusal = start_refusal(&petal.state, &petal.store, petal.main)
            .await
            .unwrap()
            .unwrap();
        assert!(
            refusal.contains("Petal is asleep. Queen put it to sleep at ")
                && refusal.contains("Under 15 shared tasks."),
            "{refusal}"
        );
        assert!(
            held_this_pass(&petal.state, &petal.store, unix_timestamp())
                .await
                .unwrap()
                .contains(&petal.main),
            "a wake queued for its work before the sleep waits too"
        );

        assert!(petal.store.end_worker_sleep(petal.main).unwrap());
        assert_eq!(
            start_refusal(&petal.state, &petal.store, petal.main)
                .await
                .unwrap(),
            None,
            "a main worker nobody put to sleep is never held"
        );
    }
}
