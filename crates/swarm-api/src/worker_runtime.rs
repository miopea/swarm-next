use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use axum::http::StatusCode;
use swarm_domain::{
    ProviderConversationId, ProviderKind, WorkerId, WorkerProfile, WorkerRole, WorkerSessionId,
};
use swarm_terminal::{
    ClaudeConversationStart, CodexConversationStart, HostRequest, HostResponse, TerminalSize,
};

use crate::{
    ApiError, AppState, WorkerViewFacts, session_worktree, session_worktree::SessionWorkspace,
    task_store, task_store_error, terminal_host::request_host, worker_view,
};

/// Turns the terminal host's serde error into the sentence that names the fix.
///
/// THE HOST BEING OLDER THAN THE API IS THE ORDINARY STATE, not an edge case.
/// swarm-terminal-host is a separate service that deliberately survives an API
/// reload so worker terminals are not killed mid-turn, so every build that adds
/// a `HostRequest` speaks a protocol the running host does not — until the worker
/// engine update runs.
///
/// Matched on "unknown variant" alone rather than on a named request. The first
/// version of this checked for `start_shell` specifically, which meant the next
/// host request added would reproduce the same unreadable failure and need the
/// same fix again. What the operator saw was serde's variant list: "unknown
/// variant `start_shell`, expected one of `ping`, `host_status`, ..." — accurate
/// and useless, because it says nothing about what to do.
fn host_too_old_for(error: &ApiError, attempted: &str) -> Option<ApiError> {
    error.message.contains("unknown variant").then(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "terminal_host_too_old",
            format!(
                "the terminal host is older than this build and does not know how to \
                 {attempted}; run the worker engine update to replace it"
            ),
        )
    })
}

/// Whether this provider gets a per-worker MCP config minted for it.
///
/// ⚠️ A NAMED FUNCTION BECAUSE THE CONDITION IS THE FIX. It was written inline
/// as `profile.provider == ProviderKind::ClaudeCode`, and that one comparison is
/// the whole of why a Codex worker had no swarm tools: the bridge, the
/// per-worker token and the config file all already existed and were fenced off
/// from it. Reported as "the Codex worker gets the assignment notification but
/// has no swarm tools in its session, so it cannot open the task or read its
/// body, and cannot move it to review."
///
/// The reporter tried to supply a config by hand and could not — "the working
/// config uses a per-worker token that only swarm can mint" — which is exactly
/// right, and is why this had to be fixed here rather than documented.
///
/// Inline, it was also untestable: restoring the old comparison broke no test,
/// which is how a one-line fix ships and then quietly comes back.
///
/// THE ALPHA PROVIDERS STAY OUT on purpose. They start bare, none of their CLIs
/// is installed on this machine, and minting a credential for a surface nobody
/// can run would be issuing a secret on speculation.
const fn provider_reaches_the_board(provider: ProviderKind) -> bool {
    matches!(provider, ProviderKind::ClaudeCode | ProviderKind::Codex)
}

pub(super) fn automation_admitted(state: &AppState, provider: ProviderKind) -> bool {
    match task_store(state).and_then(|store| {
        store
            .operator_presence(crate::unix_timestamp())
            .map_err(|error| task_store_error(&error))
    }) {
        Ok(presence) => swarm_domain::permits_automation_in(provider, presence.mode),
        Err(error) => {
            tracing::warn!(message = %error.message, "automatic startup deferred: presence unavailable");
            false
        }
    }
}

pub(super) async fn start_worker_process(
    state: &AppState,
    worker_id: WorkerId,
    size: TerminalSize,
) -> Result<crate::WorkerView, ApiError> {
    let _guard = state.worker_lifecycle.lock().await;
    let result = start_worker_process_unlocked(state, worker_id, size).await;
    if result.is_ok() {
        task_store(state)?
            .clear_worker_return_attention(worker_id)
            .map_err(|error| task_store_error(&error))?;
        forget_worker_failure(state, worker_id).await;
    }
    result
}

/// Exclusive lifecycle ownership proves no in-process return is still launching.
pub(super) fn recover_worker_returns_if_idle(state: &AppState) -> Result<(), ApiError> {
    if let Ok(_lifecycle) = state.worker_lifecycle.try_lock() {
        let count = task_store(state)?
            .recover_interrupted_worker_returns()
            .map_err(|error| task_store_error(&error))?;
        if count > 0 {
            state.control_room_notify.notify_waiters();
        }
    }
    Ok(())
}

/// Caller holds lifecycle ownership: an abandoned start cannot still be local work.
pub(super) fn require_confirmed_worker_return(
    state: &AppState,
    worker_id: WorkerId,
) -> Result<(), ApiError> {
    task_store(state)?
        .recover_interrupted_worker_returns()
        .map_err(|error| task_store_error(&error))?;
    if task_store(state)?
        .worker_return_attention()
        .map_err(|error| task_store_error(&error))?
        .contains_key(&worker_id)
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "worker_return_needs_review",
            "Automatic start is paused after an unresolved maintenance return; inspect recovery before retrying.",
        ));
    }
    Ok(())
}

pub(super) async fn start_queen_worker_process(
    state: &AppState,
    worker_id: WorkerId,
    size: TerminalSize,
) -> Result<crate::WorkerView, ApiError> {
    let _guard = state.worker_lifecycle.lock().await;
    require_confirmed_worker_return(state, worker_id)?;
    let profile = task_store(state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    // The adapter's earlier policy check may predate another lifecycle operation
    // or a presence/provider change. Revalidate the actual start under ownership.
    if !automation_admitted(state, profile.provider) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "provider_automation_deferred",
            "Queen startup is deferred by current provider or presence policy; assigned work is unchanged",
        ));
    }
    // A running worker is not woken, so nothing holds it (ADR 0250).
    if profile.active_session_id.is_none()
        && let Some(reason) =
            crate::spare_workers::start_refusal(state, task_store(state)?, worker_id).await?
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "spare_worker_held",
            reason,
        ));
    }
    start_worker_process_unlocked(state, worker_id, size).await
}

/// Wakes the worker a card's answer is for, unless it is a spare worker Swarm
/// holds (ADR 0252) or one Queen or the operator put to sleep (ADR 0295).
/// Returns why the wake was held; `None` when the worker was started or was
/// already running. A held answer stays queued for the worker's next run.
pub(super) async fn wake_for_answer(
    state: &AppState,
    worker_id: WorkerId,
    size: TerminalSize,
) -> Result<Option<String>, ApiError> {
    let _guard = state.worker_lifecycle.lock().await;
    let store = task_store(state)?;
    let profile = store
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    // A running worker is not woken, so nothing holds it (ADR 0250).
    if profile.active_session_id.is_none()
        && let Some(reason) = crate::spare_workers::start_refusal(state, store, worker_id).await?
    {
        return Ok(Some(reason));
    }
    start_worker_process_unlocked(state, worker_id, size).await?;
    store
        .clear_worker_return_attention(worker_id)
        .map_err(|error| task_store_error(&error))?;
    forget_worker_failure(state, worker_id).await;
    Ok(None)
}

/// A claimed wake must still own eligible work after waiting for lifecycle access.
pub(super) async fn start_coordinator_worker_process(
    state: &AppState,
    action: &swarm_persistence::CoordinatorWorkerWake,
    size: TerminalSize,
) -> Result<Option<crate::WorkerView>, ApiError> {
    let _guard = state.worker_lifecycle.lock().await;
    require_confirmed_worker_return(state, action.worker_id)?;
    let store = task_store(state)?;
    if !store
        .coordinator_wake_can_start(action)
        .map_err(|error| task_store_error(&error))?
    {
        return Ok(None);
    }
    let profile = store
        .get_worker_profile(action.worker_id)
        .map_err(|error| task_store_error(&error))?;
    if !automation_admitted(state, profile.provider)
        || !crate::runtime::coordinator_start_admission(state)
            .await
            .permits_start()
    {
        return Ok(None);
    }
    // Read again under lifecycle ownership: an order recorded since the claim
    // holds this wake too. The next pass records why (ADR 0250).
    if crate::spare_workers::start_refusal(state, store, action.worker_id)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    start_worker_process_unlocked(state, action.worker_id, size)
        .await
        .map(Some)
}

/// None means cancelled, policy-deferred, or draining, not a failed attempt.
pub(super) async fn revive_worker_process(
    state: &AppState,
    worker_id: WorkerId,
    size: TerminalSize,
) -> Result<Option<crate::WorkerView>, ApiError> {
    let _guard = state.worker_lifecycle.lock().await;
    let store = task_store(state)?;
    if !store
        .worker_revival_pending(worker_id)
        .map_err(|error| task_store_error(&error))?
    {
        return Ok(None);
    }
    let profile = store
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    // Read under the lifecycle lock that a stand-down takes: an intent
    // recorded in the moment before Queen or the operator put the worker to
    // sleep does not bring it back (ADR 0295).
    if profile.active_session_id.is_none()
        && store
            .worker_sleep(worker_id)
            .map_err(|error| task_store_error(&error))?
            .is_some()
    {
        store
            .clear_worker_revival_intent(worker_id)
            .map_err(|error| task_store_error(&error))?;
        return Ok(None);
    }
    if !automation_admitted(state, profile.provider) {
        return Ok(None);
    }
    // A capacity hold is not a failed restart. Keep the durable promise and
    // let the supervisor retry when current machine evidence permits it.
    if !crate::runtime::coordinator_start_admission(state)
        .await
        .permits_start()
    {
        return Ok(None);
    }
    // Recheck after acquiring ownership: another maintenance run may have
    // started after the supervisor's earlier host observation.
    let host = crate::maintenance::host_status_snapshot(state).await?;
    // Evaluated before the `||` so short-circuiting on `draining` cannot skip
    // the observation and leave the latch stale.
    let behind = crate::maintenance::note_engine_drift(state, &host);
    if host.draining || behind {
        return Ok(None);
    }
    start_owed_return_unlocked(state, store, worker_id, size).await
}

/// Starts a worker owed a return and settles the promise. The caller holds the
/// worker lifecycle and has checked the engine.
pub(super) async fn start_owed_return_unlocked(
    state: &AppState,
    store: &swarm_persistence::TaskStore,
    worker_id: WorkerId,
    size: TerminalSize,
) -> Result<Option<crate::WorkerView>, ApiError> {
    let Some(attempt) = store
        .claim_worker_revival_attempt(worker_id, crate::unix_timestamp())
        .map_err(|error| task_store_error(&error))?
    else {
        return Ok(None);
    };
    let result = start_worker_process_unlocked(state, worker_id, size).await;
    if let Err(error) = &result {
        state
            .worker_errors
            .write()
            .await
            .insert(worker_id, error.message.clone());
        // Only an explicit engine refusal proves failure. A lost transport reply
        // or subsequent persistence error may have followed a real launch.
        let attention = if error.code == "terminal_operation_failed" {
            swarm_domain::WorkerReturnAttention::Failed
        } else {
            swarm_domain::WorkerReturnAttention::Unconfirmed
        };
        store
            .record_worker_return_attention(worker_id, attempt, attention)
            .map_err(|error| task_store_error(&error))?;
    } else {
        store
            .complete_worker_revival_attempt(worker_id, attempt)
            .map_err(|error| task_store_error(&error))?;
    }
    // Start outcome and promise settlement share the same lifecycle lock.
    // A caller must not clear a newer promise or overwrite a newer success
    // after this operation gives up ownership.
    result.map(Some)
}

pub(super) async fn start_worker_process_unlocked(
    state: &AppState,
    worker_id: WorkerId,
    size: TerminalSize,
) -> Result<crate::WorkerView, ApiError> {
    let live = reconcile_worker_bindings_unlocked(state).await?;
    let profile = task_store(state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    let is_scout = worker_is_scout(state, worker_id)?;
    if let Some(session_id) = profile.active_session_id
        && live.contains_key(&session_id)
    {
        let last_output_at = live.get(&session_id).copied().flatten();
        return Ok(worker_view(
            profile,
            WorkerViewFacts {
                running: true,
                system_role: is_scout.then_some("scout"),
                last_output_at,
                ..WorkerViewFacts::default()
            },
        ));
    }
    if profile.active_session_id.is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "worker_recovery_pending",
            "This worker has unresolved startup recovery. Its existing session is preserved; inspect recovery before starting another process.",
        ));
    }
    let mcp_config = if provider_reaches_the_board(profile.provider) {
        state
            .agent_bridge
            .as_ref()
            .map(|bridge| bridge.ensure_worker_config(worker_id))
            .transpose()
            .map_err(|error| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "agent_config_unavailable",
                    error.to_string(),
                )
            })?
    } else {
        None
    };
    let launch_choices = write_claude_launch_settings(state, &profile);
    // The Hive's worker model, written after the grants because both share the
    // file and each owns only its own key (ADR 0116). A model that cannot be
    // applied must not stop a worker starting either: the start is recorded with
    // whatever the file names, so a Hive that names a model counts this worker
    // as not yet on it rather than assuming it is.
    let launched_with = match (profile.provider, state.agent_bridge.as_ref()) {
        (ProviderKind::ClaudeCode, Some(bridge)) => Some(
            bridge
                .apply_worker_model(worker_id, profile.role)
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not apply the Hive's worker model to this worker");
                    bridge.worker_model_in_file(worker_id)
                }),
        ),
        _ => None,
    };

    let fork = queen_conversation_fork(state, &profile).await;
    let request = provider_start_request(state, worker_id, &profile, size, mcp_config, fork)?;
    let response = request_host(state, request).await.map_err(|error| {
        host_too_old_for(&error, "start this worker's provider").unwrap_or(error)
    })?;
    let HostResponse::SessionStarted { session_id } = response else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "terminal host returned an unexpected response",
        ));
    };
    if let Err(error) = task_store(state)?.bind_worker_session(worker_id, session_id) {
        let _ = request_host(state, HostRequest::Stop { session_id }).await;
        return Err(task_store_error(&error));
    }
    crate::workers::record_worker_repository(task_store(state)?, &profile).await;
    if let Some(launched_with) = launched_with
        && let Err(error) = task_store(state)?.record_worker_launch_model(
            worker_id,
            session_id,
            launched_with.as_deref(),
            crate::unix_timestamp(),
        )
    {
        // Unrecorded reads as "not on the Hive's model", the honest direction.
        tracing::warn!(%error, "could not record the model this worker started with");
    }
    record_launch_choices(task_store(state)?, worker_id, session_id, launch_choices);
    forget_worker_failure(state, worker_id).await;
    state.control_room_notify.notify_waiters();
    let profile = task_store(state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    let is_scout = worker_is_scout(state, worker_id)?;
    Ok(worker_view(
        profile,
        WorkerViewFacts {
            running: true,
            system_role: is_scout.then_some("scout"),
            ..WorkerViewFacts::default()
        },
    ))
}

/// The path a session starts in, and whether the host must be told to allow a
/// workspace outside the configured roots.
///
/// Shared by the agent start path and the scratch shell so the two cannot drift
/// on the question of what counts as contained.
///
/// BOTH SIDES MUST JUDGE THE SAME PATH.
///
/// This decides whether to send the override; the terminal host then decides
/// whether to honour the roots, and it CANONICALIZES first. Comparing the
/// stored string here while the host compares the resolved target means the
/// two agree on every ordinary path and disagree on exactly one shape: a
/// symlink sitting inside a root that points outside it. There the stored
/// path looks contained, so no override is sent, and the host resolves the
/// target, finds it outside, and refuses.
///
/// That is not hypothetical. The RCG Development Installer's workspace is
/// /home/bschleifer/projects/rcg/rcg-dev-install, a symlink to
/// /home/bschleifer/rcg-dev-install, with the roots set to
/// /home/bschleifer/projects. It had never started a session in its entire
/// existence, and every existence check anyone ran passed, because `is_dir()`
/// follows symlinks.
///
/// Canonicalizing is not a relaxation. The host still applies the same roots
/// rule to the same resolved path it always did; this only stops the caller
/// deciding the question from different evidence. Containment is established
/// at worker creation by `resolve_workspace_path`, which refuses a symlink
/// outright and stores the canonical target — so a worker created through
/// that path can never reach here in this shape, and one that does got its
/// row written some other way.
///
/// A path that cannot be resolved falls back to the stored form rather than
/// failing: the host will refuse it and now says why.
fn workspace_and_root_override(state: &AppState, workspace: &str) -> (PathBuf, bool) {
    let resolved = PathBuf::from(expand_home(workspace));
    let judged = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
    let allow_outside_roots = !state
        .workspace_roots
        .iter()
        .any(|root| judged.starts_with(root));
    (resolved, allow_outside_roots)
}

/// The directory this worker's session actually runs in.
///
/// Almost always the checkout. A worker that SHARES its checkout with an older
/// worker gets a worktree of its own instead, because `.git/index` belongs to
/// the worktree and two sessions staging into one index produce a commit whose
/// message and diff describe different changes -- with a clean `git status`
/// throughout. See `session_worktree` for the incident and the deliberate limits.
///
/// ⚠️ NEVER FAILS THE START. Every failure here returns the checkout, which is
/// precisely today's behaviour: the hazard stays, and the worker runs. A
/// provisioning problem that grounded a worker would be a worse fault than the
/// rare collision it is guarding against, and the operator could not route
/// around it.
fn session_workspace(state: &AppState, worker_id: WorkerId, checkout: PathBuf) -> PathBuf {
    let Ok(profiles) = task_store(state).and_then(|store| {
        store
            .list_worker_profiles()
            .map_err(|error| task_store_error(&error))
    }) else {
        return checkout;
    };
    let SessionWorkspace::Worktree { path, branch } =
        session_worktree::decide(&profiles, worker_id, &checkout)
    else {
        return checkout;
    };
    match session_worktree::ensure(&checkout, &path, &branch) {
        Ok(()) => path,
        Err(error) => {
            tracing::warn!(
                %error,
                worktree = %path.display(),
                "could not provision this worker a worktree; starting it in the shared checkout"
            );
            checkout
        }
    }
}

/// Records the choices a Claude worker's new session started with (ADR 0132).
/// A record that cannot be written must not stop a worker that has started.
fn record_launch_choices(
    store: &swarm_persistence::TaskStore,
    worker_id: WorkerId,
    session_id: WorkerSessionId,
    choices: Option<swarm_persistence::LaunchChoices>,
) {
    if let Some(choices) = choices
        && let Err(error) = store.record_worker_launch_choices(
            worker_id,
            session_id,
            &choices,
            crate::unix_timestamp(),
        )
    {
        // Unrecorded is judged by when each setting last changed, which still
        // names this worker if one changes after it started.
        tracing::warn!(%error, "could not record the settings this worker started with");
    }
}

/// The approved-command grants and the operator's choices, written beside a
/// Claude worker's config before it starts. Each writer owns only its own key in
/// the shared file; the model writer that follows owns another.
///
/// Returns what the launch carries, to be recorded once the session exists, so
/// Swarm can say which running workers started before a choice changed (ADR
/// 0132). `None` for a worker these choices do not reach.
fn write_claude_launch_settings(
    state: &AppState,
    profile: &WorkerProfile,
) -> Option<swarm_persistence::LaunchChoices> {
    // Before the check below: a worker moved off Claude loses them too.
    let other_mcp = write_other_mcp_servers(state, profile);
    let bridge = state.agent_bridge.as_ref()?;
    if profile.provider != ProviderKind::ClaudeCode {
        return None;
    }
    let worker_id = profile.id;
    // Refreshed on every start, so a grant approved since the last one takes
    // effect and one whose task has left the board stops existing. The host
    // finds this by deriving it from the MCP config path above; nothing needs
    // to be passed, which is what keeps this off the wire protocol.
    let system_access = match bridge.ensure_worker_settings(worker_id) {
        Ok(_) => Some(profile.system_access),
        Err(error) => {
            // A grant that cannot be written must not stop a worker starting.
            // The worker then runs without it and is denied exactly as it is
            // today, which is the safe direction and the state it was already in.
            tracing::warn!(%error, "could not write the approved-command grants for this worker");
            None
        }
    };
    // Whether this worker connects to Remote Control (ADR 0122). A choice that
    // cannot be written leaves Claude's own default, which is where every
    // worker was before the setting existed.
    let remote_control = bridge
        .apply_worker_remote_control(worker_id)
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "could not write the Remote Control choice for this worker");
            None
        });
    // Whether Queen's review is enough to release code (ADR 0131). A choice
    // that cannot be written leaves the worker without the rule, which is where
    // every worker was before the setting existed.
    let queen_releases = bridge
        .apply_queen_releases(worker_id)
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "could not write the Queen releases choice for this worker");
            None
        });
    // Whether this worker may read production for its own task unasked
    // (ADR 0146). A choice that cannot be written leaves the worker without
    // the rule, so a read is asked for, as before the setting existed.
    let task_reads = bridge.apply_task_reads(worker_id).unwrap_or_else(|error| {
        tracing::warn!(%error, "could not write the task reads choice for this worker");
        None
    });
    // Swarm's skills for this worker's role (ADR 0191). A folder that cannot
    // be written leaves the worker starting with no skills, where every
    // session was before they existed.
    let swarm_skills_off = bridge
        .apply_worker_skills(worker_id, profile.role)
        .map_err(|error| {
            tracing::warn!(%error, "could not write Swarm's skills for this worker");
        })
        .ok();
    Some(swarm_persistence::LaunchChoices {
        remote_control,
        queen_releases,
        task_reads,
        system_access,
        swarm_skills_off,
        other_mcp,
    })
}

/// Lists the operator's other MCP servers beside Swarm's in the worker's config,
/// or takes them out (ADR 0355). Returns whether this launch loads them, `None`
/// when that could not be written.
///
/// Run for every provider that reaches the board: a worker moved off Claude
/// must not keep servers Swarm wrote for Claude.
fn write_other_mcp_servers(state: &AppState, profile: &WorkerProfile) -> Option<bool> {
    if !provider_reaches_the_board(profile.provider) {
        return None;
    }
    let wanted = profile.other_mcp && profile.provider == ProviderKind::ClaudeCode;
    let source = wanted.then(crate::other_mcp::claudes_config).flatten();
    match state.agent_bridge.as_ref()?.apply_other_mcp_servers(
        profile.id,
        &profile.workspace,
        source.as_deref(),
    ) {
        Ok(()) => Some(wanted),
        Err(error) => {
            // The worker still starts, with Swarm's own tools.
            tracing::warn!(%error, "could not write this worker's other MCP servers");
            None
        }
    }
}

/// A start that moves Queen onto a new conversation forked from her current
/// one (ADR 0160). The pin is already on `into` when this exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ConversationFork {
    from: ProviderConversationId,
    into: ProviderConversationId,
}

/// Rotates Queen's conversation at this start when its week is up (ADR 0160).
///
/// A Claude conversation file only ever grows, and one resumed at every start
/// is never old enough for Claude to clean up. So once a week, at a start that
/// is already happening, Queen forks: a new file that begins where the old one
/// stands, while the old one stops being written.
///
/// ⚠️ NEVER FAILS THE START. Every refusal here resumes her conversation as
/// before, and the next start asks again. The engine is asked only once the
/// rotation is otherwise due, so no other start pays for the question.
async fn queen_conversation_fork(
    state: &AppState,
    profile: &WorkerProfile,
) -> Option<ConversationFork> {
    if profile.role != WorkerRole::Queen {
        return None;
    }
    let store = task_store(state).ok()?;
    let now = crate::unix_timestamp();
    let (rotated_at, hold) = match (
        store.pinned_conversation_rotated_at(profile.id),
        store.queen_rotation_hold(now),
    ) {
        (Ok(rotated_at), Ok(hold)) => (rotated_at, hold),
        (Err(error), _) | (_, Err(error)) => {
            tracing::warn!(%error, "could not read whether Queen's conversation is due to rotate");
            return None;
        }
    };
    if let Some(hold) = hold {
        tracing::info!(
            ?hold,
            "Queen's conversation rotation waits for a later start"
        );
    }
    let from = swarm_application::conversation_due_for_rotation(profile, rotated_at, hold, now)?;
    match request_host(state, HostRequest::Ping).await {
        Ok(HostResponse::Pong { protocol_version })
            if swarm_terminal::supports_conversation_fork(protocol_version) => {}
        _ => {
            tracing::info!(
                "Queen's conversation is due to rotate, but the worker engine cannot fork \
                 yet; resuming it until the engine update applies"
            );
            return None;
        }
    }
    let into = ProviderConversationId::new();
    match store.rotate_conversation(profile.id, from, into, now) {
        Ok(true) => Some(ConversationFork { from, into }),
        Ok(false) => None,
        Err(error) => {
            tracing::warn!(%error, "could not rotate Queen's conversation; resuming it");
            None
        }
    }
}

fn provider_start_request(
    state: &AppState,
    worker_id: WorkerId,
    profile: &WorkerProfile,
    size: TerminalSize,
    mcp_config: Option<PathBuf>,
    fork: Option<ConversationFork>,
) -> Result<HostRequest, ApiError> {
    let (checkout, allow_outside_roots) = workspace_and_root_override(state, &profile.workspace);
    let worker_workspace = session_workspace(state, worker_id, checkout);
    let request = match profile.provider {
        // This build read a provider it does not recognise, which happens after
        // a rollback to a release predating that provider. The worker stays
        // VISIBLE so one row cannot take down the roster, but it must not start:
        // there is no adapter for it, and falling back to another provider would
        // run the wrong agent against the operator's repository.
        ProviderKind::Unsupported => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "provider_unsupported",
                "this worker uses a provider this version of Swarm does not support; \
                 update Swarm, or change the worker's provider while it is asleep",
            ));
        }
        ProviderKind::ClaudeCode => {
            // A conversation Claude no longer holds is a lost thread, not a
            // reason the worker cannot run. Refusing to start left seventeen
            // workers permanently unstartable with nothing in the product able
            // to clear them, because Claude prunes its own history on a
            // schedule Swarm does not control.
            //
            // ⚠️ SWARM NO LONGER DECIDES WHETHER THE CONVERSATION IS STILL THERE,
            // and nothing here reads a directory to find out. It used to look for
            // the transcript under swarm-api's own CLAUDE_CONFIG_DIR while Claude
            // is spawned by the terminal host and inherits THAT service's, so the
            // check could report a conversation gone that Claude could open — and
            // then `New` reused a pinned id Claude still held, Claude refused it,
            // and the worker did not start.
            //
            // A returning pinned id is sent as Resume and the HOST asks Claude,
            // in the environment Claude actually runs in. A never-launched
            // profile's preassigned id is different: it is the identity for New,
            // not evidence that a conversation already exists.
            HostRequest::StartClaude {
                workspace: worker_workspace.clone(),
                size,
                conversation: match (
                    fork,
                    profile.provider_conversation_id,
                    profile.has_session_history,
                ) {
                    (Some(ConversationFork { from, into }), _, _) => {
                        ClaudeConversationStart::Fork {
                            from,
                            session_id: into,
                        }
                    }
                    (None, Some(session_id), false) => ClaudeConversationStart::New { session_id },
                    (None, Some(session_id), true) => {
                        ClaudeConversationStart::Resume { session_id }
                    }
                    (None, None, true) => ClaudeConversationStart::Continue,
                    (None, None, false) => {
                        let session_id = task_store(state)?
                            .assign_provider_conversation(worker_id)
                            .map_err(|error| task_store_error(&error))?;
                        ClaudeConversationStart::New { session_id }
                    }
                },
                mcp_config,
                allow_outside_roots,
            }
        }
        // One arm for the three alpha providers, matching the single host
        // request. They start bare: no conversation resume, no MCP config.
        ProviderKind::Gemini | ProviderKind::Grok | ProviderKind::OpenCode => {
            HostRequest::StartAlphaProvider {
                provider: profile.provider,
                workspace: worker_workspace,
                size,
                allow_outside_roots,
            }
        }
        ProviderKind::Codex => HostRequest::StartCodex {
            workspace: worker_workspace,
            size,
            conversation: match (
                profile.provider_conversation_id,
                profile.has_session_history,
            ) {
                (Some(session_id), _) => CodexConversationStart::Resume { session_id },
                (None, true) => CodexConversationStart::Continue,
                _ => CodexConversationStart::New,
            },
            mcp_config,
            allow_outside_roots,
        },
    };
    // ⚠️ SAYS IT COULD NOT CHECK, RATHER THAN ASSUMING THE HOST TOOK IT.
    //
    // `mcp_config` on StartCodex is `#[serde(default)]`, so a host older than
    // this build DROPS it silently and the worker starts with no tools — which
    // is indistinguishable from the defect being fixed. Operator decision
    // 01a05b83 ruled on exactly this shape: "Proceed with a loud warning that
    // says it could not check."
    //
    // The protocol version cannot answer it: this adds a field to an existing
    // request rather than a new request, so PROTOCOL_VERSION does not move and
    // an old host reports the same number a new one does. Nothing here can tell
    // them apart, and that is what is being said out loud.
    if matches!(
        request,
        HostRequest::StartCodex {
            mcp_config: Some(_),
            ..
        }
    ) {
        tracing::info!(
            worker = %profile.name,
            "a Codex worker is starting with swarm tools; a terminal host older than this build \
             ignores that silently and the session comes up without them, exactly as it did before"
        );
    }
    Ok(request)
}

/// Resolves a leading `~` against the operator's home.
///
/// A workspace may be stored with one, and only the resume-history lookup
/// expanded it — the start passed the string through verbatim, so the terminal
/// host was asked to open a directory literally named `~` and the worker could
/// never start. It also made the path fail every workspace-root comparison,
/// because no root begins with a tilde.
fn expand_home(workspace: &str) -> String {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return workspace.to_owned();
    };
    expand_home_against(workspace, &home)
}

pub(crate) fn expand_home_against(workspace: &str, home: &Path) -> String {
    if workspace == "~" {
        home.to_string_lossy().into_owned()
    } else if let Some(relative) = workspace.strip_prefix("~/") {
        home.join(relative).to_string_lossy().into_owned()
    } else {
        workspace.to_owned()
    }
}

/// Whether the conversation Swarm would resume is still the newest one.
///
/// SWARM PINS A CONVERSATION ID AND NEVER LEARNS WHEN THE REAL ONE MOVES.
/// `assign_provider_conversation` sets it once, and `repoint_provider_conversation`
/// is only ever called by an operator. So when somebody resumes a different
/// conversation inside the session — which is exactly what an operator does to
/// recover a thread — Swarm does not find out, and the next start drops the
/// worker back into the older one. That silently regresses a worker's state.
///
/// Measured across this Hive on 2026-09-02: of 39 Claude workers, 3 were
/// pinned to a conversation that was no longer the newest for their workspace.
/// The worst was 6 hours 34 minutes behind.
///
/// NOT USED TO SWITCH AUTOMATICALLY. The operator declined that: picking the
/// newest on their behalf is a guess about which thread they wanted, and a
/// wrong guess is the same regression from the other direction. This only
/// reports, including reporting that it cannot tell — "we need a way to notify
/// if we don't know" were their words, and an unknown that reads as fine is the
/// failure this whole Hive keeps rediscovering.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum ConversationFreshness {
    /// No unresolved drift: the default is provider-confirmed, or is the newest
    /// transcript available to the legacy diagnostic.
    Current,
    /// A newer conversation exists, so a start would resume an older thread.
    Stale {
        newest_conversation: String,
        pinned_last_entry: Option<String>,
        newest_last_entry: String,
    },
    /// Swarm cannot establish which is newest. Reported, never assumed fine.
    ///
    /// `cause` is the machine-readable half and `reason` is the sentence. THEY
    /// ARE NOT REDUNDANT AND THE ORDER MATTERS: every caller deciding anything
    /// reads `cause`, and `reason` is for a human to read afterwards.
    Unknown { cause: UnknownCause, reason: String },
}

/// Why freshness could not be established — as a value, not a sentence.
///
/// ⚠️ THIS EXISTS BECAUSE DISTINCT CASES WERE FLATTENED INTO PROSE ONE LINE
/// AFTER BEING DISTINGUISHED. The resolver knows exactly which happened at the
/// point it gives up; it was throwing that away and keeping only an English
/// description, so the only way back to the fact was matching on the wording.
///
/// Three of these are ordinary diagnostic outcomes and two are faults; the
/// difference is what a person can do about it. A worker that has never run in its workspace has no
/// second thread to choose between, and saying so under "what needs you" is
/// noise — the operator, shown five such rows: "there is nothing I can do about
/// it". A directory that exists and cannot be read is a permissions or
/// filesystem fault, and it is one of the cases where something IS wrong and
/// someone CAN fix it.
///
/// ⚠️ DO NOT RECOVER THE DISTINCTION BY MATCHING `reason`. A human-readable
/// reason is prose written for a person; keying behaviour off its wording makes
/// a display string load-bearing, and the next person to reword the message
/// breaks the detection with no test failing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnknownCause {
    /// The shared diagnostic allowance was exhausted before the scan could
    /// establish a result. This is visible in runtime diagnostics, but it is
    /// not a conversation choice the operator can resolve from Needs You.
    ScanLimitReached,
    /// No project directory exists for this workspace. The worker has never run
    /// here, so there is nothing to be newest. Ordinary.
    NeverRun,
    /// The project directory exists and `read_dir` failed. Permissions or
    /// filesystem. A fault.
    DirectoryUnreadable,
    /// The directory read cleanly and holds no transcripts at all. Claude made
    /// the directory and nothing has been written. Ordinary.
    NoTranscripts,
    /// Transcripts are present and NOT ONE yielded a readable entry. Distinct
    /// from `NoTranscripts` on purpose: files that exist and cannot be read are
    /// the same fault as a directory that cannot be read, one level down, and
    /// collapsing them would hide a file-permission problem behind the benign
    /// never-run case.
    TranscriptsUnreadable,
}

/// ⚠️ SERIALISED AS `{ kind, fault }` SO THE CLIENT NEVER CLASSIFIES.
///
/// The obvious shape is a bare string and it is wrong here: the web would then
/// hold its own list of which causes are faults, and two owners of one fact
/// drift. A cause added in this file and forgotten in the card is the same
/// silent wrong answer the whole ticket is about, so `is_fault` below is the
/// only place that decides and the verdict travels with the value.
impl serde::Serialize for UnknownCause {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let kind = match self {
            Self::ScanLimitReached => "scan_limit_reached",
            Self::NeverRun => "never_run",
            Self::DirectoryUnreadable => "directory_unreadable",
            Self::NoTranscripts => "no_transcripts",
            Self::TranscriptsUnreadable => "transcripts_unreadable",
        };
        let mut out = serializer.serialize_struct("UnknownCause", 2)?;
        out.serialize_field("kind", kind)?;
        out.serialize_field("fault", &self.is_fault())?;
        out.end()
    }
}

impl UnknownCause {
    /// Whether this is something wrong that somebody can fix, as opposed to the
    /// ordinary state of a worker that has never run.
    ///
    /// The card and its badge both read THIS, so a cause added later is
    /// classified once here rather than in each of them.
    pub(crate) const fn is_fault(self) -> bool {
        match self {
            Self::ScanLimitReached | Self::NeverRun | Self::NoTranscripts => false,
            Self::DirectoryUnreadable | Self::TranscriptsUnreadable => true,
        }
    }
}

/// One work allowance shared by the complete diagnostic scan, not per worker.
/// The deadline is cooperative: it cannot interrupt a stalled filesystem call.
pub(crate) struct ConversationScanBudget {
    entries: usize,
    bytes: u64,
    deadline: std::time::Instant,
    pub(crate) exhausted: bool,
}

impl ConversationScanBudget {
    pub(crate) fn new() -> Self {
        Self {
            entries: 4096,
            bytes: 64 * 1024 * 1024,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(6),
            exhausted: false,
        }
    }

    fn reserve(&mut self, entries: usize, bytes: u64) -> bool {
        if self.exhausted
            || std::time::Instant::now() >= self.deadline
            || entries > self.entries
            || bytes > self.bytes
        {
            self.exhausted = true;
            return false;
        }
        self.entries -= entries;
        self.bytes -= bytes;
        true
    }
}

/// Reads entry time from a bounded tail, not mtime: provider cost-state updates
/// can touch an old transcript without advancing its conversation.
/// What a transcript's tail reveals: when it last moved, and whether it holds
/// any conversation at all.
struct TranscriptTail {
    last_entry: String,
    /// False ONLY when the whole file was read and it holds no assistant turn.
    /// A file larger than the tail window is assumed substantive, because the
    /// window cannot prove a negative about the part it did not read.
    substantive: bool,
}

fn read_transcript_tail(
    path: &Path,
    budget: &mut ConversationScanBudget,
) -> Option<TranscriptTail> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    use std::os::unix::fs::OpenOptionsExt as _;
    const TAIL: u64 = 256 * 1024;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let length = metadata.len();
    let read_limit = length.min(TAIL);
    if !budget.reserve(0, read_limit) {
        return None;
    }
    let start = length.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    // Lossy, because the tail can start inside a character: an em dash is three
    // bytes. Strict decoding refused the whole file over that partial first
    // line, which is skipped below anyway, and a sleeping worker's file never
    // moves on, so its notice stayed however often it was retried.
    let mut bytes = Vec::new();
    file.take(read_limit).read_to_end(&mut bytes).ok()?;
    let tail = String::from_utf8_lossy(&bytes);
    // The last well-formed timestamp wins. A partial first line from seeking
    // mid-file is simply skipped rather than guessed at.
    let mut last_entry: Option<String> = None;
    let mut saw_assistant = false;
    for entry in tail
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
    {
        if entry.get("type").and_then(serde_json::Value::as_str) == Some("assistant") {
            saw_assistant = true;
        }
        if let Some(stamp) = entry.get("timestamp").and_then(serde_json::Value::as_str) {
            last_entry = Some(stamp.to_owned());
        }
    }
    Some(TranscriptTail {
        last_entry: last_entry?,
        substantive: saw_assistant || length > TAIL,
    })
}

/// What one pass over a project directory established.
struct TranscriptScan {
    /// The newest transcript that holds a conversation, as (id, last entry).
    newest: Option<(String, String)>,
    pinned_last: Option<String>,
    /// Counted so that "found nothing" can be told from "found transcripts and
    /// could not read one of them".
    transcripts_seen: usize,
    /// Counted apart from `transcripts_seen` so "every transcript is
    /// contentless" is not reported as the file-permission fault it is not.
    readable_seen: usize,
}

/// Reads every transcript in one directory under the SHARED budget, so fault
/// classification cannot restore the unbounded scan it follows.
///
/// Only a conversation in `reported` can be newest: see `conversation_freshness`.
fn scan_transcripts(
    entries: std::fs::ReadDir,
    pinned: &str,
    reported: &HashSet<String>,
    budget: &mut ConversationScanBudget,
) -> TranscriptScan {
    let mut scan = TranscriptScan {
        newest: None,
        pinned_last: None,
        transcripts_seen: 0,
        readable_seen: 0,
    };
    for entry in entries {
        if !budget.reserve(1, 0) {
            break;
        }
        let Ok(entry) = entry else { continue };
        // A transcript is a regular file. Never open a pipe/device or follow a
        // symlink while performing a best-effort diagnostic scan.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        scan.transcripts_seen += 1;
        let Some(tail) = read_transcript_tail(&path, budget) else {
            if budget.exhausted {
                break;
            }
            continue;
        };
        scan.readable_seen += 1;
        if id == pinned {
            scan.pinned_last = Some(tail.last_entry.clone());
        }
        // ⚠️ A TRANSCRIPT WITH NO ASSISTANT TURN CANNOT OUTRANK A REAL ONE.
        // `/clear` writes exactly this: a file holding the command and nothing
        // else, stamped now. Ranking on timestamp alone let that stub beat a
        // conversation of hundreds of turns, and the notice it raised could
        // never be cleared, because the stub stays newest forever.
        if !tail.substantive || !reported.contains(id) {
            continue;
        }
        if scan
            .newest
            .as_ref()
            .is_none_or(|(_, best)| tail.last_entry.as_str() > best.as_str())
        {
            scan.newest = Some((id.to_owned(), tail.last_entry));
        }
    }
    scan
}

/// Forgets a recorded worker failure, in memory AND on the durable record.
///
/// ⚠️ IT DOES NOT RETURN THE SPENT RECOVERY ATTEMPT, deliberately. The
/// stability window is what stops a worker that starts and dies a second later
/// from earning attempt after attempt. Clearing the attempt here -- which reads
/// as the generous thing to do -- would hand exactly that back.
///
/// ⚠️ AND CLEARING THE RECORD IS NOT OPTIONAL. The supervisor reconciles memory
/// FROM the record on every pass, so an error cleared only in memory comes
/// straight back on the next one.
pub(super) async fn forget_worker_failure(state: &AppState, worker_id: WorkerId) {
    state.worker_errors.write().await.remove(&worker_id);
    if let Ok(store) = task_store(state)
        && let Err(error) = store.clear_worker_recovery_failure(worker_id)
    {
        tracing::warn!(
            worker_id = %worker_id,
            message = %error,
            "a cleared worker failure could not be cleared durably"
        );
    }
}

/// Whether a start would resume an older conversation than this worker's own
/// Claude was last in.
///
/// ⚠️ A WORKSPACE DIRECTORY IS NOT THE WORKER'S ALONE. Every Claude started in
/// the same directory writes its transcript there, and only conversations this
/// worker's own sessions reported (`reported`) can outrank the pin. On
/// 2026-10-25 Scout, whose workspace is all of `~/projects`, was reported as
/// resuming an older conversation because of throwaway probe sessions the
/// Swarm Next worker had run in `~/projects`; none of them was Scout's (ADR 0124).
pub(crate) fn conversation_freshness(
    profile: &WorkerProfile,
    projects_root: &Path,
    home: &Path,
    budget: &mut ConversationScanBudget,
    confirmed: &HashMap<WorkerSessionId, swarm_domain::ProviderConversationSelection>,
    reported: &HashSet<String>,
) -> ConversationFreshness {
    if profile.provider == ProviderKind::ClaudeCode
        && profile
            .active_session_id
            .and_then(|session| confirmed.get(&session))
            .is_some_and(|selection| {
                Some(selection.conversation) == profile.provider_conversation_id
            })
    {
        // The engine and persistence already agree on the current session's
        // selected conversation. Another file's timestamp cannot overrule it.
        return ConversationFreshness::Current;
    }
    if !budget.reserve(1, 0) {
        return ConversationFreshness::Unknown {
            cause: UnknownCause::ScanLimitReached,
            reason: "conversation scan limit reached".into(),
        };
    }
    if profile.provider != ProviderKind::ClaudeCode {
        return ConversationFreshness::Current;
    }
    let Some(pinned) = profile.provider_conversation_id else {
        // No pin means `--continue`, which takes the newest by definition.
        return ConversationFreshness::Current;
    };
    let workspace = expand_home_against(&profile.workspace, home);
    // ONE OWNER for the encoding, in swarm-persistence. A copy that forgets the
    // '.' returns an empty listing rather than failing, and every caller reads
    // that as "no transcripts".
    let Some(directory) = swarm_persistence::claude_project_directory(projects_root, &workspace)
    else {
        return ConversationFreshness::Unknown {
            cause: UnknownCause::NeverRun,
            reason: "no Claude project directory exists for this workspace".to_owned(),
        };
    };
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return ConversationFreshness::Unknown {
            cause: UnknownCause::DirectoryUnreadable,
            reason: "the Claude project directory could not be read".to_owned(),
        };
    };
    let scan = scan_transcripts(entries, &pinned.to_string(), reported, budget);
    let TranscriptScan {
        newest,
        pinned_last,
        transcripts_seen,
        readable_seen,
    } = scan;
    if !budget.reserve(0, 0) {
        return ConversationFreshness::Unknown {
            cause: UnknownCause::ScanLimitReached,
            reason: "conversation scan limit reached".into(),
        };
    }
    let Some((newest_id, newest_timestamp)) = newest else {
        return if transcripts_seen == 0 {
            ConversationFreshness::Unknown {
                cause: UnknownCause::NoTranscripts,
                reason: "this workspace has no Claude conversations yet".to_owned(),
            }
        } else if readable_seen == 0 {
            ConversationFreshness::Unknown {
                cause: UnknownCause::TranscriptsUnreadable,
                reason: format!(
                    "none of the {transcripts_seen} conversations in this workspace could be read"
                ),
            }
        } else {
            // Read cleanly, and not one holds a conversation this worker
            // reported. Nothing of its own can be newer than the pin, so there
            // is nothing to tell the operator.
            ConversationFreshness::Current
        };
    };
    if newest_id == pinned.to_string() {
        return ConversationFreshness::Current;
    }
    // ⚠️ THE PIN CANNOT LOSE TO SOMETHING OLDER THAN ITSELF, and it did.
    //
    // The substantive filter above exists to stop an empty STRANGER outranking
    // a real pinned thread. It must not make the PIN itself ineligible. Once
    // the marker began following a `/clear` (10a5150f, operator decision
    // 01a0b8dc), the pin legitimately points at a conversation with no
    // assistant turn yet — so the filter skipped it, chose an OLDER transcript
    // as "newest", and reported Stale for ever after every clear.
    //
    // Observed on the operator's own worker: pinned last entry 18:11:51Z
    // against a "newest" of 14:12:32Z. The pin was four hours NEWER than the
    // thing said to supersede it, and the card still fired.
    //
    // A pin at least as recent as every other transcript is CURRENT whatever
    // it contains. Nothing newer exists, so there is nothing to report.
    if pinned_last
        .as_ref()
        .is_some_and(|pinned_at| pinned_at.as_str() >= newest_timestamp.as_str())
    {
        return ConversationFreshness::Current;
    }
    ConversationFreshness::Stale {
        newest_conversation: newest_id,
        pinned_last_entry: pinned_last,
        newest_last_entry: newest_timestamp,
    }
}

fn worker_is_scout(state: &AppState, worker_id: WorkerId) -> Result<bool, ApiError> {
    task_store(state)?
        .scout_worker_id()
        .map(|scout_id| scout_id == Some(worker_id))
        .map_err(|error| task_store_error(&error))
}

/// Live worker sessions and, where the terminal host reports it, the wall-clock
/// second each one last produced output.
pub(super) type LiveSessions = HashMap<WorkerSessionId, Option<i64>>;

/// Opens a scratch shell in a worker's workspace WITHOUT binding it to that
/// worker.
///
/// The absence of a binding is the whole feature. Swarm decides whether a worker
/// is working, resting or blocked by reading its terminal, and a shell prompt
/// answers none of those questions — bound as a worker session it would classify
/// as permanently Unknown and, worse, make a SLEEPING worker read as awake.
///
/// Nothing sweeps the session away for being unbound: `reconcile_worker_bindings`
/// runs the other direction, releasing DB bindings whose host sessions have
/// vanished. It never terminates a host session that has no binding.
///
/// The worker is only consulted for its workspace. It is not started, not woken,
/// and its state is not touched.
///
/// # Errors
/// Returns an error when the worker is unknown or the host refuses to spawn.
pub(super) async fn open_worker_shell(
    state: &AppState,
    worker_id: WorkerId,
    size: TerminalSize,
) -> Result<WorkerSessionId, ApiError> {
    let profile = task_store(state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    let (workspace, allow_outside_roots) = workspace_and_root_override(state, &profile.workspace);
    // A protocol addition reaches an OLDER host as an unreadable serde error.
    // The terminal host is a separate service that deliberately survives an API
    // reload so worker terminals are not killed, so "the API is new and the host
    // is not" is the ORDINARY state after adding a request, not an edge case.
    // The operator saw: unknown variant `start_shell`, expected one of `ping`,
    // `host_status`, ... which says nothing about what to do.
    let response = request_host(
        state,
        HostRequest::StartShell {
            workspace,
            size,
            allow_outside_roots,
        },
    )
    .await
    .map_err(|error| host_too_old_for(&error, "open a shell").unwrap_or(error))?;
    match response {
        HostResponse::SessionStarted { session_id } => Ok(session_id),
        _ => Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "terminal host returned an unexpected response",
        )),
    }
}

pub(super) async fn reconcile_worker_bindings(state: &AppState) -> Result<LiveSessions, ApiError> {
    let _guard = state.worker_lifecycle.lock().await;
    reconcile_worker_bindings_unlocked(state).await
}

fn reconcile_worker_context(
    state: &AppState,
    session: &swarm_terminal::HostSessionSummary,
) -> Result<(), ApiError> {
    if let (Some(attempt), Some(observation)) = (session.recovery_attempt, session.provider_start)
        && task_store(state)?
            .reconcile_provider_start(
                session.session_id,
                attempt,
                observation.kind,
                observation.conversation,
            )
            .map_err(|error| task_store_error(&error))?
            .is_some()
    {
        state.control_room_notify.notify_waiters();
    }
    if let Some(selection) = session.provider_selection
        && task_store(state)?
            .reconcile_provider_selection(session.session_id, selection)
            .map_err(|error| task_store_error(&error))?
    {
        state.control_room_notify.notify_waiters();
    }
    // Recorded whatever the pin does with them, including while following is
    // suspended: they are what tells this worker's history apart from every
    // other Claude that writes into the same workspace directory. Last, and
    // never fatal: it feeds a report, and must not hold back the pin or a stop.
    for conversation in [
        session
            .provider_start
            .map(|observation| observation.conversation),
        session
            .provider_selection
            .map(|selection| selection.conversation),
    ]
    .into_iter()
    .flatten()
    {
        if let Err(error) = task_store(state).and_then(|store| {
            store
                .record_reported_conversation(session.session_id, conversation)
                .map_err(|error| task_store_error(&error))
        }) {
            tracing::warn!(
                session_id = %session.session_id,
                message = %error.message,
                "a conversation the worker reported could not be recorded"
            );
        }
    }
    Ok(())
}

async fn stop_context_request(
    state: &AppState,
    request: HostRequest,
) -> Result<HostResponse, ApiError> {
    tokio::time::timeout(std::time::Duration::from_secs(3), request_host(state, request))
        .await
        .map_err(|_| ApiError::new(StatusCode::GATEWAY_TIMEOUT, "worker_stop_unconfirmed", "Worker stop or context preservation could not be confirmed; retained evidence is not discarded."))?
}

/// Stops a worker without discarding its final engine-owned context evidence.
/// Callers keep their lifecycle/maintenance ownership until releasing the binding.
pub(super) async fn stop_worker_session_preserving_context(
    state: &AppState,
    session_id: WorkerSessionId,
) -> Result<(), ApiError> {
    let HostResponse::Pong { protocol_version } =
        stop_context_request(state, HostRequest::Ping).await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "Worker engine did not identify its stop protocol.",
        ));
    };
    if !(swarm_terminal::TERMINAL_CONTROL_PROTOCOL_VERSION..=swarm_terminal::PROTOCOL_VERSION)
        .contains(&protocol_version)
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "worker_engine_incompatible",
            "Worker engine version is not supported for context-preserving stop.",
        ));
    }
    let retained = protocol_version >= 15;
    if retained
        && !matches!(
            stop_context_request(state, HostRequest::StopRetained { session_id }).await?,
            HostResponse::Acknowledged
        )
    {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "worker_stop_unconfirmed",
            "Worker engine did not confirm retained stop.",
        ));
    }
    if !retained {
        tracing::warn!(%session_id, protocol_version, "legacy engine stop can preserve only the pre-stop conversation snapshot");
    }
    release_stopped_session(state, session_id, retained).await
}

/// Saves a stopped session's final context and lets the engine release it.
///
/// `retained` says the engine froze the session's evidence when it stopped it:
/// a retained stop, or maintenance admission, which stops the same way
/// (ADR 0156).
pub(super) async fn release_stopped_session(
    state: &AppState,
    session_id: WorkerSessionId,
    retained: bool,
) -> Result<(), ApiError> {
    let HostResponse::Sessions { sessions } =
        stop_context_request(state, HostRequest::ListSessions).await?
    else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "Worker engine did not return final context evidence.",
        ));
    };
    let session = sessions
        .iter()
        .find(|session| session.session_id == session_id)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "worker_context_unavailable",
                "Worker context was not available; no saved-context claim was made.",
            )
        })?;
    if retained && !session.stop_pending_release {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "worker_stop_unconfirmed",
            "Worker engine has not frozen final context evidence.",
        ));
    }
    reconcile_worker_context(state, session)?;
    match stop_context_request(state, HostRequest::Stop { session_id }).await? {
        HostResponse::Acknowledged => Ok(()),
        _ => Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "worker_stop_unconfirmed",
            "Worker engine did not acknowledge stop cleanup.",
        )),
    }
}

async fn reconcile_recovery_successors(
    state: &AppState,
    sessions: &[swarm_terminal::HostSessionSummary],
) -> Result<(), ApiError> {
    let by_id = sessions
        .iter()
        .map(|session| (session.session_id, session))
        .collect::<HashMap<_, _>>();
    for previous in sessions {
        let Some(swarm_terminal::ContinuationRecoveryOutcome::SessionCreated { session_id }) =
            previous.continuation_recovery
        else {
            continue;
        };
        let Some(successor) = by_id.get(&session_id) else {
            continue;
        };
        let (Some(previous_attempt), Some(successor_attempt)) =
            (previous.recovery_attempt, successor.recovery_attempt)
        else {
            continue;
        };
        if previous.running || previous.stop_pending_release {
            continue;
        }
        let owner = task_store(state)?
            .pending_continuation_owner(previous.session_id)
            .map_err(|error| task_store_error(&error))?;
        if task_store(state)?
            .reconcile_continuation_successor(
                previous.session_id,
                previous_attempt,
                successor.session_id,
                successor_attempt,
            )
            .map_err(|error| task_store_error(&error))?
        {
            if let Some(owner) = owner {
                forget_worker_failure(state, owner).await;
            }
            state.control_room_notify.notify_waiters();
        }
    }
    Ok(())
}

async fn reconcile_worker_bindings_unlocked(state: &AppState) -> Result<LiveSessions, ApiError> {
    let response = request_host(state, HostRequest::ListSessions).await?;
    let HostResponse::Sessions { mut sessions } = response else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unexpected_host_response",
            "terminal host returned an unexpected response",
        ));
    };
    let retained = advance_failed_continuations(state, &mut sessions).await?;
    // Session order is arbitrary. Transfer the receipt before consuming the
    // successor's startup evidence or retiring the original dead binding.
    reconcile_recovery_successors(state, &sessions).await?;
    for session in &sessions {
        // The engine authenticated this evidence while the child was alive.
        // It can exit before our next read; retain its final conversation before
        // releasing the binding. Persistence still rejects replaced/manual pins.
        reconcile_worker_context(state, session)?;
        if session.stop_pending_release
            && !matches!(
                stop_context_request(
                    state,
                    HostRequest::Stop {
                        session_id: session.session_id,
                    },
                )
                .await?,
                HostResponse::Acknowledged
            )
        {
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "worker_stop_unconfirmed",
                "Worker engine did not acknowledge retained-session cleanup.",
            ));
        }
    }
    cleanup_recovery_parents(state, &sessions).await?;
    *state.tools_relays.write().await = sessions
        .iter()
        .filter_map(|session| Some((session.session_id, session.provider_tools_relay?)))
        .collect();
    let live = sessions
        .into_iter()
        .filter(|session| session.running && !session.stop_pending_release)
        .map(|session| (session.session_id, session.last_output_at))
        .collect::<LiveSessions>();
    let mut live_ids = live.keys().copied().collect::<HashSet<_>>();
    // Retaining recovery ownership is not evidence of a running child. The
    // returned live map remains truthful while deferred recovery keeps its pin.
    live_ids.extend(retained);
    let released = task_store(state)?
        .release_missing_worker_sessions(&live_ids)
        .map_err(|error| task_store_error(&error))?;
    if !released.is_empty() {
        // Releasing a session detaches a worker from its profile: the roster
        // shows it sleeping while its terminal keeps running under a generated
        // name. That is a large, visible change to make silently, and it went
        // unexplained for hours once because nothing recorded it.
        //
        // Name the sessions, and say which of two very different things
        // happened. An empty host report releases EVERY session at once and
        // means the host lost them. A report that still names other sessions
        // means only these particular ones stopped being listed as running.
        // The old wording asserted the first in both cases, and an
        // investigation into a Queen outage spent its opening steps chasing a
        // host that was fine and reporting ten other sessions.
        //
        // Say what was observed, not what it implies: a session also leaves the
        // live set while pending release, so this is not always an exit. The
        // host logs the exits themselves, and that is where the cause lives.
        let sessions = released
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        if live_ids.is_empty() {
            tracing::warn!(
                released = released.len(),
                %sessions,
                "every worker session was released: the terminal host reported no running sessions at all"
            );
        } else {
            tracing::warn!(
                released = released.len(),
                host_reported_running = live_ids.len(),
                %sessions,
                "worker sessions were released because the terminal host no longer lists them as running; it is still reporting other sessions"
            );
        }
        state.control_room_notify.notify_waiters();
    }
    Ok(live)
}

async fn advance_failed_continuations(
    state: &AppState,
    sessions: &mut Vec<swarm_terminal::HostSessionSummary>,
) -> Result<HashSet<WorkerSessionId>, ApiError> {
    use swarm_domain::{ConversationRecovery, ConversationRecoveryStep};
    use swarm_terminal::ContinuationRecoveryOutcome;
    let mut retained = HashSet::new();
    let mut next = None;
    for session in sessions.iter() {
        let Some(attempt) = session.recovery_attempt else {
            continue;
        };
        if session.running
            || session.stop_pending_release
            || !session.continuation_unavailable
            || !matches!(attempt.step, ConversationRecoveryStep::Continue)
            || ConversationRecovery::from_attempt(attempt).is_none()
            || matches!(
                session.continuation_recovery,
                Some(ContinuationRecoveryOutcome::SessionCreated { .. })
            )
        {
            continue;
        }
        let Some(owner) = task_store(state)?
            .pending_continuation_owner(session.session_id)
            .map_err(|error| task_store_error(&error))?
        else {
            continue;
        };
        retained.insert(session.session_id);
        let message = if session.continuation_recovery
            == Some(ContinuationRecoveryOutcome::LaunchFailed)
        {
            "Continuation could not restore context and the final fresh startup failed. Manual recovery is required; no task was replayed."
        } else {
            if next.is_none() {
                next = Some((session.session_id, attempt, owner));
            }
            "Continuation could not restore context. Recovery is pending; the previous conversation choice is preserved."
        };
        state
            .worker_errors
            .write()
            .await
            .insert(owner, message.into());
    }
    let Some((session_id, attempt, owner)) = next else {
        return Ok(retained);
    };
    // One process operation per reconciliation, with a shared deadline for
    // protocol negotiation, launch and refresh. Expiry defers, never proves loss.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    let operation = async {
        if !matches!(request_host(state, HostRequest::Ping).await?, HostResponse::Pong { protocol_version } if swarm_terminal::supports_continuation_recovery(protocol_version))
        {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "recovery_engine_version",
                "Automatic recovery requires a compatible worker engine. The existing binding is preserved.",
            ));
        }
        let result = request_host(
            state,
            HostRequest::RecoverContinuation {
                session_id,
                attempt,
            },
        )
        .await;
        // Even an error can mean an acknowledgement was lost after creation.
        // Re-read the engine's immutable relationship before considering retry.
        if let HostResponse::Sessions {
            sessions: refreshed,
        } = request_host(state, HostRequest::ListSessions).await?
        {
            *sessions = refreshed;
        }
        result
    };
    match tokio::time::timeout_at(deadline, operation).await {
        Ok(Ok(HostResponse::SessionStarted { .. })) => {
            forget_worker_failure(state, owner).await;
        }
        Ok(Err(error)) => {
            state
                .worker_errors
                .write()
                .await
                .insert(owner, error.message);
        }
        Ok(Ok(_)) | Err(_) => {}
    }
    Ok(retained)
}

async fn cleanup_recovery_parents(
    state: &AppState,
    sessions: &[swarm_terminal::HostSessionSummary],
) -> Result<(), ApiError> {
    for previous in sessions {
        let Some(swarm_terminal::ContinuationRecoveryOutcome::SessionCreated { session_id }) =
            previous.continuation_recovery
        else {
            continue;
        };
        if previous.running || previous.stop_pending_release || previous.session_id == session_id {
            continue;
        }
        if !task_store(state)?
            .continuation_successor_bound(previous.session_id, session_id)
            .map_err(|error| task_store_error(&error))?
        {
            continue;
        }
        // Only the ended parent's immutable identity is released. The durable
        // successor receipt survives an API failure or a lost cleanup reply.
        if !matches!(
            stop_context_request(
                state,
                HostRequest::Stop {
                    session_id: previous.session_id
                }
            )
            .await?,
            HostResponse::Acknowledged
        ) {
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "worker_recovery_cleanup_unconfirmed",
                "Worker engine did not acknowledge recovered-session cleanup.",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    async fn serve_stop_handshake(
        listener: tokio::net::UnixListener,
        snapshot: swarm_terminal::HostSessionSummary,
        version: u16,
        expected: &[&str],
        verify: Option<(
            swarm_persistence::TaskStore,
            WorkerId,
            swarm_domain::ProviderConversationId,
        )>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        for expected in expected {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut request = String::new();
            stream.read_line(&mut request).await.unwrap();
            let request: HostRequest = serde_json::from_str(&request).unwrap();
            assert_eq!(serde_json::to_value(&request).unwrap()["type"], *expected);
            let response = match request {
                HostRequest::Ping => HostResponse::Pong {
                    protocol_version: version,
                },
                HostRequest::ListSessions => HostResponse::Sessions {
                    sessions: vec![snapshot.clone()],
                },
                HostRequest::Stop { .. } => {
                    if let Some((store, worker, conversation)) = &verify {
                        assert_eq!(
                            store
                                .get_worker_profile(*worker)
                                .unwrap()
                                .provider_conversation_id,
                            Some(*conversation),
                            "context must commit before removal"
                        );
                    }
                    HostResponse::Acknowledged
                }
                HostRequest::StopRetained { .. } => HostResponse::Acknowledged,
                _ => panic!("unexpected stop request"),
            };
            let mut response = serde_json::to_vec(&response).unwrap();
            response.push(b'\n');
            stream.get_mut().write_all(&response).await.unwrap();
        }
    }

    fn bare_session_summary(
        session_id: WorkerSessionId,
        running: bool,
    ) -> swarm_terminal::HostSessionSummary {
        swarm_terminal::HostSessionSummary {
            session_id,
            running,
            stop_pending_release: false,
            continuation_unavailable: false,
            continuation_recovery: None,
            provider_executable: None,
            provider_tools_relay: None,
            resources: None,
            last_output_at: None,
            recovery_attempt: None,
            provider_start: None,
            provider_selection: None,
        }
    }

    /// The conversation a worker's own Claude reports is what lets the
    /// freshness check tell its history from another Claude's in the same
    /// directory, so a report that is not recorded silences that check.
    #[test]
    fn a_conversation_the_engine_reports_is_recorded_for_its_worker() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store.ensure_queen("/workspace").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let state = AppState::default().with_task_store(store.clone());
        let started = swarm_domain::ProviderConversationId::new();
        let mut summary = bare_session_summary(session, true);
        summary.provider_selection = Some(swarm_domain::ProviderConversationSelection {
            revision: 1,
            conversation: started,
        });

        reconcile_worker_context(&state, &summary).unwrap();

        assert!(store.reported_conversations().unwrap()[&worker.id].contains(&started.to_string()));
    }

    #[tokio::test]
    async fn retained_stop_commits_context_before_cleanup_and_recovers_after_api_failure() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("stop.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store.ensure_queen("/workspace").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let resumed = swarm_domain::ProviderConversationId::new();
        let snapshot = swarm_terminal::HostSessionSummary {
            session_id: session,
            running: false,
            stop_pending_release: true,
            continuation_unavailable: false,
            continuation_recovery: None,
            provider_executable: None,
            provider_tools_relay: None,
            resources: None,
            last_output_at: None,
            recovery_attempt: None,
            provider_start: None,
            provider_selection: Some(swarm_domain::ProviderConversationSelection {
                revision: 2,
                conversation: resumed,
            }),
        };
        let unavailable = AppState::default()
            .with_terminal_host(swarm_terminal::HostClient::new(&socket), "fixture");
        let restored = AppState::default()
            .with_task_store(store.clone())
            .with_terminal_host(swarm_terminal::HostClient::new(&socket), "fixture");
        let serve = serve_stop_handshake(
            listener,
            snapshot,
            15,
            &[
                "ping",
                "stop_retained",
                "list_sessions",
                "list_sessions",
                "stop",
            ],
            Some((store.clone(), worker.id, resumed)),
        );
        let recover = async {
            assert!(
                stop_worker_session_preserving_context(&unavailable, session)
                    .await
                    .is_err()
            );
            assert_eq!(store.active_worker_sessions().unwrap().len(), 1);
            let live = reconcile_worker_bindings(&restored).await.unwrap();
            assert!(live.is_empty());
            assert!(store.active_worker_sessions().unwrap().is_empty());
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .provider_conversation_id,
                Some(resumed)
            );
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(serve, recover)
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn stop_preserves_context_and_refuses_unfrozen_or_unknown_engines() {
        for (version, frozen, succeeds) in [
            (14, false, true),
            (15, true, true),
            (15, false, false),
            (swarm_terminal::PROTOCOL_VERSION, true, true),
            (swarm_terminal::PROTOCOL_VERSION, false, false),
            (swarm_terminal::PROTOCOL_VERSION + 1, false, false),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("stop.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let store = swarm_persistence::TaskStore::in_memory().unwrap();
            let worker = store.ensure_queen("/workspace").unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            let resumed = swarm_domain::ProviderConversationId::new();
            let snapshot = swarm_terminal::HostSessionSummary {
                session_id: session,
                running: version == 14,
                stop_pending_release: frozen,
                continuation_unavailable: false,
                continuation_recovery: None,
                provider_executable: None,
                provider_tools_relay: None,
                resources: None,
                last_output_at: None,
                recovery_attempt: None,
                provider_start: None,
                provider_selection: Some(swarm_domain::ProviderConversationSelection {
                    revision: 2,
                    conversation: resumed,
                }),
            };
            let state = Arc::new(
                AppState::default()
                    .with_task_store(store.clone())
                    .with_terminal_host(swarm_terminal::HostClient::new(&socket), "fixture"),
            );
            let expected: &[&str] = match (version, frozen) {
                (14, _) => &["ping", "list_sessions", "stop"],
                (version, true) if (15..=swarm_terminal::PROTOCOL_VERSION).contains(&version) => {
                    &["ping", "stop_retained", "list_sessions", "stop"]
                }
                (version, false) if (15..=swarm_terminal::PROTOCOL_VERSION).contains(&version) => {
                    &["ping", "stop_retained", "list_sessions"]
                }
                _ => &["ping"],
            };
            let serve = serve_stop_handshake(
                listener,
                snapshot,
                version,
                expected,
                Some((store.clone(), worker.id, resumed)),
            );
            let ((), stopped) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(
                    serve,
                    crate::workers::stand_worker_down(&state, worker.id, None)
                )
            })
            .await
            .unwrap();
            assert_eq!(stopped.is_ok(), succeeds);
            assert_eq!(store.active_worker_sessions().unwrap().is_empty(), succeeds);
        }
    }

    async fn serve_session_snapshot(
        listener: &tokio::net::UnixListener,
        sessions: Vec<swarm_terminal::HostSessionSummary>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut request = String::new();
        stream.read_line(&mut request).await.unwrap();
        assert!(matches!(
            serde_json::from_str::<HostRequest>(&request).unwrap(),
            HostRequest::ListSessions
        ));
        let mut response = serde_json::to_vec(&HostResponse::Sessions { sessions }).unwrap();
        response.push(b'\n');
        stream.get_mut().write_all(&response).await.unwrap();
    }

    async fn acknowledge_recovery_cleanup(
        listener: &tokio::net::UnixListener,
        store: &swarm_persistence::TaskStore,
        worker: WorkerId,
        previous: WorkerSessionId,
        successor: WorkerSessionId,
        chosen: swarm_domain::ProviderConversationId,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut request = String::new();
        stream.read_line(&mut request).await.unwrap();
        assert!(
            matches!(serde_json::from_str::<HostRequest>(&request).unwrap(), HostRequest::Stop { session_id } if session_id == previous)
        );
        let profile = store.get_worker_profile(worker).unwrap();
        assert_eq!(profile.active_session_id, Some(successor));
        assert_eq!(profile.provider_conversation_id, Some(chosen));
        let mut response = serde_json::to_vec(&HostResponse::Acknowledged).unwrap();
        response.push(b'\n');
        stream.get_mut().write_all(&response).await.unwrap();
    }

    async fn reply_to_recovery_request(
        listener: &tokio::net::UnixListener,
        expected: HostRequest,
        response: Option<HostResponse>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut request = String::new();
        stream.read_line(&mut request).await.unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&request).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        if let Some(response) = response {
            let mut response = serde_json::to_vec(&response).unwrap();
            response.push(b'\n');
            stream.get_mut().write_all(&response).await.unwrap();
        }
    }

    #[tokio::test]
    async fn automatic_continuation_recovery_reconciles_success_and_lost_launch_reply() {
        use swarm_terminal::{
            ContinuationRecoveryOutcome, HostClient, ProviderSessionStartObservation,
        };
        for lost_reply in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("automatic.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let store = swarm_persistence::TaskStore::in_memory().unwrap();
            let worker = store.ensure_queen("/workspace").unwrap();
            let previous = WorkerSessionId::new();
            let successor = WorkerSessionId::new();
            let chosen = swarm_domain::ProviderConversationId::new();
            let (continuation, fresh) = continuation_and_fresh_attempts();
            store.bind_worker_session(worker.id, previous).unwrap();
            let mut parent = swarm_terminal::HostSessionSummary {
                recovery_attempt: Some(continuation),
                continuation_unavailable: true,
                ..bare_session_summary(previous, false)
            };
            let child = swarm_terminal::HostSessionSummary {
                recovery_attempt: Some(fresh),
                provider_start: Some(ProviderSessionStartObservation {
                    conversation: chosen,
                    kind: swarm_domain::ProviderSessionStartKind::New,
                }),
                ..bare_session_summary(successor, true)
            };
            let state = AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(HostClient::new(&socket), "fixture");
            let server = async {
                serve_session_snapshot(&listener, vec![parent.clone()]).await;
                reply_to_recovery_request(
                    &listener,
                    HostRequest::Ping,
                    Some(HostResponse::Pong {
                        protocol_version: swarm_terminal::PROTOCOL_VERSION,
                    }),
                )
                .await;
                reply_to_recovery_request(
                    &listener,
                    HostRequest::RecoverContinuation {
                        session_id: previous,
                        attempt: continuation,
                    },
                    (!lost_reply).then_some(HostResponse::SessionStarted {
                        session_id: successor,
                    }),
                )
                .await;
                parent.continuation_recovery = Some(ContinuationRecoveryOutcome::SessionCreated {
                    session_id: successor,
                });
                serve_session_snapshot(&listener, vec![child, parent]).await;
                acknowledge_recovery_cleanup(
                    &listener, &store, worker.id, previous, successor, chosen,
                )
                .await;
            };
            let ((), result) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(server, reconcile_worker_bindings(&state))
            })
            .await
            .unwrap();
            let live = result.unwrap();
            assert!(live.contains_key(&successor));
            assert!(!live.contains_key(&previous));
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .active_session_id,
                Some(successor)
            );
            assert!(!state.worker_errors.read().await.contains_key(&worker.id));
        }
    }

    #[tokio::test]
    async fn automatic_recovery_on_older_engine_preserves_binding_and_blocks_duplicate_wake() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("older.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store.ensure_queen("/workspace").unwrap();
        let previous = WorkerSessionId::new();
        store.bind_worker_session(worker.id, previous).unwrap();
        let (continuation, _) = continuation_and_fresh_attempts();
        let snapshot = swarm_terminal::HostSessionSummary {
            recovery_attempt: Some(continuation),
            continuation_unavailable: true,
            ..bare_session_summary(previous, false)
        };
        let state = AppState::default()
            .with_task_store(store.clone())
            .with_terminal_host(swarm_terminal::HostClient::new(&socket), "fixture");
        let server = async {
            for _ in 0..2 {
                serve_session_snapshot(&listener, vec![snapshot.clone()]).await;
                reply_to_recovery_request(
                    &listener,
                    HostRequest::Ping,
                    Some(HostResponse::Pong {
                        protocol_version: 15,
                    }),
                )
                .await;
            }
        };
        let client = async {
            assert!(reconcile_worker_bindings(&state).await.unwrap().is_empty());
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .active_session_id,
                Some(previous)
            );
            assert!(
                state.worker_errors.read().await[&worker.id].contains("compatible worker engine")
            );
            assert!(
                start_worker_process_unlocked(
                    &state,
                    worker.id,
                    TerminalSize {
                        columns: 80,
                        rows: 24
                    }
                )
                .await
                .is_err()
            );
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .active_session_id,
                Some(previous)
            );
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(server, client)
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn automatic_recovery_preserves_exhausted_binding_without_retry_or_fake_liveness() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store.ensure_queen("/workspace").unwrap();
        let previous = WorkerSessionId::new();
        store.bind_worker_session(worker.id, previous).unwrap();
        let (continuation, _) = continuation_and_fresh_attempts();
        let mut snapshots = vec![swarm_terminal::HostSessionSummary {
            recovery_attempt: Some(continuation),
            continuation_unavailable: true,
            continuation_recovery: Some(swarm_terminal::ContinuationRecoveryOutcome::LaunchFailed),
            provider_executable: None,
            provider_tools_relay: None,
            ..bare_session_summary(previous, false)
        }];
        // No engine configured: an accidental retry would be observable.
        let state = AppState::default().with_task_store(store.clone());
        assert!(
            advance_failed_continuations(&state, &mut snapshots)
                .await
                .unwrap()
                .contains(&previous)
        );
        assert!(state.worker_errors.read().await[&worker.id].contains("Manual recovery"));
        store
            .repoint_provider_conversation(worker.id, &swarm_domain::ProviderConversationId::new())
            .unwrap();
        assert!(
            advance_failed_continuations(&state, &mut snapshots)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn recovery_cleanup_lost_reply_preserves_successor_and_reconciles_again() {
        use swarm_terminal::{ContinuationRecoveryOutcome, HostClient};
        use tokio::io::{AsyncBufReadExt, BufReader};
        for removed in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("cleanup.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let store = swarm_persistence::TaskStore::in_memory().unwrap();
            let worker = store.ensure_queen("/workspace").unwrap();
            let chosen = swarm_domain::ProviderConversationId::new();
            store
                .repoint_provider_conversation(worker.id, &chosen)
                .unwrap();
            let previous = WorkerSessionId::new();
            let successor = WorkerSessionId::new();
            let (continuation, fresh) = continuation_and_fresh_attempts();
            store.bind_worker_session(worker.id, previous).unwrap();
            assert!(
                store
                    .reconcile_continuation_successor(previous, continuation, successor, fresh)
                    .unwrap()
            );
            let parent = swarm_terminal::HostSessionSummary {
                recovery_attempt: Some(continuation),
                continuation_recovery: Some(ContinuationRecoveryOutcome::SessionCreated {
                    session_id: successor,
                }),
                ..bare_session_summary(previous, false)
            };
            let child = swarm_terminal::HostSessionSummary {
                recovery_attempt: Some(fresh),
                ..bare_session_summary(successor, true)
            };
            let state = AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(HostClient::new(&socket), "fixture");
            let server = async {
                serve_session_snapshot(&listener, vec![parent.clone(), child.clone()]).await;
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut request = String::new();
                stream.read_line(&mut request).await.unwrap();
                assert!(
                    matches!(serde_json::from_str::<HostRequest>(&request).unwrap(), HostRequest::Stop { session_id } if session_id == previous)
                );
                // Drop the connection without any response, both when cleanup
                // happened and when the engine retained the parent.
            };
            let ((), first) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(server, reconcile_worker_bindings(&state))
            })
            .await
            .unwrap();
            assert!(first.is_err());
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .active_session_id,
                Some(successor)
            );
            let server = async {
                let snapshots = if removed {
                    vec![child]
                } else {
                    vec![parent, child]
                };
                serve_session_snapshot(&listener, snapshots).await;
                if !removed {
                    acknowledge_recovery_cleanup(
                        &listener, &store, worker.id, previous, successor, chosen,
                    )
                    .await;
                }
            };
            let replacement_api = AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(HostClient::new(&socket), "replacement");
            let ((), second) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(server, reconcile_worker_bindings(&replacement_api))
            })
            .await
            .unwrap();
            assert!(second.unwrap().contains_key(&successor));
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .active_session_id,
                Some(successor)
            );
        }
    }

    #[tokio::test]
    async fn successor_reconciliation_precedes_startup_and_dead_binding_release() {
        use swarm_domain::{
            ConversationRecoveryState, ProviderConversationId, ProviderSessionStartKind,
        };
        use swarm_terminal::{
            ContinuationRecoveryOutcome, HostClient, ProviderSessionStartObservation,
        };
        for scenario in ["normal", "reopened", "manual", "missing", "wrong_attempt"] {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("successor.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let store = swarm_persistence::TaskStore::in_memory().unwrap();
            let worker = store.ensure_queen("/workspace").unwrap();
            let previous = WorkerSessionId::new();
            let successor = WorkerSessionId::new();
            let (continuation, fresh) = continuation_and_fresh_attempts();
            store.bind_worker_session(worker.id, previous).unwrap();
            if scenario == "reopened" {
                assert!(
                    store
                        .reconcile_continuation_successor(previous, continuation, successor, fresh)
                        .unwrap()
                );
            }
            let chosen = ProviderConversationId::new();
            if scenario == "manual" {
                store
                    .repoint_provider_conversation(worker.id, &chosen)
                    .unwrap();
            }
            let mut summaries = vec![swarm_terminal::HostSessionSummary {
                recovery_attempt: Some(continuation),
                continuation_recovery: Some(ContinuationRecoveryOutcome::SessionCreated {
                    session_id: successor,
                }),
                ..bare_session_summary(previous, false)
            }];
            if scenario != "missing" {
                summaries.insert(
                    0,
                    swarm_terminal::HostSessionSummary {
                        recovery_attempt: Some(if scenario == "wrong_attempt" {
                            continuation
                        } else {
                            fresh
                        }),
                        provider_start: Some(ProviderSessionStartObservation {
                            conversation: chosen,
                            kind: ProviderSessionStartKind::New,
                        }),
                        ..bare_session_summary(successor, true)
                    },
                );
            }
            let state = AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(HostClient::new(&socket), "fixture");
            let ((), result) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(
                    async {
                        serve_session_snapshot(&listener, summaries).await;
                        if matches!(scenario, "normal" | "reopened") {
                            acknowledge_recovery_cleanup(
                                &listener, &store, worker.id, previous, successor, chosen,
                            )
                            .await;
                        }
                    },
                    reconcile_worker_bindings(&state)
                )
            })
            .await
            .unwrap();
            let live = result.unwrap();
            assert_eq!(live.contains_key(&successor), scenario != "missing");
            let profile = store.get_worker_profile(worker.id).unwrap();
            if matches!(scenario, "normal" | "reopened") {
                assert_eq!(profile.active_session_id, Some(successor));
                assert_eq!(profile.provider_conversation_id, Some(chosen));
                assert!(matches!(
                    store
                        .provider_recovery_outcomes(&[successor])
                        .unwrap()
                        .get(&successor),
                    Some(ConversationRecoveryState::Fresh { .. })
                ));
            } else {
                assert_eq!(profile.active_session_id, None);
                if scenario == "manual" {
                    assert_eq!(profile.provider_conversation_id, Some(chosen));
                }
            }
        }
    }

    fn continuation_and_fresh_attempts() -> (
        swarm_domain::ConversationRecoveryAttempt,
        swarm_domain::ConversationRecoveryAttempt,
    ) {
        use swarm_domain::{
            ConversationRecovery, ConversationRecoveryEvidence, ConversationRecoveryState,
        };
        let mut recovery = ConversationRecovery::new(None, true);
        let ConversationRecoveryState::Attempt {
            attempt: continuation,
        } = recovery.state()
        else {
            panic!("continue");
        };
        recovery.observe(
            continuation,
            ConversationRecoveryEvidence::ContextUnavailable,
        );
        let ConversationRecoveryState::Attempt { attempt: fresh } = recovery.state() else {
            panic!("fresh");
        };
        (continuation, fresh)
    }

    #[tokio::test]
    async fn exited_provider_evidence_is_saved_before_release_but_cannot_override_a_new_binding() {
        use swarm_domain::{
            ConversationRecovery, ConversationRecoveryEvidence, ConversationRecoveryState,
            ProviderConversationId, ProviderConversationSelection, ProviderSessionStartKind,
        };
        use swarm_terminal::{HostClient, HostSessionSummary, ProviderSessionStartObservation};

        for scenario in ["startup", "selection", "manual", "replacement"] {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("host.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let store = swarm_persistence::TaskStore::in_memory().unwrap();
            let worker = store.ensure_queen("/workspace").unwrap();
            let original = ProviderConversationId::new();
            let resumed = ProviderConversationId::new();
            let manual = ProviderConversationId::new();
            store
                .repoint_provider_conversation(worker.id, &original)
                .unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            let mut recovery = ConversationRecovery::new(Some(original), true);
            let ConversationRecoveryState::Attempt { attempt } = recovery.state() else {
                panic!("expected exact attempt");
            };
            recovery.observe(attempt, ConversationRecoveryEvidence::ContextUnavailable);
            let ConversationRecoveryState::Attempt { attempt } = recovery.state() else {
                panic!("expected continuation");
            };
            let mut summaries = vec![HostSessionSummary {
                recovery_attempt: Some(attempt),
                provider_start: (scenario != "selection").then_some(
                    ProviderSessionStartObservation {
                        conversation: resumed,
                        kind: ProviderSessionStartKind::Resumed,
                    },
                ),
                provider_selection: (scenario != "startup").then_some(
                    ProviderConversationSelection {
                        revision: 2,
                        conversation: resumed,
                    },
                ),
                ..bare_session_summary(session, false)
            }];
            if scenario == "manual" {
                store
                    .repoint_provider_conversation(worker.id, &manual)
                    .unwrap();
            }
            let replacement = WorkerSessionId::new();
            if scenario == "replacement" {
                store.release_worker_session(session).unwrap();
                store.bind_worker_session(worker.id, replacement).unwrap();
                summaries.push(bare_session_summary(replacement, true));
            }
            let state = AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(HostClient::new(socket), "fixture-operator");
            let serve = serve_session_snapshot(&listener, summaries);
            let ((), reconciled) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(serve, reconcile_worker_bindings(&state))
            })
            .await
            .unwrap();
            let live = reconciled.unwrap();
            assert!(!live.contains_key(&session));
            assert_eq!(live.contains_key(&replacement), scenario == "replacement");
            let expected = match scenario {
                "manual" => manual,
                "replacement" => original,
                _ => resumed,
            };
            assert_eq!(
                store
                    .get_worker_profile(worker.id)
                    .unwrap()
                    .provider_conversation_id,
                Some(expected),
                "{scenario}"
            );
            assert_eq!(
                store.active_worker_sessions().unwrap().len(),
                usize::from(scenario == "replacement")
            );
        }
    }

    #[test]
    fn codex_saved_conversation_wins_over_session_history() {
        use swarm_terminal::{CodexConversationStart, HostRequest, TerminalSize};

        let root = tempfile::tempdir().unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let mut profile = store
            .create_worker(
                "Codex",
                swarm_domain::ProviderKind::Codex,
                &root.path().to_string_lossy(),
                false,
                1,
            )
            .unwrap();
        let state = crate::AppState::default()
            .with_workspace_roots(vec![root.path().to_path_buf()])
            .with_task_store(store);
        let chosen = "22222222-2222-4222-8222-222222222222".parse().unwrap();
        for (identity, history, expected) in [
            (
                Some(chosen),
                false,
                CodexConversationStart::Resume { session_id: chosen },
            ),
            (
                Some(chosen),
                true,
                CodexConversationStart::Resume { session_id: chosen },
            ),
            (None, true, CodexConversationStart::Continue),
            (None, false, CodexConversationStart::New),
        ] {
            profile.provider_conversation_id = identity;
            profile.has_session_history = history;
            let request = super::provider_start_request(
                &state,
                profile.id,
                &profile,
                TerminalSize::default(),
                None,
                None,
            )
            .unwrap();
            let HostRequest::StartCodex { conversation, .. } = request else {
                panic!("Codex must not switch providers");
            };
            assert_eq!(conversation, expected);
        }
    }

    #[test]
    fn claude_uses_its_assigned_identity_as_new_once_then_resumes_it() {
        use swarm_terminal::{ClaudeConversationStart, HostRequest, TerminalSize};

        let root = tempfile::tempdir().unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let profile = store
            .create_worker(
                "Daisy",
                swarm_domain::ProviderKind::ClaudeCode,
                &root.path().to_string_lossy(),
                false,
                1,
            )
            .unwrap();
        let conversation = profile
            .provider_conversation_id
            .expect("a new Claude profile owns its future conversation identity");
        assert!(!profile.has_session_history);
        let state = crate::AppState::default()
            .with_workspace_roots(vec![root.path().to_path_buf()])
            .with_task_store(store.clone());

        let first = super::provider_start_request(
            &state,
            profile.id,
            &profile,
            TerminalSize::default(),
            None,
            None,
        )
        .unwrap();
        assert!(matches!(
            first,
            HostRequest::StartClaude {
                conversation: ClaudeConversationStart::New { session_id },
                ..
            } if session_id == conversation
        ));

        let session = WorkerSessionId::new();
        store.bind_worker_session(profile.id, session).unwrap();
        store.release_worker_session(session).unwrap();
        let returning = store.get_worker_profile(profile.id).unwrap();
        assert!(returning.has_session_history);
        let next = super::provider_start_request(
            &state,
            returning.id,
            &returning,
            TerminalSize::default(),
            None,
            None,
        )
        .unwrap();
        assert!(matches!(
            next,
            HostRequest::StartClaude {
                conversation: ClaudeConversationStart::Resume { session_id },
                ..
            } if session_id == conversation
        ));
    }

    #[test]
    fn a_rotating_start_asks_claude_to_fork_into_the_conversation_swarm_pinned() {
        use swarm_terminal::{ClaudeConversationStart, HostRequest, TerminalSize};

        let root = tempfile::tempdir().unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let profile = store
            .create_worker(
                "Daisy",
                swarm_domain::ProviderKind::ClaudeCode,
                &root.path().to_string_lossy(),
                false,
                1,
            )
            .unwrap();
        let state = crate::AppState::default()
            .with_workspace_roots(vec![root.path().to_path_buf()])
            .with_task_store(store);
        let fork = super::ConversationFork {
            from: swarm_domain::ProviderConversationId::new(),
            into: swarm_domain::ProviderConversationId::new(),
        };

        let request = super::provider_start_request(
            &state,
            profile.id,
            &profile,
            TerminalSize::default(),
            None,
            Some(fork),
        )
        .unwrap();

        assert!(matches!(
            request,
            HostRequest::StartClaude {
                conversation: ClaudeConversationStart::Fork { from, session_id },
                ..
            } if from == fork.from && session_id == fork.into
        ));
    }

    /// Queen after a conversation of hers has run, so her next start resumes it.
    fn queen_who_has_run(store: &swarm_persistence::TaskStore) -> swarm_domain::WorkerProfile {
        let queen = store.ensure_queen("/workspace").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.release_worker_session(session).unwrap();
        store.get_worker_profile(queen.id).unwrap()
    }

    /// Whether Queen's start forks, against an engine that answers a ping with
    /// `protocol_version`. `asked` says whether the engine must be pinged; one
    /// that is not is simply never answered.
    async fn fork_against_engine(
        store: &swarm_persistence::TaskStore,
        queen: &swarm_domain::WorkerProfile,
        protocol_version: u16,
        asked: bool,
    ) -> Option<super::ConversationFork> {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("engine.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let state = AppState::default()
            .with_task_store(store.clone())
            .with_terminal_host(swarm_terminal::HostClient::new(&socket), "fixture");
        let engine = tokio::spawn(async move {
            reply_to_recovery_request(
                &listener,
                HostRequest::Ping,
                Some(HostResponse::Pong { protocol_version }),
            )
            .await;
        });
        let fork = super::queen_conversation_fork(&state, queen).await;
        if asked {
            engine.await.unwrap();
        } else {
            engine.abort();
        }
        fork
    }

    #[tokio::test]
    async fn a_due_queen_forks_on_an_engine_that_can_read_the_fork() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = queen_who_has_run(&store);
        let pinned = queen.provider_conversation_id.unwrap();

        let fork = fork_against_engine(&store, &queen, swarm_terminal::PROTOCOL_VERSION, true)
            .await
            .expect("a conversation no rotation started is due");

        assert_eq!(fork.from, pinned);
        assert_ne!(fork.into, pinned);
        assert_eq!(
            store
                .get_worker_profile(queen.id)
                .unwrap()
                .provider_conversation_id,
            Some(fork.into),
            "the pin moves before the launch, so the start is recorded on the new conversation"
        );
        let rotations = store.conversation_rotations(queen.id).unwrap();
        assert_eq!(rotations.len(), 1);
        assert_eq!(
            (rotations[0].previous, rotations[0].conversation),
            (pinned, fork.into)
        );
    }

    #[tokio::test]
    async fn a_due_queen_resumes_on_an_engine_too_old_to_fork() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = queen_who_has_run(&store);

        let fork = fork_against_engine(&store, &queen, 18, true).await;

        assert_eq!(fork, None);
        assert_eq!(
            store
                .get_worker_profile(queen.id)
                .unwrap()
                .provider_conversation_id,
            queen.provider_conversation_id
        );
        assert!(store.conversation_rotations(queen.id).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_conversation_rotated_this_week_is_resumed() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = queen_who_has_run(&store);
        let fork = fork_against_engine(&store, &queen, swarm_terminal::PROTOCOL_VERSION, true)
            .await
            .unwrap();
        let rotated = store.get_worker_profile(queen.id).unwrap();

        let again =
            fork_against_engine(&store, &rotated, swarm_terminal::PROTOCOL_VERSION, false).await;

        assert_eq!(again, None);
        assert_eq!(rotated.provider_conversation_id, Some(fork.into));
        assert_eq!(store.conversation_rotations(queen.id).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_automation_run_that_reached_queen_puts_her_rotation_off() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        // The run reaches her in one session, and that session ends before
        // the run finishes: the start that follows is the one that must wait.
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        store.set_queen_automation_enabled(true, 99).unwrap();
        store.request_queen_automation_run(100).unwrap();
        store.claim_queen_automation(101).unwrap().unwrap();
        store.release_worker_session(session).unwrap();
        let queen = store.get_worker_profile(queen.id).unwrap();

        let fork =
            fork_against_engine(&store, &queen, swarm_terminal::PROTOCOL_VERSION, false).await;

        assert_eq!(fork, None);
        assert!(store.conversation_rotations(queen.id).unwrap().is_empty());
    }

    /// ⚠️ THE CHAIN, NOT THE LINKS. The last fix in this session passed a test
    /// of its own file, passed a test of the file it handed to, and delivered
    /// nothing -- because no test crossed the boundary where the value was
    /// dropped. So this one starts at the request a worker start actually
    /// builds and finishes by staging a file in each tree: the API's election,
    /// git's provisioning and the path the host is handed, in one assertion
    /// chain.
    #[test]
    fn the_second_worker_in_a_checkout_is_started_in_a_worktree_of_its_own() {
        let home = tempfile::tempdir().unwrap();
        let checkout = home.path().join("repo");
        std::fs::create_dir(&checkout).unwrap();
        let git = |directory: &std::path::Path, arguments: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(directory)
                .args(arguments)
                .output()
                .expect("git runs");
            assert!(
                output.status.success(),
                "git {arguments:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        };
        git(
            &checkout,
            &["-c", "init.defaultBranch=main", "init", "--quiet"],
        );
        git(
            &checkout,
            &["config", "user.email", "worker@example.invalid"],
        );
        git(&checkout, &["config", "user.name", "Worker"]);
        std::fs::write(checkout.join("first.txt"), "first\n").unwrap();
        git(&checkout, &["add", "first.txt"]);
        git(&checkout, &["commit", "--quiet", "-m", "first"]);

        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let workspace = checkout.to_string_lossy().into_owned();
        let older = store
            .create_worker("Platform", ProviderKind::ClaudeCode, &workspace, false, 1)
            .unwrap();
        let newer = store
            .create_worker(
                "Platform · Codex",
                ProviderKind::ClaudeCode,
                &workspace,
                false,
                2,
            )
            .unwrap();
        let state = AppState::default()
            .with_workspace_roots(vec![home.path().to_path_buf()])
            .with_task_store(store.clone());

        let workspace_of = |profile: &WorkerProfile| {
            let request = provider_start_request(
                &state,
                profile.id,
                profile,
                TerminalSize::default(),
                None,
                None,
            );
            let HostRequest::StartClaude { workspace, .. } = request.unwrap() else {
                panic!("a Claude worker starts with StartClaude");
            };
            workspace
        };
        let held = workspace_of(&older);
        let moved = workspace_of(&newer);

        assert_eq!(
            held, checkout,
            "the worker that was there first keeps the checkout and the ordinary \
             on-main workflow"
        );
        assert_eq!(
            moved,
            checkout
                .join(".claude")
                .join("worktrees")
                .join(newer.id.to_string()),
            "the second worker is handed a worktree, and it is keyed by the full \
             worker id"
        );

        // And the point of all of it: the two trees cannot stage into one index.
        std::fs::write(held.join("from-checkout.txt"), "a\n").unwrap();
        git(&held, &["add", "from-checkout.txt"]);
        std::fs::write(moved.join("from-worktree.txt"), "b\n").unwrap();
        git(&moved, &["add", "from-worktree.txt"]);
        assert_eq!(
            git(&held, &["diff", "--cached", "--name-only"]),
            "from-checkout.txt"
        );
        assert_eq!(
            git(&moved, &["diff", "--cached", "--name-only"]),
            "from-worktree.txt",
            "one session's commit absorbing another's staged changes is the \
             corruption this exists to make impossible"
        );
    }

    use super::*;

    #[tokio::test]
    async fn unresolved_return_blocks_queen_and_task_wakes_without_contacting_host() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Return fixture",
                ProviderKind::ClaudeCode,
                "/fictional",
                true,
                1,
            )
            .unwrap();
        let state = AppState::default().with_task_store(store.clone());
        for attention in [None, Some(swarm_domain::WorkerReturnAttention::Failed)] {
            store
                .record_worker_revival_intents(&[worker.id], 1)
                .unwrap();
            let attempt = store
                .claim_worker_revival_attempt(worker.id, 2)
                .unwrap()
                .unwrap();
            if let Some(attention) = attention {
                store
                    .record_worker_return_attention(worker.id, attempt, attention)
                    .unwrap();
            }
            let error = start_queen_worker_process(&state, worker.id, TerminalSize::default())
                .await
                .err()
                .unwrap();
            assert_eq!(error.code, "worker_return_needs_review");
            let wake = swarm_persistence::CoordinatorWorkerWake {
                action_id: "fictional-wake".to_owned(),
                worker_id: worker.id,
                task_id: swarm_domain::TaskId::new(),
            };
            let error = start_coordinator_worker_process(&state, &wake, TerminalSize::default())
                .await
                .err()
                .unwrap();
            assert_eq!(error.code, "worker_return_needs_review");
            assert_eq!(
                store.worker_return_attention().unwrap().get(&worker.id),
                Some(&attention.unwrap_or(swarm_domain::WorkerReturnAttention::Unconfirmed))
            );
            assert!(state.worker_lifecycle.try_lock().is_ok());
        }
    }

    #[tokio::test]
    async fn revival_rechecks_cancellation_and_policy_before_host_contact() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Experimental", ProviderKind::Gemini, "/workspace", false, 1)
            .unwrap();
        let state = AppState::default().with_task_store(store.clone());
        store
            .record_worker_revival_intents(&[worker.id], 1)
            .unwrap();
        store
            .set_manual_presence(
                Some(swarm_domain::PresenceMode::NightWatch),
                crate::unix_timestamp(),
            )
            .unwrap();
        assert!(
            revive_worker_process(&state, worker.id, TerminalSize::default())
                .await
                .unwrap()
                .is_none()
        );
        assert!(store.worker_revival_pending(worker.id).unwrap());
        assert!(state.worker_errors.read().await.is_empty());
        assert!(state.worker_recovery_attempts.read().await.is_empty());
        store
            .set_manual_presence(
                Some(swarm_domain::PresenceMode::AtHive),
                crate::unix_timestamp(),
            )
            .unwrap();
        store.clear_worker_revival_intent(worker.id).unwrap();
        assert!(
            revive_worker_process(&state, worker.id, TerminalSize::default())
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn unavailable_capacity_preserves_the_post_update_return_promise() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Return", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .record_worker_revival_intents(&[worker.id], 1)
            .unwrap();
        let state = AppState::default().with_task_store(store.clone());
        assert!(
            revive_worker_process(&state, worker.id, TerminalSize::default())
                .await
                .unwrap()
                .is_none()
        );
        assert!(store.worker_revival_pending(worker.id).unwrap());
        assert!(state.worker_errors.read().await.is_empty());
        assert!(state.worker_recovery_attempts.read().await.is_empty());
    }

    #[tokio::test]
    async fn queen_start_rechecks_presence_after_waiting_for_lifecycle_ownership() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Experimental", ProviderKind::Gemini, "/workspace", false, 1)
            .unwrap();
        store
            .set_manual_presence(
                Some(swarm_domain::PresenceMode::Reachable),
                crate::unix_timestamp(),
            )
            .unwrap();
        let state = AppState::default().with_task_store(store.clone());
        let guard = state.worker_lifecycle.lock().await;
        let pending_state = state.clone();
        let pending = tokio::spawn(async move {
            start_queen_worker_process(&pending_state, worker.id, TerminalSize::default()).await
        });
        store
            .set_manual_presence(
                Some(swarm_domain::PresenceMode::NightWatch),
                crate::unix_timestamp(),
            )
            .unwrap();
        drop(guard);
        let error = pending.await.unwrap().unwrap_err();
        assert_eq!(error.code, "provider_automation_deferred");
        assert!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .active_session_id
                .is_none()
        );
    }

    #[tokio::test]
    async fn coordinator_start_rechecks_task_after_waiting_for_lifecycle_ownership() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/queen").unwrap();
        let worker = store
            .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let task = store.create_task("Consumer", "/workspace").unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store
            .assign_task_to_worker_as(
                task.id,
                worker.id,
                &swarm_domain::TaskActivityActor::worker(queen.id),
            )
            .unwrap();
        let wake = store
            .claim_coordinator_worker_wakes(10, &[])
            .unwrap()
            .remove(0);
        assert!(store.coordinator_wake_can_start(&wake).unwrap());
        // No host is configured: contacting it would fail rather than return a hold.
        let state = AppState::default().with_task_store(store.clone());
        let guard = state.worker_lifecycle.lock().await;
        let pending_state = state.clone();
        let pending = tokio::spawn(async move {
            start_coordinator_worker_process(&pending_state, &wake, TerminalSize::default()).await
        });
        store
            .transition_task(task.id, swarm_domain::TaskState::Blocked)
            .unwrap();
        drop(guard);
        assert!(pending.await.unwrap().unwrap().is_none());
        assert!(
            store
                .get_worker_profile(worker.id)
                .unwrap()
                .active_session_id
                .is_none()
        );
        assert!(state.worker_errors.read().await.is_empty());
    }

    /// Builds the start request for a worker whose workspace is `workspace`,
    /// with `root` as the only configured root, and reports whether the
    /// override was sent.
    #[cfg(unix)]
    fn override_sent_for(workspace: &Path, root: &Path) -> bool {
        use swarm_domain::ProviderKind;

        let state = crate::AppState::default().with_workspace_roots(vec![root.to_path_buf()]);
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let profile = store
            .create_worker(
                "Installer",
                ProviderKind::Codex,
                &workspace.to_string_lossy(),
                false,
                1,
            )
            .unwrap();
        let state = state.with_task_store(store);
        match provider_start_request(
            &state,
            profile.id,
            &profile,
            TerminalSize::default(),
            None,
            None,
        )
        .unwrap()
        {
            HostRequest::StartCodex {
                allow_outside_roots,
                ..
            }
            | HostRequest::StartClaude {
                allow_outside_roots,
                ..
            } => allow_outside_roots,
            other => panic!("unexpected start request: {other:?}"),
        }
    }

    /// A symlink inside a root, pointing outside it, is the one shape where the
    /// two sides of this decision disagreed.
    ///
    /// This side chose whether to send the override; the terminal host decided
    /// whether to honour the roots, and it canonicalizes first. Comparing the
    /// stored string here against the resolved target there agrees on every
    /// ordinary path and splits on exactly this one — the stored path looks
    /// contained, so no override went, and the host resolved the target, found
    /// it outside, and refused.
    ///
    /// The RCG Development Installer sat in exactly this shape and had never
    /// started a session in its entire existence. Every existence check anyone
    /// ran passed, because `is_dir` follows symlinks.
    #[cfg(unix)]
    #[test]
    fn a_symlink_inside_a_root_pointing_outside_it_is_judged_by_where_it_lands() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("projects");
        let outside = directory.path().join("elsewhere");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let link = root.join("dev-install");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        assert!(
            override_sent_for(&link, &root),
            "the target is outside the root, so the host will refuse without the override"
        );
    }

    /// And the ordinary contained case is unchanged — no override is sent, so
    /// the host applies the roots rule exactly as before. Relaxing this is what
    /// would let a symlink dropped in a root run an agent anywhere on the box,
    /// and nothing here does that: the host still applies the same rule to the
    /// same resolved path.
    #[cfg(unix)]
    #[test]
    fn a_real_directory_inside_a_root_still_gets_no_override() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("projects");
        let workspace = root.join("petal");
        std::fs::create_dir_all(&workspace).unwrap();

        assert!(
            !override_sent_for(&workspace, &root),
            "contained work must still be held to the roots"
        );
    }

    /// A symlink inside a root that points somewhere else inside the same root
    /// is contained, and must not be handed an override just for being a link.
    #[cfg(unix)]
    #[test]
    fn a_symlink_that_lands_back_inside_the_root_is_still_contained() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("projects");
        let real = root.join("petal");
        std::fs::create_dir_all(&real).unwrap();
        let link = root.join("petal-alias");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert!(
            !override_sent_for(&link, &root),
            "resolving inside the root is contained, however it was reached"
        );
    }

    /// A CODEX WORKER GETS A CONFIG MINTED FOR IT, and an alpha provider does not.
    ///
    /// This is the entire fix for "the Codex worker gets the assignment
    /// notification but has no swarm tools in its session" — one comparison that
    /// used to name Claude alone. It is asserted here because ablating the
    /// original inline condition broke NOTHING: the line that mattered had no
    /// test, which is how a one-line fix ships and then quietly comes back.
    ///
    /// The alpha providers are asserted OUT rather than left unmentioned. They
    /// start bare and none of their CLIs is installed here, so minting a
    /// per-worker bearer token for them would be issuing a credential for a
    /// surface nobody can run.
    #[test]
    fn a_codex_worker_is_given_swarm_tools_and_an_alpha_provider_is_not() {
        assert!(provider_reaches_the_board(ProviderKind::ClaudeCode));
        assert!(
            provider_reaches_the_board(ProviderKind::Codex),
            "this is the defect: the bridge and the token already existed and Codex was fenced out"
        );

        for bare in [
            ProviderKind::Gemini,
            ProviderKind::Grok,
            ProviderKind::OpenCode,
        ] {
            assert!(
                !provider_reaches_the_board(bare),
                "{bare:?} starts bare; minting it a token would issue a credential for a surface \
                 nobody can run"
            );
        }
    }

    /// A workspace stored with a tilde was expanded when looking for resume
    /// history and not when starting the worker, so the terminal host was asked
    /// to open a directory literally named `~`. One worker on the operator's
    /// roster was stored that way and could never start.
    #[test]
    fn a_workspace_written_with_a_tilde_means_the_same_thing_everywhere() {
        let home = Path::new("/home/bschleifer");
        assert_eq!(
            expand_home_against("~/projects/rcg/rcg-dev-install", home),
            "/home/bschleifer/projects/rcg/rcg-dev-install"
        );
        assert_eq!(expand_home_against("~", home), "/home/bschleifer");
        // An absolute path is already what it says, and a tilde inside one is
        // part of the name rather than a reference to home.
        assert_eq!(expand_home_against("/srv/petal", home), "/srv/petal");
        assert_eq!(expand_home_against("/srv/~petal", home), "/srv/~petal");
    }

    /// Writes a transcript whose LAST entry carries `last`, and whose mtime is
    /// deliberately touched afterwards so a check keying on modification time
    /// would get the wrong answer.
    fn transcript(directory: &Path, id: &str, last: &str) {
        std::fs::create_dir_all(directory).unwrap();
        let body = format!(
            "{{\"type\":\"user\",\"timestamp\":\"2026-01-01T00:00:00.000Z\"}}\n\
             {{\"type\":\"assistant\",\"timestamp\":\"{last}\"}}\n\
             {{\"type\":\"cost-state\",\"sessionId\":\"{id}\"}}\n"
        );
        std::fs::write(directory.join(format!("{id}.jsonl")), body).unwrap();
    }

    /// The conversations a worker's own Claude reported, as the scan reads them.
    fn own(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    /// Writes what `/clear` leaves behind: the command and nothing else. No
    /// assistant turn ever lands in it, and it is stamped at the moment the
    /// operator cleared.
    fn clear_stub(directory: &Path, id: &str, last: &str) {
        std::fs::create_dir_all(directory).unwrap();
        let body = format!(
            "{{\"type\":\"mode\",\"sessionId\":\"{id}\"}}\n\
             {{\"type\":\"user\",\"timestamp\":\"{last}\"}}\n\
             {{\"type\":\"system\",\"timestamp\":\"{last}\"}}\n"
        );
        std::fs::write(directory.join(format!("{id}.jsonl")), body).unwrap();
    }

    /// ⚠️ THE OPERATOR TYPED `/clear` AND COULD NEVER CLEAR THE NOTICE.
    ///
    /// Measured on the operator's Hive 2026-09-18. The D365 worker's pin was
    /// correct — 328 user turns — and `/clear` wrote a second transcript
    /// holding the command alone, stamped 23 hours later. Ranking on the last
    /// entry alone, the stub won, so Swarm reported newer history that did not
    /// exist. Retrying the check could not help: the stub stays newest forever,
    /// and every `/clear` mints another one.
    #[test]
    fn a_clear_stub_does_not_outrank_the_conversation_it_followed() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/d365-solutions");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        transcript(
            &projects.join(&slug),
            "11111111-1111-4111-8111-111111111111",
            "2026-09-17T20:14:23.417Z",
        );
        clear_stub(
            &projects.join(&slug),
            "22222222-2222-4222-8222-222222222222",
            "2026-09-18T19:26:28.245Z",
        );

        let profile = worker_profile(
            &workspace,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222",
            ]),
        );

        assert!(
            matches!(freshness, ConversationFreshness::Current),
            "a transcript with no assistant turn is not newer history: {freshness:?}"
        );
    }

    /// ⚠️ THE REGRESSION THE OPERATOR CAUGHT, and it was two of my own fixes
    /// colliding rather than either being wrong alone.
    ///
    /// One fix stopped a contentless transcript being "newest", so a `/clear`
    /// stub could not outrank a real thread. A later one made the marker FOLLOW
    /// a clear (operator decision 01a0b8dc). Together they meant the pin
    /// legitimately pointed at a conversation with no assistant turn yet, the
    /// filter skipped it, an OLDER transcript was chosen as newest, and the card
    /// fired for ever after every clear.
    ///
    /// Measured on the operator's own worker 2026-09-19: pinned last entry
    /// 18:11:51Z against a "newest" of 14:12:32Z. The pin was four hours NEWER
    /// than the thing said to supersede it.
    #[test]
    fn a_pin_newer_than_every_other_transcript_is_current_even_when_empty() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/d365-solutions");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        // The real thread the worker used before the clear.
        transcript(
            &projects.join(&slug),
            "11111111-1111-4111-8111-111111111111",
            "2026-09-19T14:12:32.232Z",
        );
        // The post-clear conversation the marker now points at: newer, empty.
        clear_stub(
            &projects.join(&slug),
            "22222222-2222-4222-8222-222222222222",
            "2026-09-19T18:11:51.946Z",
        );

        let profile = worker_profile(
            &workspace,
            Some("22222222-2222-4222-8222-222222222222"),
            true,
        );
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222",
            ]),
        );

        assert!(
            matches!(freshness, ConversationFreshness::Current),
            "a pin newer than everything else cannot be superseded by something \
             older: {freshness:?}"
        );
    }

    /// A real conversation started after the pin STILL reports stale. Asserted
    /// beside the stub case on purpose: a guard that silenced both would read
    /// as a pass on the test above while destroying the feature.
    #[test]
    fn a_real_conversation_newer_than_the_pin_is_still_stale() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/sculpt-studio");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        transcript(
            &projects.join(&slug),
            "11111111-1111-4111-8111-111111111111",
            "2026-09-18T18:21:27.149Z",
        );
        // Cleared, and then WORKED IN, which is what makes it real.
        transcript(
            &projects.join(&slug),
            "22222222-2222-4222-8222-222222222222",
            "2026-09-18T20:27:33.284Z",
        );

        let profile = worker_profile(
            &workspace,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222",
            ]),
        );

        match freshness {
            ConversationFreshness::Stale {
                newest_conversation,
                ..
            } => assert_eq!(newest_conversation, "22222222-2222-4222-8222-222222222222"),
            other => panic!("a worked-in conversation is genuinely newer history: {other:?}"),
        }
    }

    /// ⚠️ ANOTHER CLAUDE IN THE SAME DIRECTORY IS NOT THIS WORKER'S HISTORY.
    ///
    /// On 2026-10-25 Scout, whose workspace is all of `~/projects`, was
    /// running the conversation the operator wanted and was reported as
    /// resuming an older one. The "newer" transcripts were throwaway probes
    /// the Swarm Next worker had run in `~/projects`. Asserted beside the stale case
    /// above, so a guard that silenced both cannot pass.
    #[test]
    fn a_newer_conversation_this_worker_never_reported_is_not_its_history() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        let pinned = "11111111-1111-4111-8111-111111111111";
        transcript(&projects.join(&slug), pinned, "2026-10-23T23:21:42.989Z");
        transcript(
            &projects.join(&slug),
            "22222222-2222-4222-8222-222222222222",
            "2026-10-26T01:03:45.326Z",
        );

        let profile = worker_profile(&workspace, Some(pinned), true);
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[pinned]),
        );

        assert_eq!(freshness, ConversationFreshness::Current);
    }

    /// Every transcript is a stub. That is not the file-permission fault, and
    /// reporting it as one would send the operator after a problem they do not
    /// have.
    #[test]
    fn a_workspace_holding_only_stubs_is_current_not_unreadable() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/only-stubs");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        clear_stub(
            &projects.join(&slug),
            "11111111-1111-4111-8111-111111111111",
            "2026-09-18T19:26:28.245Z",
        );
        clear_stub(
            &projects.join(&slug),
            "22222222-2222-4222-8222-222222222222",
            "2026-09-18T19:27:00.000Z",
        );

        let profile = worker_profile(
            &workspace,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222",
            ]),
        );

        assert!(
            matches!(freshness, ConversationFreshness::Current),
            "stubs read cleanly; they are not unreadable transcripts: {freshness:?}"
        );
    }

    /// THE PINNED CONVERSATION GOING STALE IS THE DEFECT, and it regresses a
    /// worker's state silently: Swarm resumes an older thread and nothing says
    /// so. Measured on the operator's Hive 2026-09-02, 3 of 39 Claude workers
    /// were in this position, the worst 6h34m behind.
    #[test]
    fn a_pinned_conversation_that_is_not_the_newest_is_reported_stale() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/scout");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        transcript(
            &projects.join(&slug),
            "11111111-1111-4111-8111-111111111111",
            "2026-09-02T00:57:40.565Z",
        );
        transcript(
            &projects.join(&slug),
            "22222222-2222-4222-8222-222222222222",
            "2026-09-02T02:13:26.742Z",
        );

        let profile = worker_profile(
            &workspace,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222",
            ]),
        );

        match freshness {
            ConversationFreshness::Stale {
                newest_conversation,
                newest_last_entry,
                pinned_last_entry,
            } => {
                assert_eq!(newest_conversation, "22222222-2222-4222-8222-222222222222");
                assert_eq!(newest_last_entry, "2026-09-02T02:13:26.742Z");
                assert_eq!(
                    pinned_last_entry.as_deref(),
                    Some("2026-09-02T00:57:40.565Z"),
                    "the pinned thread's own last entry is reported, so the gap is legible"
                );
            }
            other => panic!("expected stale, got {other:?}"),
        }
    }

    #[test]
    fn scan_limits_never_publish_partial_health() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/scout");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        let id = "11111111-1111-4111-8111-111111111111";
        transcript(&projects.join(&slug), id, "2026-09-02T09:00:00.000Z");
        let profile = worker_profile(&workspace, Some(id), true);
        for kind in ["entries", "bytes", "deadline"] {
            let mut budget = ConversationScanBudget::new();
            match kind {
                "entries" => budget.entries = 1,
                "bytes" => budget.bytes = 1,
                _ => budget.deadline = std::time::Instant::now(),
            }
            assert!(matches!(
                conversation_freshness(
                    &profile,
                    &projects,
                    home.path(),
                    &mut budget,
                    &HashMap::new(),
                    &own(&["11111111-1111-4111-8111-111111111111"])
                ),
                ConversationFreshness::Unknown { .. }
            ));
            assert!(
                budget.exhausted,
                "{kind} limit must be visible to the whole-scan owner"
            );
            assert!(!budget.reserve(0, 0));
        }
    }

    #[test]
    fn confirmed_current_selection_outweighs_newer_transcript_but_not_a_changed_binding() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/scout");
        let projects = home.path().join(".claude/projects");
        let directory = projects.join(workspace.to_string_lossy().replace(['/', '.'], "-"));
        let chosen = "11111111-1111-4111-8111-111111111111";
        transcript(&directory, chosen, "2026-09-02T00:00:00.000Z");
        transcript(
            &directory,
            "22222222-2222-4222-8222-222222222222",
            "2026-09-02T09:00:00.000Z",
        );
        let mut profile = worker_profile(&workspace, Some(chosen), true);
        let session = WorkerSessionId::new();
        profile.active_session_id = Some(session);
        let confirmed = HashMap::from([(
            session,
            swarm_domain::ProviderConversationSelection {
                revision: 2,
                conversation: profile.provider_conversation_id.unwrap(),
            },
        )]);
        let mut budget = ConversationScanBudget::new();
        budget.entries = 0;
        assert_eq!(
            conversation_freshness(
                &profile,
                &projects,
                home.path(),
                &mut budget,
                &confirmed,
                &own(&[
                    "11111111-1111-4111-8111-111111111111",
                    "22222222-2222-4222-8222-222222222222"
                ])
            ),
            ConversationFreshness::Current
        );
        assert!(
            !budget.exhausted,
            "confirmed selection does not scan transcript files"
        );

        profile.active_session_id = Some(WorkerSessionId::new());
        assert!(matches!(
            conversation_freshness(
                &profile,
                &projects,
                home.path(),
                &mut ConversationScanBudget::new(),
                &confirmed,
                &own(&[
                    "11111111-1111-4111-8111-111111111111",
                    "22222222-2222-4222-8222-222222222222"
                ])
            ),
            ConversationFreshness::Stale { .. }
        ));
        profile.active_session_id = Some(session);
        profile.provider_conversation_id = Some(swarm_domain::ProviderConversationId::new());
        assert!(matches!(
            conversation_freshness(
                &profile,
                &projects,
                home.path(),
                &mut ConversationScanBudget::new(),
                &confirmed,
                &own(&[
                    "11111111-1111-4111-8111-111111111111",
                    "22222222-2222-4222-8222-222222222222"
                ])
            ),
            ConversationFreshness::Stale { .. }
        ));
        profile.active_session_id = None;
        assert!(matches!(
            conversation_freshness(
                &profile,
                &projects,
                home.path(),
                &mut ConversationScanBudget::new(),
                &confirmed,
                &own(&[
                    "11111111-1111-4111-8111-111111111111",
                    "22222222-2222-4222-8222-222222222222"
                ])
            ),
            ConversationFreshness::Stale { .. }
        ));
    }

    #[test]
    fn a_tail_that_starts_inside_a_character_is_still_read() {
        const TAIL: usize = 256 * 1024;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("long.jsonl");
        let last = "\n{\"type\":\"assistant\",\"timestamp\":\"2026-09-02T09:00:00.000Z\"}\n";
        // The dash's last two bytes and everything after it are the tail.
        let filler = "x".repeat(TAIL - 2 - last.len());
        std::fs::write(&path, format!("before \u{2014}{filler}{last}")).unwrap();
        let written = std::fs::read(&path).unwrap();
        assert!(std::str::from_utf8(&written[written.len() - TAIL..]).is_err());

        let mut budget = ConversationScanBudget::new();
        let tail = read_transcript_tail(&path, &mut budget).expect("the tail is readable");
        assert_eq!(tail.last_entry, "2026-09-02T09:00:00.000Z");
    }

    #[test]
    fn transcript_reader_does_not_follow_symlinks_or_open_fifo_streams() {
        let directory = tempfile::tempdir().unwrap();
        transcript(directory.path(), "regular", "2026-09-02T09:00:00.000Z");
        let link = directory.path().join("link.jsonl");
        std::os::unix::fs::symlink(directory.path().join("regular.jsonl"), &link).unwrap();
        let fifo = directory.path().join("fifo.jsonl");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRUSR).unwrap();
        let mut budget = ConversationScanBudget::new();
        assert!(read_transcript_tail(&link, &mut budget).is_none());
        assert!(read_transcript_tail(&fifo, &mut budget).is_none());
        assert!(!budget.exhausted);
    }

    #[test]
    fn a_pinned_conversation_that_is_the_newest_is_current() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/scout");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        transcript(
            &projects.join(&slug),
            "11111111-1111-4111-8111-111111111111",
            "2026-09-02T09:00:00.000Z",
        );
        transcript(
            &projects.join(&slug),
            "22222222-2222-4222-8222-222222222222",
            "2026-09-02T02:13:26.742Z",
        );

        let profile = worker_profile(
            &workspace,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        assert_eq!(
            conversation_freshness(
                &profile,
                &projects,
                home.path(),
                &mut ConversationScanBudget::new(),
                &HashMap::new(),
                &own(&[
                    "11111111-1111-4111-8111-111111111111",
                    "22222222-2222-4222-8222-222222222222"
                ]),
            ),
            ConversationFreshness::Current
        );
    }

    /// NOT KNOWING MUST NOT READ AS FINE. The operator's own requirement: "We
    /// need a way to notify if we don't know." A worker whose transcripts are
    /// missing is exactly the case where Swarm would otherwise resume something
    /// and say nothing.
    #[test]
    fn a_workspace_with_no_transcripts_is_reported_unknown_rather_than_current() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/never-ran");
        let projects = home.path().join(".claude/projects");
        std::fs::create_dir_all(&projects).unwrap();

        let profile = worker_profile(
            &workspace,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[]),
        );

        assert!(
            matches!(freshness, ConversationFreshness::Unknown { .. }),
            "an unknown reported as Current is the failure this exists to prevent: {freshness:?}"
        );
    }

    /// ⚠️ THE TWO UNKNOWNS MUST NOT COLLAPSE BACK TOGETHER, and this test is
    /// the thing that fails if they do.
    ///
    /// A worker that has never run and a directory nobody can read both end at
    /// `Unknown`. One is ordinary — the operator, shown five such rows under
    /// "what needs you": "there is nothing I can do about it". The other is a
    /// permissions fault, and it is the ONE case in that bucket where something
    /// is wrong and someone can fix it.
    ///
    /// Asserted on `cause` and on `is_fault`, never on the sentence. Matching
    /// the reason string is the trap this whole change exists to avoid: it
    /// makes a display string load-bearing, and rewording the message would
    /// break detection with nothing failing.
    #[test]
    fn a_directory_nobody_can_read_is_a_fault_and_a_worker_that_never_ran_is_not() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude/projects");
        std::fs::create_dir_all(&projects).unwrap();

        let never_ran = home.path().join("projects/never-ran");
        let profile = worker_profile(
            &never_ran,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let benign = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&[]),
        );

        // A real directory, made unreadable for real rather than mocked — the
        // fault is a filesystem permission, so anything less proves nothing.
        let unreadable = home.path().join("projects/unreadable");
        let slug = unreadable.to_string_lossy().replace(['/', '.'], "-");
        let directory = projects.join(&slug);
        transcript(
            &directory,
            "22222222-2222-4222-8222-222222222222",
            "2026-09-02T02:13:26.742Z",
        );
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o000)).unwrap();
        }
        let profile = worker_profile(
            &unreadable,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let fault = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&["22222222-2222-4222-8222-222222222222"]),
        );
        {
            // Restored so the tempdir can be cleaned up.
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let ConversationFreshness::Unknown {
            cause: benign_cause,
            ..
        } = benign
        else {
            panic!("a worker that never ran is unknown: {benign:?}");
        };
        let ConversationFreshness::Unknown {
            cause: fault_cause, ..
        } = fault
        else {
            panic!("an unreadable directory is unknown: {fault:?}");
        };

        assert_ne!(
            benign_cause, fault_cause,
            "these are the two cases the operator needs told apart"
        );
        assert!(
            !benign_cause.is_fault(),
            "a worker that has never run has no second thread to choose between, \
             and filing that as the operator's is the noise they objected to"
        );
        assert!(
            fault_cause.is_fault(),
            "a directory that exists and cannot be read is somebody's to fix"
        );
    }

    /// Transcripts that exist and cannot be read are the SAME fault one level
    /// down, and must not hide behind the benign never-run case.
    #[test]
    fn transcripts_that_exist_and_cannot_be_read_are_a_fault_not_an_empty_workspace() {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("projects/unreadable-files");
        let projects = home.path().join(".claude/projects");
        let slug = workspace.to_string_lossy().replace(['/', '.'], "-");
        let directory = projects.join(&slug);
        // A .jsonl that is present and carries no readable entry.
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("33333333-3333-4333-8333-333333333333.jsonl"),
            "",
        )
        .unwrap();

        let profile = worker_profile(
            &workspace,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        );
        let freshness = conversation_freshness(
            &profile,
            &projects,
            home.path(),
            &mut ConversationScanBudget::new(),
            &HashMap::new(),
            &own(&["33333333-3333-4333-8333-333333333333"]),
        );

        let ConversationFreshness::Unknown { cause, .. } = freshness else {
            panic!("expected unknown, got {freshness:?}");
        };
        assert_eq!(cause, UnknownCause::TranscriptsUnreadable);
        assert!(
            cause.is_fault(),
            "a transcript that exists and cannot be read is not an empty workspace"
        );
    }

    /// THE WIRE IS PART OF THE CONTRACT. The card decides what to show from
    /// `fault`, so a cause that serialises without it, or with the wrong
    /// verdict, breaks the page while every Rust test above still passes.
    #[test]
    fn a_cause_travels_with_its_verdict_so_the_client_never_classifies() {
        let benign = serde_json::to_value(ConversationFreshness::Unknown {
            cause: UnknownCause::NeverRun,
            reason: "x".to_owned(),
        })
        .unwrap();
        assert_eq!(benign["cause"]["kind"], "never_run");
        assert_eq!(benign["cause"]["fault"], false);

        let fault = serde_json::to_value(ConversationFreshness::Unknown {
            cause: UnknownCause::DirectoryUnreadable,
            reason: "x".to_owned(),
        })
        .unwrap();
        assert_eq!(fault["cause"]["kind"], "directory_unreadable");
        assert_eq!(
            fault["cause"]["fault"], true,
            "the one case somebody can fix must reach the page as a fault"
        );
    }

    fn worker_profile(
        workspace: &Path,
        conversation: Option<&str>,
        has_session_history: bool,
    ) -> WorkerProfile {
        WorkerProfile {
            id: swarm_domain::WorkerId::new(),
            hive_id: swarm_domain::HiveId::new(),
            name: "Petal".into(),
            description: String::new(),
            role: swarm_domain::WorkerRole::Worker,
            provider: ProviderKind::ClaudeCode,
            workspace: workspace.to_string_lossy().into_owned(),
            autostart: false,
            position: 0,
            active_session_id: None,
            provider_conversation_id: conversation.map(|id| id.parse().unwrap()),
            has_session_history,
            engagement_expires_at: None,
            created_at: 1,
            updated_at: 1,
            ephemeral: false,
            mark: None,
            board_read: false,
            operator_word: false,
            no_shared_work: false,
            other_mcp: false,
            system_access: swarm_domain::SystemAccess::None,
        }
    }
}

/// THE CLASS IS GONE ONLY IF NOTHING HERE LOOKS FOR THE CONVERSATION AGAIN.
///
/// The defect was never the particular directory: it was swarm-api answering a
/// question about a tree the terminal host owns. Correcting which path it read
/// would have fixed the instance and left a check that can still disagree with
/// Claude for some other reason — a permissions case, a path difference, a
/// pruning race. The operator chose to remove the class, so this fails if
/// worker-start ever grows another local oracle for it.
///
/// Deliberately a source scan. A behavioural test would have to construct the
/// disagreement to catch a regression; this catches the reintroduction itself,
/// which is the thing that would be written by somebody who did not read the
/// history.
#[cfg(test)]
mod the_conversation_oracle_is_not_ours {
    const SOURCE: &str = include_str!("worker_runtime.rs");

    /// Split so the scanner does not match its own message, and matching the
    /// ENV READ rather than the name: this file explains in prose why it no
    /// longer reads that variable, and a guard that cannot tell an explanation
    /// from an instruction reports the comment describing the fix as the defect.
    /// It did exactly that on the first run.
    const READS_THE_VARIABLE: &str = concat!("var_os(\"CLAUDE", "_CONFIG_DIR\")");

    #[test]
    fn worker_start_never_decides_for_itself_whether_claude_holds_a_conversation() {
        assert!(
            !SOURCE.contains(READS_THE_VARIABLE),
            "worker start reads Claude's config directory again. Whether Claude \
             holds a conversation is Claude's to answer, in the host, where Claude \
             runs — see conversation_claude_can_open in swarm-terminal-host."
        );
        assert!(
            !SOURCE.contains(concat!("fn claude_resume", "_history_available")),
            "the inference-based availability check is back. It was deleted rather \
             than corrected, on an operator ruling, because a second oracle \
             reintroduces the disagreement being removed."
        );
    }
}
