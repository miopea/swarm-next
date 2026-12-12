//! The permission prompts the operator lets pass without asking them (ADR
//! 0276): their switches in Settings, and the question a worker's grant mod
//! asks as a prompt opens.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path as RoutePath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use swarm_domain::PromptPassKind;
use swarm_persistence::PromptPass;

use crate::{ApiError, AppState, authorize, task_store, task_store_error, unix_timestamp};

#[derive(Deserialize)]
pub(super) struct SetPromptPassRequest {
    enabled: bool,
}

fn view(passes: &[PromptPass]) -> Response {
    let passes: serde_json::Map<_, _> = passes
        .iter()
        .map(|pass| {
            (
                pass.kind.as_str().to_owned(),
                serde_json::json!({
                    "enabled": pass.enabled,
                    "passed_in_7_days": pass.passed_lately,
                }),
            )
        })
        .collect();
    Json(passes).into_response()
}

/// Which kinds of prompt pass without asking the operator.
pub(super) async fn prompt_passes(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let passes = task_store(&state)?
        .prompt_passes(unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    Ok(view(&passes))
}

/// The operator letting one kind pass, or asking for it again. It needs the
/// operator's own credential: a worker on this machine must not be able to
/// answer its own prompts with a loopback request.
pub(super) async fn set_prompt_pass(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    RoutePath(kind): RoutePath<String>,
    Json(request): Json<SetPromptPassRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let Some(kind) = PromptPassKind::parse(&kind) else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "unknown_prompt_kind",
            "Swarm lets no such kind of prompt pass",
        ));
    };
    let now = unix_timestamp();
    let store = task_store(&state)?;
    store
        .set_prompt_pass(kind, request.enabled, now)
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    let passes = store
        .prompt_passes(now)
        .map_err(|error| task_store_error(&error))?;
    Ok(view(&passes))
}

/// A worker's grant mod asking whether the prompt that is opening passes.
pub(super) async fn ask(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Some(bridge) = state.agent_bridge.clone() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    bridge.ask_prompt_pass(&headers, &body)
}
