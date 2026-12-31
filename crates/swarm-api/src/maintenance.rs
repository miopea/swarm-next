use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use swarm_domain::ControlRoomEventKind;
use swarm_persistence::WorkerEngineUpdateOutcome::{Failed, Succeeded, TimedOut};
use swarm_persistence::{WorkerEngineUpdateInitiator, WorkerEngineUpdateOutcome};
use swarm_terminal::{HostRequest, HostResponse, TerminalHostStatus};
use tokio::time::{sleep, timeout};

use crate::{
    ApiError, AppState, authorize, build_version, reload_backup, runtime, task_store,
    task_store_error, terminal_host::request_host, unix_timestamp, worker_engine_build_id,
    worker_runtime,
};
use swarm_terminal::TerminalSize;

#[derive(Debug, Serialize)]
pub(super) struct WorkerEngineMaintenanceResponse {
    previous_version: String,
    current_version: String,
    stopped_sessions: usize,
    restarted_workers: usize,
}

pub(super) async fn maintain_worker_engine(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let guard = state.worker_lifecycle.lock().await;
    let pending = prepared_protocol_target(&state)?;
    let expected = headers
        .get("x-swarm-prepared-version")
        .and_then(|value| value.to_str().ok());
    if pending.as_ref().map(|(_, version)| version.as_str()) != expected {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "prepared_migration_changed",
            "refresh worker engine maintenance and confirm the exact prepared build; no workers were stopped",
        ));
    }
    let result = maintain_worker_engine_locked(&state, pending).await;
    if let Ok(maintenance) = &result
        && maintenance.previous_version != maintenance.current_version
    {
        if let Err(error) = task_store(&state).and_then(|store| {
            store
                .record_control_room_event(ControlRoomEventKind::RuntimeChanged)
                .map(|_| ())
                .map_err(|error| task_store_error(&error))
        }) {
            tracing::warn!(message = %error.message, "worker-engine update could not publish its runtime event");
        }
        state.control_room_notify.notify_waiters();
    }
    drop(guard);

    // This runs on both success and failure. A failed package trigger therefore
    // revives autostart workers on the still-current host instead of leaving a
    // partially stopped Hive behind.
    state.supervise_workers().await;
    let mut response = result?;
    response.restarted_workers = task_store(&state)?
        .list_worker_profiles()
        .map_err(|error| task_store_error(&error))?
        .into_iter()
        .filter(|worker| worker.active_session_id.is_some())
        .count();
    Ok(Json(response).into_response())
}

#[derive(Debug, Serialize)]
pub(super) struct RestartWorkersResponse {
    restarted_workers: usize,
    /// Claude workers Swarm will `/restart` onto the installed release as soon
    /// as each comes to rest with nothing running in the background (ADR 0122).
    waiting_workers: usize,
}

/// Package-owned replacement records its return set while the engine is drained.
/// This endpoint grants no authority to stop work and never stops a session.
pub(super) async fn prepare_worker_engine_return(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let _guard = state.worker_lifecycle.lock().await;
    if !host_status_snapshot(&state).await?.draining {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "worker_engine_not_draining",
            "drain the worker engine before recording its return set",
        ));
    }
    let HostResponse::Sessions { sessions } =
        request_host(&state, HostRequest::ListSessions).await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "terminal host returned an unexpected session response",
        ));
    };
    let running = sessions
        .into_iter()
        .filter(|session| session.running)
        .map(|session| session.session_id)
        .collect::<Vec<_>>();
    let store = task_store(&state)?;
    let returns = store
        .record_worker_engine_return_sessions(&running, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "recorded_workers": returns.len(), "return_sessions": returns })),
    )
        .into_response())
}

/// Restarts the workers still running a superseded provider release.
///
/// Claude and Codex update themselves and a running process keeps executing the
/// release it started with, so an update installed while workers are up is not
/// running anywhere until each one restarts.
///
/// A CLAUDE WORKER IS NOT STOPPED when its host can say which release it runs
/// (ADR 0122). It is asked again to `/restart` in place, which happens as soon
/// as it is at rest with nothing running in the background, and its
/// conversation carries on. Not while Claude's `/restart` is switched off, or
/// once the worker answered that it has none: asking again cannot work then,
/// so it is stopped and started now rather than when it rests (ADR 0125,
/// 0197).
/// Everything else gets the stop-and-revive the worker engine update performs,
/// without replacing anything: the roster is written down before a worker is
/// stopped, so an interruption still gets the workers back.
pub(super) async fn restart_superseded_workers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let guard = state.worker_lifecycle.lock().await;
    let HostResponse::ProviderCapabilities {
        claude_release,
        codex_release,
        claude_restart,
        ..
    } = request_host(&state, HostRequest::ProviderCapabilities).await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "terminal host returned an unexpected provider response",
        ));
    };
    let executables = crate::provider_updates::running_executables(&state)
        .await
        .unwrap_or_default();
    let store = task_store(&state)?;
    let sessions = store
        .active_worker_sessions()
        .map_err(|error| task_store_error(&error))?;
    let mut in_place = Vec::new();
    let mut superseded = Vec::new();
    for session in sessions {
        let release = match session.provider {
            swarm_domain::ProviderKind::ClaudeCode => claude_release.as_ref(),
            swarm_domain::ProviderKind::Codex => codex_release.as_ref(),
            // No installed release to compare a session against, so it can
            // never be superseded by one. It cannot be running either.
            //
            // The alpha three are here for a different reason: nothing
            // probes their releases, so there is no version to compare and
            // an alpha worker is never reported as running a superseded
            // build. That is a missing feature stated honestly rather than
            // a comparison against a value invented here.
            swarm_domain::ProviderKind::Gemini
            | swarm_domain::ProviderKind::Grok
            | swarm_domain::ProviderKind::OpenCode
            | swarm_domain::ProviderKind::Unsupported => None,
        };
        let running = executables
            .get(&session.session_id)
            .and_then(Option::as_deref);
        if !swarm_terminal::provider_release_superseded(release, session.started_at, running) {
            continue;
        }
        if state.provider_updates.restarts_in_place(
            session.provider,
            release,
            claude_restart,
            session.session_id,
            running,
        ) {
            in_place.push(session.session_id);
        } else {
            superseded.push(session.worker_id);
        }
    }
    let restarted_in_place = if in_place.is_empty() {
        0
    } else {
        state.provider_updates.ask_again(&in_place);
        let observed = state.provider_activity.read().await.clone();
        crate::provider_updates::advance(&state, &observed).await
    };
    let waiting_workers = in_place.len().saturating_sub(restarted_in_place);
    if superseded.is_empty() {
        return Ok(Json(RestartWorkersResponse {
            restarted_workers: restarted_in_place,
            waiting_workers,
        })
        .into_response());
    }
    store
        .record_worker_revival_intents(&superseded, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    for worker_id in &superseded {
        let Ok(profile) = store.get_worker_profile(*worker_id) else {
            continue;
        };
        let Some(session_id) = profile.active_session_id else {
            continue;
        };
        worker_runtime::stop_worker_session_preserving_context(&state, session_id).await?;
        store
            .release_worker_session(session_id)
            .map_err(|error| task_store_error(&error))?;
        store
            .release_session_assignments(session_id)
            .map_err(|error| task_store_error(&error))?;
    }
    state.control_room_notify.notify_waiters();
    // Released before reviving: starting a worker takes this same mutex, and
    // it is not reentrant.
    drop(guard);
    let restarted_workers = revive_loaded_workers(&state, &superseded).await;
    state.control_room_notify.notify_waiters();
    Ok(Json(RestartWorkersResponse {
        restarted_workers: restarted_workers + restarted_in_place,
        waiting_workers,
    })
    .into_response())
}

/// How many live sessions can actually call what this build serves.
///
/// THREE ANSWERS, NOT TWO, and the third is the one that was missing. A session
/// caches its tool list when its MCP client connects and never asks again, so a
/// changed tool surface reaches nobody until the session reconnects. The count
/// that existed only compared RECORDED revisions — and the record is in memory,
/// so an API restart empties it and every surviving session became invisible
/// rather than unknown.
///
/// Measured 2026-09-02: the API restarted at 11:19 serving revision 11, 13
/// sessions started at 02:18 were still live, and the stale count read zero.
/// None of those sessions could pass `delivers_whole_task`, the field that had
/// just shipped to stop a partial delivery closing a whole ticket.
///
/// The unconfirmed count is therefore reported separately and never folded into
/// the current one.
/// The operator's requirement was exactly this: "We need a way to notify if we
/// don't know."
pub(super) async fn tool_surface_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let tally = tally_tool_surfaces(&state).await?;
    Ok(Json(serde_json::json!({
        "serving_revision": crate::agent::AGENT_TOOL_SURFACE_REVISION,
        "live_sessions": tally.live_sessions,
        "current": tally.current,
        "stale": tally.stale,
        "unknown": tally.unknown,
    }))
    .into_response())
}

/// How many live sessions hold the current tools, an older set, or nothing known.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ToolSurfaceTally {
    pub live_sessions: usize,
    pub current: usize,
    pub stale: usize,
    pub unknown: usize,
}

/// Classifies every live session's cached tool list against what is served.
///
/// ⚠️ ONE IMPLEMENTATION, CALLED TWICE, AND THAT IS THE POINT. This used to live
/// inline here while `swarm_reload_app` computed its own answer from the raw map
/// — which is how the reload came to report a number that could only ever be
/// zero. The last time this codebase held two implementations of one signal they
/// disagreed, so the tally is computed in exactly one place and both surfaces
/// read it.
///
/// # Errors
/// Returns an error when the task store is unavailable.
pub(crate) async fn tally_tool_surfaces(state: &AppState) -> Result<ToolSurfaceTally, ApiError> {
    let store = task_store(state)?;
    let sessions = store
        .active_worker_sessions()
        .map_err(|error| task_store_error(&error))?;
    let recorded = state.agent_tool_surfaces.read().await;
    let serving = crate::agent::AGENT_TOOL_SURFACE_REVISION;
    let mut tally = ToolSurfaceTally {
        live_sessions: sessions.len(),
        ..ToolSurfaceTally::default()
    };
    for session in &sessions {
        // Keyed the way the agent surface records it: by SESSION, falling back
        // to the worker id when a session is not yet bound.
        let key = store
            .get_worker_profile(session.worker_id)
            .ok()
            .and_then(|profile| profile.active_session_id)
            .map_or_else(
                || session.worker_id.to_string(),
                |session_id| session_id.to_string(),
            );
        match classify_tool_surface(recorded.get(&key).copied(), serving) {
            SessionToolSurface::Current => tally.current += 1,
            SessionToolSurface::Stale => tally.stale += 1,
            // Never asked this build for its tools, so what it holds is not
            // knowable from here. Counted as its own thing.
            SessionToolSurface::Unknown => tally.unknown += 1,
        }
    }
    Ok(tally)
}

/// What one live session's cached tool list is, relative to what is served.
///
/// Three answers, and the third is the one that was missing. `None` recorded
/// means this build has never served that session its tools, which is NOT the
/// same as serving it the current ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionToolSurface {
    Current,
    Stale,
    Unknown,
}

pub(crate) const fn classify_tool_surface(
    recorded: Option<u32>,
    serving: u32,
) -> SessionToolSurface {
    match recorded {
        Some(revision) if revision == serving => SessionToolSurface::Current,
        Some(_) => SessionToolSurface::Stale,
        None => SessionToolSurface::Unknown,
    }
}

#[cfg(test)]
mod tool_surface_tests {
    use super::*;

    /// A LIVE SESSION THIS BUILD HAS NEVER SERVED IS UNKNOWN, NOT CURRENT.
    ///
    /// The record is in memory, and the premise that justified that — "a restart
    /// of the API ends every session anyway" — is false: terminal sessions live
    /// in a separate host so they survive it. Measured 2026-09-02, the API
    /// restarted at 11:19 and 13 sessions from 02:18 were still live holding the
    /// previous tool list, while the stale count read zero.
    ///
    /// Counting those as current is the failure. The operator's requirement was
    /// "We need a way to notify if we don't know."
    #[test]
    fn a_session_with_no_recorded_surface_is_unknown_rather_than_current() {
        let serving = 11;
        assert_eq!(
            classify_tool_surface(Some(11), serving),
            SessionToolSurface::Current
        );
        assert_eq!(
            classify_tool_surface(Some(10), serving),
            SessionToolSurface::Stale
        );
        assert_eq!(
            classify_tool_surface(None, serving),
            SessionToolSurface::Unknown,
            "a session this build has never served is not known to be fine, and counting it as \
             current is what made 13 stale sessions read as zero"
        );
    }
}

/// Restarts EVERY live worker session, whatever provider release it is on.
///
/// The operator's own lever, and it exists because one kind of staleness is
/// invisible. A worker caches its MCP tool list when it connects, so a change
/// to the agent tool surface reaches nobody until the session reconnects — and
/// unlike a stale worker engine, nothing announces it: the engine card
/// correctly says the engine is current, because it is. On 2026-09-02 the API
/// began serving tool surface revision 11 while all 13 live sessions still held
/// revision 10, and the Hive looked entirely healthy.
///
/// `restart_superseded_workers` cannot do this: it deliberately restarts only
/// sessions whose PROVIDER release has moved on, so it does nothing when the
/// providers are current and only the tool surface has changed.
///
/// This ENDS every live session on purpose. It is not offered automatically and
/// never fires on its own — the operator has held that act repeatedly, and the
/// point of a button is that they choose the moment.
pub(super) async fn restart_all_workers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let guard = state.worker_lifecycle.lock().await;
    let workers = task_store(&state)?
        .active_worker_sessions()
        .map_err(|error| task_store_error(&error))?
        .into_iter()
        .map(|session| session.worker_id)
        .collect::<Vec<_>>();
    restart_workers(&state, guard, workers).await
}

/// The running workers still on an older value of a setting they read only
/// when they start, and which settings (ADR 0132).
#[derive(Debug, Serialize)]
pub(super) struct SettingsRestartView {
    workers: Vec<WorkerBehindSettingsView>,
}

#[derive(Debug, Serialize)]
struct WorkerBehindSettingsView {
    worker_id: swarm_domain::WorkerId,
    name: String,
    settings: Vec<&'static str>,
}

/// What each role is offered of the skills the operator turned off now
/// (ADR 0191), for the restart check to compare launches with.
fn skills_off_now(
    store: &swarm_persistence::TaskStore,
) -> Result<swarm_persistence::SkillsOffNow, ApiError> {
    let off = store
        .disabled_worker_skills()
        .map_err(|error| task_store_error(&error))?;
    Ok(crate::worker_skills::skills_off_now(&off))
}

pub(super) async fn settings_restart(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<SettingsRestartView>, ApiError> {
    authorize(&state, &headers)?;
    let store = task_store(&state)?;
    let workers = store
        .workers_behind_settings(&skills_off_now(store)?)
        .map_err(|error| task_store_error(&error))?
        .into_iter()
        .map(|worker| WorkerBehindSettingsView {
            worker_id: worker.worker_id,
            name: worker.name,
            settings: worker
                .settings
                .into_iter()
                .map(swarm_domain::RestartBoundSetting::as_str)
                .collect(),
        })
        .collect();
    Ok(Json(SettingsRestartView { workers }))
}

/// Restarts the running workers still on an older value of a setting they read
/// only when they start, and no others (ADR 0132).
///
/// The list is read here, under the lifecycle lock, never taken from the
/// caller: a page open since before a worker restarted would otherwise end the
/// session that already carries the change.
pub(super) async fn restart_workers_for_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let guard = state.worker_lifecycle.lock().await;
    let store = task_store(&state)?;
    let workers = store
        .workers_behind_settings(&skills_off_now(store)?)
        .map_err(|error| task_store_error(&error))?
        .into_iter()
        .map(|worker| worker.worker_id)
        .collect::<Vec<_>>();
    restart_workers(&state, guard, workers).await
}

/// Ends each listed worker's session, keeping what it needs to resume, and
/// starts it again.
async fn restart_workers(
    state: &Arc<AppState>,
    guard: tokio::sync::MutexGuard<'_, ()>,
    workers: Vec<swarm_domain::WorkerId>,
) -> Result<Response, ApiError> {
    let store = task_store(state)?;
    if workers.is_empty() {
        return Ok(Json(RestartWorkersResponse {
            restarted_workers: 0,
            waiting_workers: 0,
        })
        .into_response());
    }
    // Same order as the superseded path: intents first, so a worker that was
    // loaded from a conversation comes back to it rather than starting cold.
    store
        .record_worker_revival_intents(&workers, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    for worker_id in &workers {
        let Ok(profile) = store.get_worker_profile(*worker_id) else {
            continue;
        };
        let Some(session_id) = profile.active_session_id else {
            continue;
        };
        worker_runtime::stop_worker_session_preserving_context(state, session_id).await?;
        store
            .release_worker_session(session_id)
            .map_err(|error| task_store_error(&error))?;
        store
            .release_session_assignments(session_id)
            .map_err(|error| task_store_error(&error))?;
    }
    state.control_room_notify.notify_waiters();
    // Released before reviving: starting a worker takes this same mutex, and it
    // is not reentrant.
    drop(guard);
    let restarted_workers = revive_loaded_workers(state, &workers).await;
    state.control_room_notify.notify_waiters();
    Ok(Json(RestartWorkersResponse {
        restarted_workers,
        waiting_workers: 0,
    })
    .into_response())
}

pub(super) async fn request_development_reload(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    // The control room's own button: the operator pressed it themselves.
    start_development_reload(&state, None).await?;
    Ok(StatusCode::ACCEPTED.into_response())
}

pub(super) async fn request_development_preparation(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    start_development_operation(&state, None, true).await?;
    Ok(StatusCode::ACCEPTED.into_response())
}

/// What was asked for, so a caller can tell whether the build that comes back
/// is the one it asked for.
pub(crate) struct StartedDevelopmentReload {
    pub(crate) source_revision: String,
    pub(crate) previous_version: String,
    /// Where the pre-migration copy went, when this reload carried one.
    ///
    /// Reported rather than merely taken: a precaution nobody can see is one
    /// nobody can check, and the caller has to be able to say WHERE the escape
    /// route is without going to look for it.
    pub(crate) backup: Option<PathBuf>,
}

/// Copies the database first when the incoming build would migrate it.
///
/// Refuses the reload on any failure. A backup that warns and proceeds is the
/// same as no backup on the only day it matters.
fn back_up_before_reload(
    state: &Arc<AppState>,
    source_revision: &str,
) -> Result<Option<PathBuf>, ApiError> {
    let (Some(directory), Some(checkout)) = (
        state.database_directory.as_ref(),
        state.development_checkout_path.as_ref(),
    ) else {
        return Ok(None);
    };
    reload_backup::back_up_before_migrating_reload(
        task_store(state)?,
        &reload_backup::BackupFolder::new(
            directory.as_ref(),
            state.backup_folder.as_deref().map(PathBuf::as_path),
        ),
        checkout.as_ref(),
        source_revision,
        &backup_timestamp(),
    )
    .map_err(|error| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "development_reload_backup_failed",
            error.to_string(),
        )
    })
}

/// A sortable UTC stamp, so backups from one day read in order.
///
/// Matches the shape the operator's own hand-taken backups already use —
/// `pre-557d78d-20260815T214222Z.sqlite3` — so the directory stays readable
/// rather than acquiring a second naming convention.
fn backup_timestamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

/// Asks the development reload service to rebuild and swap this Hive.
///
/// Shared by the control room's button and the agent tool, so a guard added to
/// one cannot go missing from the other.
pub(crate) async fn start_development_reload(
    state: &Arc<AppState>,
    requested_by: Option<&str>,
) -> Result<StartedDevelopmentReload, ApiError> {
    start_development_operation(state, requested_by, false).await
}

async fn start_development_operation(
    state: &Arc<AppState>,
    requested_by: Option<&str>,
    prepare_protocol: bool,
) -> Result<StartedDevelopmentReload, ApiError> {
    let _guard = state.development_reload.lock().await;
    let source = runtime::development_source_status(state);
    if source.as_ref().is_some_and(|status| !status.aligned) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "development_source_mismatch",
            "the configured development checkout does not contain the deployed source",
        ));
    }
    if source
        .as_ref()
        .is_some_and(|status| !status.reload_available)
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "development_reload_not_needed",
            "the configured development checkout has no product changes to reload",
        ));
    }
    let source_revision = source.map_or_else(|| "unknown".into(), |source| source.revision);

    // A MIGRATION IS THE ONE PART OF A RELOAD THAT CANNOT BE UNDONE, so it is
    // the one part that gets an enforced precaution rather than a remembered
    // one. Reloading a bad build costs another reload; migrating onto bad data
    // costs the data, because migrations here run forward only. The copy is
    // taken BEFORE the build is requested, so a refusal leaves the running Hive
    // exactly as it was.
    //
    // This deliberately does not ask the operator first. Requiring an ask would
    // reinstate the wait-for-a-human dependency the heartbeat work exists to
    // remove, and would bite hardest overnight, when nobody is there to grant it
    // and the schema is no more dangerous than at noon.
    let backup = back_up_before_reload(state, &source_revision)?;
    if matches!(
        runtime::development_reload_state_for_source(state, Some(&source_revision)),
        "requested" | "building"
    ) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "development_reload_in_progress",
            "a development build is already in progress",
        ));
    }
    let request_path = state
        .development_reload_request_path
        .as_ref()
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "development_reload_unavailable",
                "this installation is not connected to a development checkout",
            )
        })?;
    let status_path = state
        .development_reload_status_path
        .as_ref()
        .expect("development reload paths are configured together");
    std::fs::write(
        status_path.as_ref(),
        // Who asked is written down. A reload the operator did not press must
        // be visible to them afterwards rather than discovered by the surface
        // changing under them — that is the condition on which the guard below
        // it was relaxed.
        format!(
            "state=requested\nrevision={source_revision}\nrequested_by={}\n",
            requested_by.unwrap_or("operator")
        ),
    )
    .map_err(|error| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "development_reload_unavailable",
            format!("the development reload status could not be recorded: {error}"),
        )
    })?;
    std::fs::write(
        request_path.as_ref(),
        format!(
            "requested_at={}\nsource_version={}\noperation={}\n",
            unix_timestamp(),
            build_version(),
            if prepare_protocol {
                "prepare-protocol"
            } else {
                "reload"
            }
        ),
    )
    .map_err(|error| {
        let _ = std::fs::write(
            status_path.as_ref(),
            format!("state=failed\nrevision={source_revision}\n"),
        );
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "development_reload_unavailable",
            format!("the development reload request could not be recorded: {error}"),
        )
    })?;
    Ok(StartedDevelopmentReload {
        source_revision,
        previous_version: build_version().to_owned(),
        backup,
    })
}

/// The protocol a prepared-but-deferred migration is waiting to activate.
///
/// A protocol change cannot be applied while a worker holds a terminal, so
/// `swarm-package` prepares it and leaves a marker naming the installed
/// release. The 2-minute reconcile timer completes it once the workers go
/// quiet — this is what lets the operator say "not in two minutes, now".
///
/// Read from the release's own PROTOCOL rather than remembered, because the
/// marker outlives the process that wrote it.
pub(crate) fn pending_protocol_migration(state: &AppState) -> Option<u16> {
    prepared_protocol_target(state)
        .ok()
        .flatten()
        .map(|(protocol, _)| protocol)
}

pub(crate) fn prepared_protocol_target(
    state: &AppState,
) -> Result<Option<(u16, String)>, ApiError> {
    let unavailable = migration_unavailable;
    let Some(root) = state.release_state_root.as_ref() else {
        return Ok(None);
    };
    let marker = root.join("protocol-migration.pending");
    if !marker.try_exists().map_err(|_| unavailable())? {
        if root
            .join("protocol-migration.manual")
            .try_exists()
            .map_err(|_| unavailable())?
        {
            return Err(unavailable());
        }
        return Ok(None);
    }
    let read =
        |path: &std::path::Path, limit: u64| read_marker(path, limit).ok_or_else(unavailable);
    let path = PathBuf::from(read(&marker, 4096)?);
    if !path.is_absolute() {
        return Err(unavailable());
    }
    let protocol = read(&path.join("PROTOCOL"), 8)?
        .parse::<u16>()
        .map_err(|_| unavailable())?;
    let version = read(&path.join("VERSION"), 128)?;
    if version.is_empty()
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
    {
        return Err(unavailable());
    }
    Ok(Some((protocol, version)))
}

fn migration_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "prepared_migration_unavailable",
        "the prepared migration could not be verified; no workers were stopped",
    )
}

/// One of swarm-package's marker files, trimmed, or nothing when it cannot be
/// read or is longer than `limit`.
fn read_marker(path: &std::path::Path, limit: u64) -> Option<String> {
    use std::io::Read;
    let mut value = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_string(&mut value)
        .ok()?;
    (value.len() as u64 <= limit).then(|| value.trim().to_owned())
}

/// The prepared migration an automatic install asked for (ADR 0169), or
/// nothing: none is prepared, its operator prepared it, or it was prepared
/// some other way.
///
/// swarm-package marks one it prepared for an automatic install with
/// `protocol-migration.automatic`, naming the same release as `.pending`. A
/// marker naming anything else is left over from an earlier migration.
pub(crate) fn automatic_protocol_target(
    state: &AppState,
) -> Result<Option<(u16, String)>, ApiError> {
    let Some(target) = prepared_protocol_target(state)? else {
        return Ok(None);
    };
    let Some(root) = state.release_state_root.as_ref() else {
        return Ok(None);
    };
    let manual = root
        .join("protocol-migration.manual")
        .try_exists()
        .map_err(|_| migration_unavailable())?;
    let automatic = read_marker(&root.join("protocol-migration.automatic"), 4096);
    let pending = read_marker(&root.join("protocol-migration.pending"), 4096);
    Ok((!manual && automatic.is_some() && automatic == pending).then_some(target))
}

async fn maintain_worker_engine_locked(
    state: &AppState,
    pending: Option<(u16, String)>,
) -> Result<WorkerEngineMaintenanceResponse, ApiError> {
    let request_path = state.maintenance_request_path.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "worker_engine_maintenance_unavailable",
            "this installation does not expose managed worker-engine maintenance",
        )
    })?;
    let previous = host_status_snapshot(state).await?;
    // A DEFERRED PROTOCOL MIGRATION IS ALSO WORK THIS CARD CAN DO.
    //
    // Without this the button was a no-op for exactly the case an operator
    // most wants it: a prepared migration leaves BOTH symlinks on the old
    // release, so the engine build ids match and the engine check reports
    // nothing to do, while the Hive sits waiting for its workers to go idle.
    let pending_protocol = pending.as_ref().map(|(protocol, _)| *protocol);
    let awaiting_protocol =
        pending_protocol.is_some_and(|wanted| wanted != previous.protocol_version);
    if !worker_engine_update_required(&previous) && !awaiting_protocol {
        return Ok(WorkerEngineMaintenanceResponse {
            previous_version: previous.host_version.clone(),
            current_version: previous.host_version,
            stopped_sessions: 0,
            restarted_workers: 0,
        });
    }
    let HostResponse::Sessions { sessions } =
        request_host(state, HostRequest::ListSessions).await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "terminal host returned an unexpected session response",
        ));
    };
    let running = sessions
        .into_iter()
        .filter(|session| session.running)
        .collect::<Vec<_>>();
    let target_version = pending.as_ref().map_or_else(
        || build_version().to_owned(),
        |(_, version)| version.clone(),
    );
    let attempt = write_down_what_this_costs(
        state,
        &running,
        &previous.host_version,
        &target_version,
        pending_protocol,
    )?;
    stop_and_request_swap(
        state,
        &running,
        request_path.as_ref(),
        &target_version,
        attempt.as_deref(),
    )
    .await?;

    let updated = await_expected_engine(state, pending_protocol).await;
    let _ = std::fs::remove_file(request_path.as_ref());
    // A PROTOCOL MIGRATION REPLACES THIS PROCESS, so its clock is not a verdict.
    // The package stops this API with the engine and swaps both, and this
    // request can outlive that stop long enough to time out. A protocol 18
    // migration was recorded "timed out" 48 seconds in, and its swap landed a
    // minute later. The row stays open instead, and the API that replaces this
    // one settles it from what the engine reports.
    if updated.is_err() && pending_protocol.is_none() {
        finish_engine_update(
            state,
            attempt.as_deref(),
            TimedOut,
            "the engine never reported the expected release inside the budget",
        );
    }
    let current = updated.map_err(|_| {
        ApiError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "worker_engine_maintenance_timed_out",
            "the worker engine has not yet reported the expected release. The workers it unloaded are still recorded as owed a return and will be started once the engine reports in; check the roster in a moment.",
        )
    })?;
    finish_engine_update(state, attempt.as_deref(), Succeeded, "");
    // THIS ENGINE WAS ASKED FOR. Without accepting it here the supervisor's next
    // pass sees a new engine, finds no lifecycle operation running, and files
    // the operator's own deliberate update a second time as one nobody asked
    // for -- which is worse than not noticing at all.
    state.accept_worker_engine(&current);
    // Not revived here. This runs under the worker lifecycle, and starting a
    // worker takes that same non-reentrant mutex, so reviving inside it would
    // deadlock the API against itself. The caller revives after releasing it,
    // and anything still owed is picked up by the supervisor.
    state.control_room_notify.notify_waiters();
    Ok(WorkerEngineMaintenanceResponse {
        previous_version: previous.host_version,
        current_version: current.host_version,
        stopped_sessions: running.len(),
        restarted_workers: 0,
    })
}

/// Waits for the engine the operator asked for to report in.
///
/// A PROTOCOL MIGRATION MOVES CURRENT AND HOST-CURRENT TOGETHER, so the engine
/// build ids already agree before it runs and the engine condition alone would
/// return the instant the drain cleared — reporting success while the old
/// protocol was still serving. The host's own `protocol_version` is the fact that
/// actually changes, so that is what is waited on.
pub(crate) async fn await_expected_engine(
    state: &AppState,
    pending_protocol: Option<u16>,
) -> Result<TerminalHostStatus, tokio::time::error::Elapsed> {
    timeout(state.maintenance_timeout, async {
        loop {
            sleep(Duration::from_millis(200)).await;
            if let Ok(status) = host_status_snapshot(state).await
                && !worker_engine_update_required(&status)
                && !status.draining
                && pending_protocol.is_none_or(|wanted| status.protocol_version == wanted)
            {
                return status;
            }
        }
    })
    .await
}

/// Records who is about to be stopped, and that the attempt is under way.
///
/// BOTH BEFORE ANYTHING IS STOPPED, and they fail differently on purpose.
///
/// The revival intents fail the whole operation, because the card promises
/// these workers back and stopping them with no durable record of who they were
/// is exactly how that promise was broken once already.
///
/// The history entry does NOT. It exists so an operator can see what happened;
/// refusing to update the engine because the note ABOUT the update could not be
/// filed would make the record more important than the thing it records.
fn write_down_what_this_costs(
    state: &AppState,
    running: &[swarm_terminal::HostSessionSummary],
    from_version: &str,
    to_version: &str,
    to_protocol: Option<u16>,
) -> Result<Option<String>, ApiError> {
    // Replacing the engine unloads every worker. Remember which ones the
    // operator had loaded so they can be brought back afterwards: a warned
    // maintenance action should cost a restart, not a roster the operator has
    // to wake one worker at a time.
    let loaded_worker_ids = loaded_workers(
        &task_store(state)?
            .list_worker_profiles()
            .map_err(|error| task_store_error(&error))?,
        &running
            .iter()
            .map(|session| session.session_id)
            .collect::<std::collections::HashSet<_>>(),
    );
    task_store(state)?
        .record_worker_revival_intents(&loaded_worker_ids, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    Ok(task_store(state)
        .and_then(|store| {
            store
                .begin_worker_engine_update(
                    from_version,
                    to_version,
                    to_protocol,
                    // Counted, not guessed: these are the sessions this request
                    // is about to stop.
                    Some(running.len()),
                    WorkerEngineUpdateInitiator::Operator,
                    unix_timestamp(),
                )
                .map_err(|error| task_store_error(&error))
        })
        .inspect_err(|error| {
            tracing::warn!(message = %error.message, "this engine update will leave no history entry");
        })
        .ok())
}

/// Takes the workers down and asks the package layer for the swap.
///
/// EVERY WAY OUT OF HERE LEAVES A RECEIPT, which is the part that was missing.
/// Failing partway means some sessions are down and the engine was never
/// replaced -- the worst state to leave undescribed, because the roster is
/// short and nothing says why. Returning through `?` alone left the attempt row
/// open, and an open row reads as "the update replaced Swarm mid-flight": a
/// different and rosier story than "it could not stop a worker and gave up".
async fn stop_and_request_swap(
    state: &AppState,
    running: &[swarm_terminal::HostSessionSummary],
    request_path: &std::path::Path,
    target_version: &str,
    attempt: Option<&str>,
) -> Result<(), ApiError> {
    if let Err(error) = stop_running_sessions(state, running).await {
        finish_engine_update(
            state,
            attempt,
            Failed,
            &format!(
                "workers could not be stopped, so the engine was not replaced: {}",
                error.message
            ),
        );
        return Err(error);
    }
    state.control_room_notify.notify_waiters();
    std::fs::write(
        request_path,
        format!(
            "requested_at={}\ntarget_version={target_version}\n",
            unix_timestamp()
        ),
    )
    .map_err(|error| {
        let refusal = ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "worker_engine_maintenance_unavailable",
            format!("the managed maintenance request could not be recorded: {error}"),
        );
        finish_engine_update(state, attempt, Failed, &refusal.message);
        refusal
    })
}

/// Closes out an attempt's history entry, and never gets in the way.
///
/// ⚠️ AN ATTEMPT WITH NO ENDING IS A REAL ANSWER, so this failing quietly is
/// correct rather than lazy. A protocol migration replaces this very process;
/// the call that would record the outcome may simply never run, and the row
/// stays open saying "started, never heard from again" -- which is what an
/// operator needs to see. Turning a storage failure here into an error on the
/// update path would report a successful engine swap as a failure.
fn finish_engine_update(
    state: &AppState,
    attempt: Option<&str>,
    outcome: WorkerEngineUpdateOutcome,
    detail: &str,
) {
    let Some(attempt) = attempt else {
        return;
    };
    if let Err(error) = task_store(state).and_then(|store| {
        store
            .finish_worker_engine_update(attempt, outcome, detail, unix_timestamp())
            .map_err(|error| task_store_error(&error))
    }) {
        tracing::warn!(message = %error.message, "an engine update outcome could not be recorded");
    }
}

/// Stops every session the engine replacement is about to invalidate, and lets
/// go of the work each one owned.
async fn stop_running_sessions(
    state: &AppState,
    running: &[swarm_terminal::HostSessionSummary],
) -> Result<(), ApiError> {
    for session in running {
        crate::worker_runtime::stop_worker_session_preserving_context(state, session.session_id)
            .await?;
        task_store(state)?
            .release_worker_session(session.session_id)
            .map_err(|error| task_store_error(&error))?;
        task_store(state)?
            .release_session_assignments(session.session_id)
            .map_err(|error| task_store_error(&error))?;
    }
    Ok(())
}

/// The workers holding the sessions about to be stopped.
///
/// Matched by the exact session each profile currently holds, so a worker that
/// was already asleep is not woken by maintenance it was not part of, and a
/// session with no profile behind it revives nothing.
pub(crate) fn loaded_workers(
    profiles: &[swarm_domain::WorkerProfile],
    running_sessions: &std::collections::HashSet<swarm_domain::WorkerSessionId>,
) -> Vec<swarm_domain::WorkerId> {
    profiles
        .iter()
        .filter(|profile| {
            profile
                .active_session_id
                .is_some_and(|session_id| running_sessions.contains(&session_id))
        })
        .map(|profile| profile.id)
        .collect()
}

/// Brings back the workers a worker-engine replacement unloaded, and reports how
/// many returned.
///
/// One worker failing to start does not abandon the rest: the failure is
/// recorded against that worker, where the roster already shows it, and the
/// remaining workers are still revived.
async fn revive_loaded_workers(state: &AppState, worker_ids: &[swarm_domain::WorkerId]) -> usize {
    let mut restarted = 0;
    for worker_id in worker_ids {
        match worker_runtime::revive_worker_process(state, *worker_id, TerminalSize::default())
            .await
        {
            Ok(Some(_)) => restarted += 1,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(worker_id = %worker_id, message = %error.message,
                    "worker could not be revived after the worker engine was replaced");
            }
        }
    }
    restarted
}

pub(crate) fn worker_engine_update_required(status: &TerminalHostStatus) -> bool {
    status.host_build_id.as_deref().map_or_else(
        || status.host_version != build_version(),
        |host_build_id| host_build_id != worker_engine_build_id(),
    )
}

/// Reports, once per episode, that engine drift is holding worker revival back.
///
/// Returns whether the engine is behind, so a caller keeps the decision it
/// already made and gains only the reporting.
///
/// ⚠️ THE DEFERRAL IS CORRECT AND IS NOT CHANGED HERE. Reviving a worker onto an
/// outgoing engine hands it back only until the swap finishes, and the second
/// stop records nothing, so the worker is lost for real. What was missing is any
/// record that the deferral happened: both gates returned in silence, so the
/// operator-visible symptom was "workers are not coming back" with nothing in
/// the journal tying it to the engine.
///
/// Latched because both gates sit in passes that run continuously — an
/// unguarded line would repeat every few seconds for the whole episode. It
/// clears on the first observation of a matching engine, so a LATER drift in the
/// same process is reported again; a latch that only ever sets would reproduce
/// this same bug one level up.
pub(crate) fn note_engine_drift(state: &AppState, status: &TerminalHostStatus) -> bool {
    use std::sync::atomic::Ordering;

    let behind = worker_engine_update_required(status);
    if behind {
        if !state.engine_drift_reported.swap(true, Ordering::AcqRel) {
            tracing::warn!(
                host_version = %status.host_version,
                api_version = %build_version(),
                running_sessions = status.running_sessions,
                "worker revival is deferred: the terminal host runs a different engine build \
                 from this API, so a worker that stops will not be brought back until the \
                 engine is swapped"
            );
        }
    } else if state.engine_drift_reported.swap(false, Ordering::AcqRel) {
        // Said because a hold with no matching release is half a signal: the
        // operator needs to know the window closed, not just that it opened.
        tracing::info!(
            host_version = %status.host_version,
            "worker revival resumed: the terminal host and this API agree on the engine build"
        );
    }
    behind
}

pub(crate) async fn host_status_snapshot(state: &AppState) -> Result<TerminalHostStatus, ApiError> {
    let HostResponse::HostStatus { status } = request_host(state, HostRequest::HostStatus).await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "terminal host returned an unexpected status response",
        ));
    };
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHER_ENGINE: &str = "74b1dfe239bb11a7201cbe85587a6cff1fed5a13e6d94d91952adf53940a30d9";

    fn drift_status(build_id: &str) -> TerminalHostStatus {
        TerminalHostStatus {
            protocol_version: swarm_terminal::PROTOCOL_VERSION,
            host_version: "1.11.0-dev-829476e5e6d3-20260916144913-1583930".to_owned(),
            host_build_id: Some(build_id.to_owned()),
            draining: false,
            running_sessions: 8,
            retained_sessions: 9,
            busy_sessions: Some(1),
            unreadable_sessions: Some(0),
            resources: None,
            takeover_relay: true,
        }
    }

    #[test]
    fn an_engine_drift_hold_speaks_once_per_episode_not_once_per_pass() {
        use std::sync::atomic::Ordering;

        let state = AppState::new(swarm_terminal::JournalLimits::new(2048, 64));
        let behind = drift_status(OTHER_ENGINE);
        let agreed = drift_status(crate::worker_engine_build_id());

        // Both gates sit in passes that run every few seconds. The first
        // observation is the one that speaks; the rest must not, or the journal
        // is unreadable for as long as the drift lasts.
        assert!(note_engine_drift(&state, &behind), "the engine is behind");
        assert!(
            state.engine_drift_reported.load(Ordering::Acquire),
            "the hold must be recorded the first time it is seen"
        );
        assert!(note_engine_drift(&state, &behind), "still behind");
        assert!(
            state.engine_drift_reported.load(Ordering::Acquire),
            "and the report stays spent on later passes"
        );

        // A hold that never says it lifted is half a signal.
        assert!(!note_engine_drift(&state, &agreed), "the engine now agrees");
        assert!(
            !state.engine_drift_reported.load(Ordering::Acquire),
            "the latch must clear so the release is said once"
        );

        // ⚠️ THE CASE A SET-ONCE LATCH WOULD GET WRONG. A second drift later in
        // the same process has to be reported again; a latch that only ever sets
        // would reproduce this very bug one level up.
        assert!(note_engine_drift(&state, &behind), "a later episode");
        assert!(
            state.engine_drift_reported.load(Ordering::Acquire),
            "a second drift episode must speak again, not inherit the first one's silence"
        );
    }

    #[test]
    fn a_draining_host_does_not_hide_the_drift_underneath_it() {
        use std::sync::atomic::Ordering;

        // The call sites decide on `draining || behind`. The drift is evaluated
        // FIRST there precisely so short-circuiting on draining cannot skip the
        // observation and carry a stale latch into the next episode.
        let state = AppState::new(swarm_terminal::JournalLimits::new(2048, 64));
        let mut status = drift_status(OTHER_ENGINE);
        status.draining = true;

        assert!(note_engine_drift(&state, &status));
        assert!(
            state.engine_drift_reported.load(Ordering::Acquire),
            "a drifting engine is still drifting while the host drains"
        );
    }

    use swarm_domain::{ProviderKind, WorkerId, WorkerProfile, WorkerRole, WorkerSessionId};

    #[tokio::test]
    async fn restart_all_saves_final_selection_and_retains_binding_on_cleanup_failure() {
        assert_stop_route_preserves_context(false).await;
    }

    #[tokio::test]
    async fn direct_worker_stop_saves_selection_and_retains_binding_on_cleanup_failure() {
        assert_stop_route_preserves_context(true).await;
    }

    /// ⚠️ ONLY THE WORKERS BEHIND A SETTING ARE STOPPED (ADR 0132). Two run,
    /// one started before Queen releases was turned on; the fake host fails the
    /// first stop it is asked for, so nothing is restarted, and the one session
    /// it was asked to stop has to be the one behind. The list is the store's,
    /// not the caller's.
    #[tokio::test]
    async fn restarting_for_settings_stops_only_the_workers_behind_them() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("settings.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let mut sessions = Vec::new();
        // "current" starts first, so restarting every worker would ask the host
        // to stop it first.
        for name in ["current", "behind"] {
            let worker = store
                .create_worker(
                    name,
                    ProviderKind::ClaudeCode,
                    &format!("/workspace/{name}"),
                    false,
                    0,
                )
                .unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            store
                .record_worker_launch_choices(
                    worker.id,
                    session,
                    &swarm_persistence::LaunchChoices {
                        remote_control: Some(false),
                        queen_releases: Some(name == "current"),
                        task_reads: Some(false),
                        system_access: Some(swarm_domain::SystemAccess::None),
                        swarm_skills_off: Some(String::new()),
                        other_mcp: None,
                    },
                    0,
                )
                .unwrap();
            sessions.push(session);
        }
        store.set_queen_releases(true, 10).unwrap();
        let state = Arc::new(
            AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(swarm_terminal::HostClient::new(&socket), "fixture"),
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer fixture".parse().unwrap(),
        );
        let listed = settings_restart(State(state.clone()), headers.clone())
            .await
            .unwrap()
            .0;
        assert_eq!(
            serde_json::to_value(&listed).unwrap()["workers"],
            serde_json::json!([{
                "worker_id": store.active_worker_sessions().unwrap().iter()
                    .find(|active| active.session_id == sessions[1]).unwrap().worker_id,
                "name": "behind",
                "settings": ["queen_releases"],
            }])
        );

        let serve = async {
            let mut asked_to_stop = None;
            for kind in ["ping", "stop_retained"] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["type"], kind);
                let response = if kind == "ping" {
                    serde_json::json!({"type":"pong","protocol_version":16})
                } else {
                    asked_to_stop = Some(request["session_id"].clone());
                    serde_json::json!({"type":"error","code":"fixture","message":"stop refused"})
                };
                let mut response = serde_json::to_vec(&response).unwrap();
                response.push(b'\n');
                stream.get_mut().write_all(&response).await.unwrap();
            }
            asked_to_stop
        };
        let restart = restart_workers_for_settings(State(state), headers);
        let (asked_to_stop, restarted) = tokio::join!(serve, restart);
        assert!(restarted.is_err(), "the fixture refused the stop");
        assert_eq!(asked_to_stop, Some(serde_json::json!(sessions[1])));
        assert_eq!(
            store.active_worker_sessions().unwrap().len(),
            2,
            "a refused stop releases no session"
        );
    }

    async fn assert_stop_route_preserves_context(direct_stop: bool) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("restart.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store.ensure_queen("/workspace").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let selected = swarm_domain::ProviderConversationId::new();
        let state = Arc::new(
            AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(swarm_terminal::HostClient::new(&socket), "fixture"),
        );
        let serve = async {
            for kind in ["ping", "stop_retained", "list_sessions", "stop"] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["type"], kind);
                let response = match kind {
                    "ping" | "stop" => serde_json::json!({"type":"pong","protocol_version":16}),
                    "stop_retained" => serde_json::json!({"type":"acknowledged"}),
                    "list_sessions" => serde_json::json!({"type":"sessions","sessions":[{
                        "session_id":session,"running":false,"stop_pending_release":true,
                        "resources":null,"last_output_at":null,
                        "provider_selection":{"revision":2,"conversation":selected}
                    }]}),
                    _ => unreachable!(),
                };
                if kind == "stop" {
                    assert_eq!(
                        store
                            .get_worker_profile(worker.id)
                            .unwrap()
                            .provider_conversation_id,
                        Some(selected)
                    );
                }
                let mut response = serde_json::to_vec(&response).unwrap();
                response.push(b'\n');
                stream.get_mut().write_all(&response).await.unwrap();
            }
        };
        let restart = async {
            let mut headers = HeaderMap::new();
            headers.insert(
                axum::http::header::AUTHORIZATION,
                "Bearer fixture".parse().unwrap(),
            );
            if direct_stop {
                assert!(
                    crate::terminal_control::stop(
                        State(state),
                        headers,
                        axum::extract::Path(session.to_string()),
                    )
                    .await
                    .is_err()
                );
            } else {
                assert!(restart_all_workers(State(state), headers).await.is_err());
            }
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .active_session_id,
                Some(session)
            );
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(serve, restart);
        })
        .await
        .unwrap();
    }

    fn profile(active_session_id: Option<WorkerSessionId>) -> WorkerProfile {
        WorkerProfile {
            id: WorkerId::new(),
            hive_id: swarm_domain::HiveId::new(),
            name: "Worker".into(),
            description: String::new(),
            role: WorkerRole::Worker,
            provider: ProviderKind::ClaudeCode,
            workspace: "/repo".into(),
            autostart: false,
            position: 0,
            active_session_id,
            provider_conversation_id: None,
            has_session_history: false,
            engagement_expires_at: None,
            created_at: 0,
            updated_at: 0,
            ephemeral: false,
            mark: None,
            board_read: false,
            operator_word: false,
            no_shared_work: false,
            other_mcp: false,
            system_access: swarm_domain::SystemAccess::None,
        }
    }

    #[test]
    fn revives_only_the_workers_that_were_loaded() {
        let loaded_session = WorkerSessionId::new();
        let loaded = profile(Some(loaded_session));
        let sleeping = profile(None);
        let elsewhere = profile(Some(WorkerSessionId::new()));
        let running = std::iter::once(loaded_session).collect();

        let revive = loaded_workers(&[loaded.clone(), sleeping, elsewhere], &running);

        assert_eq!(revive, vec![loaded.id]);
    }

    #[test]
    fn revives_nothing_when_the_engine_held_no_workers() {
        let running = std::collections::HashSet::new();

        assert!(loaded_workers(&[profile(Some(WorkerSessionId::new()))], &running).is_empty());
    }
}
