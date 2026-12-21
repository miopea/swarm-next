//! Cheaper, visible coordination passes (ADR 0204).
//!
//! Three things, each bounded and owned by `AppState`:
//! - a ledger that lets a delivery pass asked for after a change stand down
//!   when a pass that began after that change has already finished;
//! - the timing of recent passes, for the dogfood panel;
//! - the reason each held delivery was last logged with, so a hold is logged
//!   when it starts or its reason changes, not on every pass.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;

use crate::{ApiError, AppState, authorize};

/// The operator's read of recent passes. Kept in memory: a restart starts it
/// empty, which the panel says rather than reading as no passes.
pub(super) async fn read(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(state.coordination_pass_summary()),
    )
        .into_response())
}

/// The most recent passes kept for timing. At the busiest rate measured, a
/// pass every few seconds, this covers well over an hour.
pub const MAX_PASS_RECORDS: usize = 2_048;
/// How far back the summary reads.
pub const PASS_WINDOW_SECONDS: i64 = 3_600;
/// Held deliveries remembered for logging. Reaching it forgets them all, so a
/// hold still waiting is logged once more; nothing is lost but a repeat line.
pub const MAX_HELD_REASONS: usize = 512;

/// Why a pass ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassKind {
    /// The supervisor's own interval.
    Tick,
    /// The supervisor, woken for a clarification.
    Wakeup,
    /// The supervisor, at the end of a pacing cooldown (ADR 0140).
    Deadline,
    /// A delivery pass after a call that may have changed something (ADR 0016).
    AfterChange,
}

impl PassKind {
    const ALL: [Self; 4] = [Self::Tick, Self::Wakeup, Self::Deadline, Self::AfterChange];
}

#[derive(Clone, Copy)]
struct PassRecord {
    kind: PassKind,
    ended_at: i64,
    millis: u32,
    /// Asked for, and stood down because a later pass had covered it.
    coalesced: bool,
}

/// How each kind of pass has run over the last hour.
#[derive(Debug, Serialize)]
pub struct PassSummary {
    pub window_seconds: i64,
    pub capacity: usize,
    /// When the oldest pass in the window ended. Passes older than the
    /// retained records are not counted, whatever the window says.
    pub oldest_at: Option<i64>,
    pub kinds: Vec<PassKindSummary>,
    /// The deterministic coordinator's steps since this API started, the one
    /// that has taken longest first. Not cut to the window: a step is named
    /// here to be found, and a slow one is slow on every pass.
    pub steps: Vec<PassStepSummary>,
}

/// How long one step of the deterministic coordinator has taken.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PassStepSummary {
    pub step: &'static str,
    pub runs: u64,
    pub total_ms: u64,
    pub max_ms: u32,
}

#[derive(Debug, Serialize)]
pub struct PassKindSummary {
    pub kind: PassKind,
    /// Passes that ran.
    pub passes: usize,
    /// Passes asked for and not run, because one that began later had finished.
    pub coalesced: usize,
    /// Nearest-rank percentiles of the passes that ran; none when none ran.
    pub p50_ms: Option<u32>,
    pub p90_ms: Option<u32>,
    pub max_ms: Option<u32>,
    pub total_ms: u64,
}

/// Times consecutive parts of a pass (`CoordinationPasses::clock`).
pub(crate) struct StepClock<'a> {
    passes: &'a CoordinationPasses,
    last: std::time::Instant,
}

impl StepClock<'_> {
    /// Records the time since the last lap, or since the clock started, as
    /// `step`, and starts the next lap.
    pub(crate) fn lap(&mut self, step: &'static str) {
        let now = std::time::Instant::now();
        self.passes.record_step(step, now - self.last);
        self.last = now;
    }
}

#[derive(Default)]
pub struct CoordinationPasses {
    started: AtomicU64,
    completed_through: AtomicU64,
    records: Mutex<VecDeque<PassRecord>>,
    /// One entry for each step the coordinator names, so it cannot grow.
    steps: Mutex<Vec<PassStepSummary>>,
    held: Mutex<HashMap<String, String>>,
}

impl CoordinationPasses {
    /// Read AFTER the caller's change has committed and BEFORE it waits for
    /// the delivery lock.
    pub(crate) fn ticket(&self) -> u64 {
        self.started.load(Ordering::SeqCst)
    }

    /// With the delivery lock held: whether a pass that began after `ticket`
    /// was taken has run to its end. That pass read the store after the
    /// caller's change, so it attempted everything this one would.
    pub(crate) fn covered(&self, ticket: u64) -> bool {
        self.completed_through.load(Ordering::SeqCst) > ticket
    }

    /// With the delivery lock held, before the pass reads anything.
    pub(crate) fn begin(&self) -> u64 {
        self.started.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// With the delivery lock still held, once the pass has run to its end. A
    /// pass that stopped early covers nobody.
    pub(crate) fn complete(&self, pass: u64) {
        self.completed_through.fetch_max(pass, Ordering::SeqCst);
    }

    pub(crate) fn record(&self, kind: PassKind, elapsed: Duration, now: i64) {
        self.push(PassRecord {
            kind,
            ended_at: now,
            millis: u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX),
            coalesced: false,
        });
    }

    /// One step of the deterministic coordinator, timed as it ran.
    pub(crate) fn record_step(&self, step: &'static str, elapsed: Duration) {
        let millis = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);
        let mut steps = self.steps.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = steps.iter_mut().find(|known| known.step == step) {
            known.runs += 1;
            known.total_ms += u64::from(millis);
            known.max_ms = known.max_ms.max(millis);
        } else {
            steps.push(PassStepSummary {
                step,
                runs: 1,
                total_ms: u64::from(millis),
                max_ms: millis,
            });
        }
    }

    /// A stopwatch over a run of steps: each `lap` records the time since
    /// the one before it under that lap's name.
    pub(crate) fn clock(&self) -> StepClock<'_> {
        StepClock {
            passes: self,
            last: std::time::Instant::now(),
        }
    }

    pub(crate) fn record_coalesced(&self, kind: PassKind, now: i64) {
        self.push(PassRecord {
            kind,
            ended_at: now,
            millis: 0,
            coalesced: true,
        });
    }

    fn push(&self, record: PassRecord) {
        let mut records = self.records.lock().unwrap_or_else(PoisonError::into_inner);
        if records.len() == MAX_PASS_RECORDS {
            records.pop_front();
        }
        records.push_back(record);
    }

    pub fn summary(&self, now: i64) -> PassSummary {
        let records = self.records.lock().unwrap_or_else(PoisonError::into_inner);
        let recent = records
            .iter()
            .filter(|record| record.ended_at > now - PASS_WINDOW_SECONDS)
            .copied()
            .collect::<Vec<_>>();
        drop(records);
        let kinds = PassKind::ALL
            .into_iter()
            .map(|kind| {
                let mut millis = recent
                    .iter()
                    .filter(|record| record.kind == kind && !record.coalesced)
                    .map(|record| record.millis)
                    .collect::<Vec<_>>();
                millis.sort_unstable();
                PassKindSummary {
                    kind,
                    passes: millis.len(),
                    coalesced: recent
                        .iter()
                        .filter(|record| record.kind == kind && record.coalesced)
                        .count(),
                    p50_ms: nearest_rank(&millis, 50),
                    p90_ms: nearest_rank(&millis, 90),
                    max_ms: millis.last().copied(),
                    total_ms: millis.iter().map(|value| u64::from(*value)).sum(),
                }
            })
            .collect();
        PassSummary {
            window_seconds: PASS_WINDOW_SECONDS,
            capacity: MAX_PASS_RECORDS,
            oldest_at: recent.iter().map(|record| record.ended_at).min(),
            kinds,
            steps: self.step_summary(),
        }
    }

    fn step_summary(&self) -> Vec<PassStepSummary> {
        let mut steps = self
            .steps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        steps.sort_by_key(|step| std::cmp::Reverse(step.total_ms));
        steps
    }

    /// Whether to log this hold: true when `subject` starts being held, and
    /// when the reason it is held for changes.
    pub(crate) fn hold_changed(&self, subject: &str, reason: &str) -> bool {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.get(subject).is_some_and(|last| last == reason) {
            return false;
        }
        if held.len() >= MAX_HELD_REASONS && !held.contains_key(subject) {
            held.clear();
        }
        held.insert(subject.to_owned(), reason.to_owned());
        true
    }

    /// The delivery went, so a later hold of the same subject is new.
    pub(crate) fn hold_ended(&self, subject: &str) {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(subject);
    }
}

fn nearest_rank(sorted: &[u32], percent: usize) -> Option<u32> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted.get(rank - 1).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HostClient, router};
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    /// ADR 0204 over the real state and route. Two calls that changed
    /// something while a pass was running share the next pass; a lone call
    /// later still runs its own. Only the operator reads the timings.
    #[tokio::test]
    async fn calls_queued_behind_one_pass_share_the_next() {
        let state = AppState::default()
            .with_terminal_host(HostClient::new("/unreachable/socket"), "secret");
        let running = state.coordination_delivery.lock().await;
        let queued = (0..2)
            .map(|_| {
                let state = state.clone();
                tokio::spawn(async move { state.deliver_coordination().await })
            })
            .collect::<Vec<_>>();
        // Each takes its ticket, then waits on the pass that is running.
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
        drop(running);
        for call in queued {
            call.await.unwrap();
        }
        state.deliver_coordination().await;

        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/v1/runtime/coordination-passes")
                    .header("authorization", "Bearer secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        let after_change = body["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "after_change")
            .unwrap();
        assert_eq!(after_change["passes"], 2, "{body}");
        assert_eq!(after_change["coalesced"], 1, "{body}");
        assert_eq!(body["capacity"], MAX_PASS_RECORDS, "{body}");

        let anonymous = router(state)
            .oneshot(
                Request::builder()
                    .uri("/api/v1/runtime/coordination-passes")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    }

    /// ADR 0204: a pass that stops before attempting every queue covers no
    /// caller. Calls queued behind it run their own pass rather than trusting
    /// one that never read past its failure.
    #[tokio::test]
    async fn a_pass_that_stopped_early_covers_no_one() {
        let state = AppState::default();
        let running = state.coordination_delivery.lock().await;
        let queued = (0..2)
            .map(|_| {
                let state = state.clone();
                tokio::spawn(async move {
                    state
                        .coordinate_with(Some(PassKind::AfterChange), || async { false })
                        .await;
                })
            })
            .collect::<Vec<_>>();
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
        drop(running);
        for call in queued {
            call.await.unwrap();
        }
        let summary = state.coordination_pass_summary();
        let after_change = summary
            .kinds
            .iter()
            .find(|row| row.kind == PassKind::AfterChange)
            .unwrap();
        assert_eq!(after_change.passes, 2, "{summary:?}");
        assert_eq!(after_change.coalesced, 0, "{summary:?}");
    }

    /// ADR 0204: a pass asked for after a change stands down only when a pass
    /// that began after it asked has finished, never for one already running
    /// when it asked, and never for one that stopped early.
    /// Laps time consecutive parts: each records only its own stretch.
    #[test]
    fn each_lap_records_only_the_time_since_the_one_before_it() {
        let passes = CoordinationPasses::default();
        let mut clock = passes.clock();
        std::thread::sleep(Duration::from_millis(30));
        clock.lap("first");
        clock.lap("second");
        let steps = passes.summary(0).steps;
        let millis = |name: &str| {
            steps
                .iter()
                .find(|step| step.step == name)
                .map(|step| step.total_ms)
                .unwrap()
        };
        assert!(millis("first") >= 30, "{steps:?}");
        assert!(millis("second") < 30, "{steps:?}");
    }

    /// A slow pass names its slow step: each step adds up under its own name,
    /// and the one that has taken longest is read first.
    #[test]
    fn each_step_adds_up_under_its_own_name_and_the_slowest_reads_first() {
        let passes = CoordinationPasses::default();
        passes.record_step("observe_due_work", Duration::from_millis(40));
        passes.record_step("nudge_resting_holders", Duration::from_millis(900));
        passes.record_step("nudge_resting_holders", Duration::from_millis(1_300));
        passes.record_step("observe_due_work", Duration::from_millis(10));
        assert_eq!(
            passes.summary(0).steps,
            vec![
                PassStepSummary {
                    step: "nudge_resting_holders",
                    runs: 2,
                    total_ms: 2_200,
                    max_ms: 1_300,
                },
                PassStepSummary {
                    step: "observe_due_work",
                    runs: 2,
                    total_ms: 50,
                    max_ms: 40,
                },
            ]
        );
    }

    #[test]
    fn only_a_later_finished_pass_covers_a_change() {
        let passes = CoordinationPasses::default();
        let running = passes.begin();
        let asked_during = passes.ticket();
        passes.complete(running);
        assert!(
            !passes.covered(asked_during),
            "a pass already running may have read the store before the change"
        );
        let later = passes.begin();
        assert!(!passes.covered(asked_during), "begun is not finished");
        passes.complete(later);
        assert!(passes.covered(asked_during));

        let asked = passes.ticket();
        let _stopped_early = passes.begin();
        assert!(
            !passes.covered(asked),
            "a pass that did not reach its end covers nobody"
        );
    }

    /// ADR 0204: a hold is logged when it starts and when its reason changes,
    /// once more after its delivery goes, and the record stays bounded.
    #[test]
    fn a_hold_is_logged_once_per_reason() {
        let passes = CoordinationPasses::default();
        assert!(passes.hold_changed("decision:a", "ProviderBusy"));
        assert!(!passes.hold_changed("decision:a", "ProviderBusy"));
        assert!(passes.hold_changed("decision:a", "RecentDelivery"));
        assert!(!passes.hold_changed("decision:a", "RecentDelivery"));
        assert!(passes.hold_changed("decision:b", "ProviderBusy"));
        passes.hold_ended("decision:a");
        assert!(passes.hold_changed("decision:a", "RecentDelivery"));

        for index in 0..MAX_HELD_REASONS * 2 {
            passes.hold_changed(&format!("outcome:{index}"), "ProviderBusy");
        }
        assert!(
            passes.held.lock().unwrap().len() <= MAX_HELD_REASONS,
            "the record never outgrows its bound"
        );
    }

    /// ADR 0204: the summary reads the last hour by kind, keeps stood-down
    /// passes apart from timed ones, and never holds more than its bound.
    #[test]
    fn the_summary_times_each_kind_over_the_last_hour() {
        let passes = CoordinationPasses::default();
        let now = 10_000;
        passes.record(
            PassKind::Tick,
            Duration::from_millis(900),
            now - PASS_WINDOW_SECONDS,
        );
        for millis in [10, 20, 30, 40, 50, 60, 70, 80, 90, 100] {
            passes.record(
                PassKind::AfterChange,
                Duration::from_millis(millis),
                now - 5,
            );
        }
        passes.record_coalesced(PassKind::AfterChange, now - 4);
        passes.record(PassKind::Deadline, Duration::from_millis(1_200), now - 3);

        let summary = passes.summary(now);
        let kind = |kind| summary.kinds.iter().find(|row| row.kind == kind).unwrap();
        assert_eq!(
            kind(PassKind::Tick).passes,
            0,
            "an hour old is outside the window"
        );
        let after = kind(PassKind::AfterChange);
        assert_eq!((after.passes, after.coalesced), (10, 1));
        assert_eq!(
            (after.p50_ms, after.p90_ms, after.max_ms),
            (Some(50), Some(90), Some(100))
        );
        assert_eq!(after.total_ms, 550);
        assert_eq!(kind(PassKind::Deadline).max_ms, Some(1_200));
        assert_eq!(kind(PassKind::Wakeup).p50_ms, None, "no passes, no timing");
        assert_eq!(summary.oldest_at, Some(now - 5));

        for _ in 0..MAX_PASS_RECORDS + 10 {
            passes.record(PassKind::Tick, Duration::from_millis(1), now);
        }
        assert_eq!(passes.records.lock().unwrap().len(), MAX_PASS_RECORDS);
    }
}
