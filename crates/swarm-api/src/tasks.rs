use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use swarm_domain::{TaskDetailsUpdate, TaskId, TaskPriority, TaskState, WorkerId};
use swarm_persistence::{
    MAX_OPEN_TASKS_PER_ORDER, MAX_TASK_ACTIVITY_NOTE_BYTES, MAX_TASK_ACTIVITY_PAGE, TaskStoreError,
};

use super::{
    ApiError, AppState, application_error, authorize, parse_task_id, task_service, task_store,
    task_store_error,
};

#[derive(Debug, Deserialize)]
pub(super) struct CreateTaskRequest {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    priority: TaskPriority,
    workspace: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TransitionTaskRequest {
    state: TaskState,
    #[serde(default)]
    note: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct AssignTaskRequest {
    worker_id: Option<WorkerId>,
    /// The board's "Shared" choice: route to the worker's repository rather
    /// than pin the task to that worker (ADR 0198).
    #[serde(default)]
    shared: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrerequisiteRequest {
    prerequisite_id: TaskId,
    operation: swarm_domain::PrerequisiteOperation,
    reason: String,
}

pub(super) async fn change_prerequisite(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<PrerequisiteRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let change = swarm_domain::TaskPrerequisiteChange {
        task_id: parse_task_id(&task_id)?,
        prerequisite_id: request.prerequisite_id,
        operation: request.operation,
        reason: request.reason,
        whole_release: false,
    };
    let task = task_service(&state)?
        .change_operator_task_prerequisite(&change, crate::unix_timestamp())
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(task)).into_response())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadLinkRequest {
    readable_task_id: TaskId,
    operation: swarm_domain::ReadLinkOperation,
    reason: String,
}

/// The operator lets a task's worker read another task (ADR 0182).
pub(super) async fn change_read_link(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<ReadLinkRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let change = swarm_domain::TaskReadLinkChange {
        task_id: parse_task_id(&task_id)?,
        readable_task_id: request.readable_task_id,
        operation: request.operation,
        reason: request.reason,
    };
    let links = task_service(&state)?
        .change_operator_task_read_link(&change, crate::unix_timestamp())
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "read_links": links })),
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
pub(super) struct TaskActivityQuery {
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TaskHistoryQuery {
    limit: Option<usize>,
    before: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ReorderTasksRequest {
    task_ids: Vec<TaskId>,
}

pub(super) async fn list_tasks(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let tasks = task_service(&state)?
        .list_board_tasks()
        .map_err(application_error)?;
    let tasks = with_route_marks(&state, tasks)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(tasks)).into_response())
}

/// Each board task, with its Shared mark or its pin where it has one
/// (ADR 0198): who a Shared task waits for, and why a pinned one is held.
/// An open task also carries its repository and when it entered its state,
/// which the board groups, filters and sorts by.
fn with_route_marks(
    state: &AppState,
    tasks: Vec<swarm_domain::Task>,
) -> Result<Vec<serde_json::Value>, ApiError> {
    let store = task_store(state)?;
    let mut marks = store
        .task_route_marks()
        .map_err(|error| task_store_error(&error))?;
    let mut facts = store
        .task_board_facts()
        .map_err(|error| task_store_error(&error))?;
    Ok(tasks
        .into_iter()
        .map(|task| {
            let shared = marks.shared.remove(&task.id);
            let pin = marks.pins.remove(&task.id);
            let repository = facts.repositories.remove(&task.id);
            let entered = facts.state_entered_at.remove(&task.id);
            let mut value = serde_json::json!(task);
            if let Some(object) = value.as_object_mut() {
                if let Some(shared) = shared {
                    object.insert("shared".into(), serde_json::json!(shared));
                }
                if let Some(pin) = pin {
                    object.insert("pin".into(), serde_json::json!(pin));
                }
                if let Some(repository) = repository {
                    object.insert("repository".into(), serde_json::json!(repository));
                }
                if let Some(entered) = entered {
                    object.insert("state_entered_at".into(), serde_json::json!(entered));
                }
            }
            value
        })
        .collect())
}

/// Settled work, served separately from the board's polled list.
///
/// The board polls every 30 seconds and renders settled work inside a collapsed
/// panel, so shipping it on every poll cost about 3.4 MB a minute on the
/// operator's Hive to render a board whose actionable half is 99 rows. This is
/// fetched when that panel is opened instead.
pub(super) async fn list_settled_tasks(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let tasks = task_service(&state)?
        .list_settled_tasks()
        .map_err(application_error)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(tasks)).into_response())
}

pub(super) async fn create_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<CreateTaskRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task = task_service(&state)?
        .create_operator_task(
            &request.title,
            &request.description,
            request.priority,
            &request.workspace,
        )
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    Ok((StatusCode::CREATED, Json(task)).into_response())
}

pub(super) async fn task_activity(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Query(query): Query<TaskHistoryQuery>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let limit = query.limit.unwrap_or(30);
    validate_activity_limit(limit)?;
    if query.before.is_some_and(|cursor| cursor <= 0) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_task_activity_cursor",
            "History cursor must be a positive sequence.",
        ));
    }
    let activity = task_store(&state)?
        .list_task_activity_before(parse_task_id(&task_id)?, limit, query.before)
        .map_err(|error| task_store_error(&error))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(activity)).into_response())
}

pub(super) async fn recent_task_activity(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<TaskActivityQuery>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let limit = query.limit.unwrap_or(100);
    validate_activity_limit(limit)?;
    let activity = task_store(&state)?
        .list_recent_task_activity(limit)
        .map_err(|error| task_store_error(&error))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(activity)).into_response())
}

fn validate_activity_limit(limit: usize) -> Result<(), ApiError> {
    if !(1..=MAX_TASK_ACTIVITY_PAGE).contains(&limit) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_task_activity_limit",
            format!("task activity limit must be between 1 and {MAX_TASK_ACTIVITY_PAGE}"),
        ));
    }
    Ok(())
}

pub(super) async fn reorder_tasks(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<ReorderTasksRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    if request.task_ids.len() > MAX_OPEN_TASKS_PER_ORDER {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_task_order",
            format!("task order cannot exceed {MAX_OPEN_TASKS_PER_ORDER} entries"),
        ));
    }
    let tasks = task_store(&state)?
        .reorder_open_tasks(&request.task_ids)
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(Json(tasks).into_response())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlaceTaskRequest {
    /// The task it goes just above. Left out, it goes first.
    #[serde(default)]
    before: Option<TaskId>,
}

/// The operator's own move in the order Ready work is handed out (ADR 0262).
pub(super) async fn place_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<PlaceTaskRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task_id = parse_task_id(&task_id)?;
    let store = task_store(&state)?;
    let now = crate::unix_timestamp();
    match request.before {
        Some(before) => store.place_task_before(task_id, before, now),
        None => store.place_task_first(
            task_id,
            swarm_domain::ReadyPlacedBy::Operator,
            &swarm_domain::TaskActivityActor::operator(),
            "the operator put it first on the board",
            now,
        ),
    }
    .map_err(|error| task_store_error(&error))?;
    answer_with_tasks(&state, store)
}

/// Lets the ranking decide a placed task's place again.
pub(super) async fn clear_task_place(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let store = task_store(&state)?;
    store
        .clear_task_placing(
            parse_task_id(&task_id)?,
            &swarm_domain::TaskActivityActor::operator(),
            crate::unix_timestamp(),
        )
        .map_err(|error| task_store_error(&error))?;
    answer_with_tasks(&state, store)
}

fn answer_with_tasks(
    state: &AppState,
    store: &swarm_persistence::TaskStore,
) -> Result<Response, ApiError> {
    let tasks = store
        .list_tasks()
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(Json(tasks).into_response())
}

pub(super) async fn update_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<TaskDetailsUpdate>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task = task_service(&state)?
        .update_operator_task(parse_task_id(&task_id)?, &request)
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    Ok(Json(task).into_response())
}

pub(super) async fn list_removed_tasks(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let tasks = task_service(&state)?
        .list_removed_local_tasks()
        .map_err(application_error)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(tasks)).into_response())
}

pub(super) async fn remove_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    task_service(&state)?
        .remove_operator_task(parse_task_id(&task_id)?)
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub(super) async fn restore_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task = task_service(&state)?
        .restore_operator_task(parse_task_id(&task_id)?)
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    Ok(Json(task).into_response())
}

/// The operator pressing Done on what a blocked task was waiting on them for
/// (ADR 0119). It comes back to its worker now, if nothing else holds it, and
/// the coordination pass that follows delivers its briefing.
pub(super) async fn complete_task_wait(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task = task_service(&state)?
        .complete_operator_wait(parse_task_id(&task_id)?, crate::unix_timestamp())
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    state.deliver_coordination().await;
    Ok(Json(task).into_response())
}

/// What the operator said instead of pressing Done (ADR 0196).
#[derive(Debug, Deserialize)]
pub(super) struct AnswerTaskWaitRequest {
    answer: String,
    /// Screenshots sent beside the words (ADR 0335).
    #[serde(default)]
    images: Vec<crate::decision_images::SentImage>,
}

/// The operator answering what a blocked task was waiting on them for in
/// their own words, instead of doing it (ADR 0196). It comes back to its
/// worker with their answer, as Done brings it back.
pub(super) async fn answer_task_wait(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<AnswerTaskWaitRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task_id = parse_task_id(&task_id)?;
    // Held until the answer is recorded or the files are gone (ADR 0174).
    let written =
        crate::decision_images::write_sent(&state, crate::task_store(&state)?, &request.images)
            .await?;
    let answered = task_service(&state)?.answer_operator_wait(
        task_id,
        &request.answer,
        &written.images,
        crate::unix_timestamp(),
    );
    let task = match answered {
        Ok(task) => task,
        Err(error) => {
            discard_unrecorded(&state, task_id, &written.images).await;
            return Err(application_error(error));
        }
    };
    drop(written);
    state.control_room_notify.notify_waiters();
    state.deliver_coordination().await;
    Ok(Json(task).into_response())
}

/// Removes the files of an answer that was refused. An answer is recorded
/// before its task is brought back, so an error after that leaves images the
/// record names, and those stay.
async fn discard_unrecorded(
    state: &AppState,
    task_id: TaskId,
    images: &[swarm_persistence::NewDecisionImage],
) {
    if images.is_empty() {
        return;
    }
    let recorded = crate::task_store(state)
        .ok()
        .and_then(|store| store.wait_images(task_id).ok());
    // Unread is not unrecorded: the next write sweeps what nothing names.
    if recorded.is_some_and(|kept| !kept.iter().any(|image| image.id == images[0].id)) {
        crate::decision_images::discard(state, images).await;
    }
}

/// The operator agreeing that a task had nothing to deploy.
///
/// Queen approves these ordinarily. This exists so a Queen who is wedged, or
/// wrong, cannot leave finished work with no legal path to completed — which is
/// the state three tasks were in when this was written.
pub(super) async fn approve_completion_exemption(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let evidence = crate::task_store(&state)?
        .approve_completion_exemption(
            parse_task_id(&task_id)?,
            "operator",
            // The operator approving on the board IS the basis. They read the
            // task in front of them; there is no second party to cite.
            "Approved by the operator from the board.",
            crate::unix_timestamp(),
        )
        .map_err(|error| crate::task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(Json(serde_json::json!({ "evidence": format!("{evidence:?}") })).into_response())
}

pub(super) async fn transition_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<TransitionTaskRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task_id = parse_task_id(&task_id)?;
    let store = task_store(&state)?;
    let current = store
        .get_task(task_id)
        .map_err(|error| task_store_error(&error))?;
    if !current.state.can_transition_to(request.state) {
        return Err(task_store_error(&TaskStoreError::InvalidTransition {
            from: current.state,
            to: request.state,
        }));
    }
    if request.note.len() > MAX_TASK_ACTIVITY_NOTE_BYTES {
        return Err(task_store_error(&TaskStoreError::InvalidTaskActivityNote));
    }
    let task = task_service(&state)?
        .transition_operator_task_with_note(task_id, request.state, &request.note)
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    state.deliver_jira_transitions().await;
    Ok(Json(task).into_response())
}

#[derive(Debug, Deserialize)]
pub(super) struct ChangeTaskWaitRequest {
    note: String,
}

/// The moves each state allows, and the range a wait's time must fall in, so
/// the task view offers what the store accepts without a copy of either rule
/// (ADR 0239).
pub(super) async fn task_moves(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let moves: serde_json::Map<String, serde_json::Value> = TaskState::ALL
        .into_iter()
        .map(|from| {
            let to = from
                .moves()
                .iter()
                .map(|to| to.to_string().into())
                .collect();
            (from.to_string(), serde_json::Value::Array(to))
        })
        .collect();
    Ok(Json(serde_json::json!({
        "moves": moves,
        "wait_seconds": {
            "min": swarm_domain::MIN_WAIT_SECONDS,
            "max": swarm_domain::MAX_WAIT_SECONDS,
        },
    }))
    .into_response())
}

/// The operator changes what a Blocked task waits on, in place (ADR 0239).
pub(super) async fn change_task_wait(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<ChangeTaskWaitRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task_id = parse_task_id(&task_id)?;
    let task = task_service(&state)?
        .change_operator_task_wait(task_id, &request.note)
        .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    Ok(Json(task).into_response())
}

pub(super) async fn assign_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(request): Json<AssignTaskRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let task_id = parse_task_id(&task_id)?;
    let task = match request.worker_id {
        Some(worker_id) => {
            task_service(&state)?.assign_operator_task(task_id, worker_id, request.shared)
        }
        None => task_service(&state)?.unassign_operator_task(task_id),
    }
    .map_err(application_error)?;
    state.control_room_notify.notify_waiters();
    state.deliver_coordination().await;
    let task = task_store(&state)?
        .get_task(task.id)
        .map_err(|error| task_store_error(&error))?;
    Ok(Json(task).into_response())
}
