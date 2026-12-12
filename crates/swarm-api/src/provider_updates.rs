//! Moving Claude workers onto a newly installed release in place (ADR 0122).
//!
//! Claude updates itself on disk, and a running worker keeps executing the
//! release it started with. Its `/restart` command re-executes the same process
//! onto the installed release and reopens the same conversation, so a worker can
//! be moved onto an update without being stopped. This pass types it into each
//! worker that is behind, one at a time as each one comes to rest, and tells a
//! worker that had work in hand to carry on once it is back.
//!
//! Measured 2026-10-23 against Claude 2.1.309 before any of this was written:
//! the process id stayed the same, the kernel's executable moved to 2.1.310,
//! and the process came back as `--resume` of the same conversation with the
//! same `--mcp-config`, `--strict-mcp-config` and `--settings`. Claude refuses
//! the command while background work is running, while Remote Control is
//! connected, and for a session it has not saved.
//!
//! Claude switches `/restart` on or off per account (ADR 0125). Where it is off,
//! for the release or for one session that answered Swarm's ask with "Unknown
//! command", the same pass stops the worker and starts it again instead
//! (ADR 0197). It does that only when the worker is at rest and the
//! engine update's stop rules hold, at most once per worker per release, and it
//! tells the worker what happened once it is back.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use swarm_domain::{ProviderKind, WorkerId, WorkerSessionId};
use swarm_persistence::{ActiveWorkerSession, TaskStore};
use swarm_terminal::{HostRequest, HostResponse, ProviderActivity, ProviderRelease};

use crate::{
    ApiError, AppState, HostClient, authorize,
    coordination_delivery::{
        BusyPolicy, Cadence, CoordinationMessage, TerminalSubmission, submit_coordination_message,
    },
    provider_activity::{self, ProviderSignals},
    task_store, task_store_error,
    terminal_host::request_host,
    unix_timestamp, worker_runtime,
};

/// How long Swarm waits for a worker's screen before a stop, the engine
/// update's bound. Unread in time is not resting.
const REREAD_TIMEOUT: Duration = Duration::from_secs(2);

/// A `/restart` Swarm has typed into one session, and what is still owed for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UpdateRequest {
    /// The release file the session was asked onto.
    target: String,
    /// The version that file names, for the message after it.
    version: Option<String>,
    /// Whether the worker held Active work when it was asked.
    carry_on: bool,
    /// Whether Claude's "Unknown command" line was already on the screen when
    /// Swarm asked. Then the screen cannot say how this ask was answered.
    unknown_before: bool,
    /// Whether this session answered the ask with "Unknown command": its
    /// Claude has no `/restart`, whatever the account's flag says (ADR 0197).
    answered_unknown: bool,
}

/// A worker Swarm stopped and started again onto a release because its Claude
/// has no `/restart` (ADR 0197). Keyed by worker, because the stop ends the
/// session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Stopped {
    /// The release file it was stopped for. Never stopped twice for one.
    target: String,
    /// The version that file names, for the message after it.
    version: Option<String>,
    /// Whether it still has to be told, once it is back and resting.
    notice_owed: bool,
}

/// At most one request per session, kept only while that session is live.
///
/// In memory on purpose. An API restart forgets them, which costs at most one
/// more `/restart` for a worker Claude refused, or a carry-on message never
/// sent to a worker that is resting anyway. Neither is worth a table. The same
/// holds for the stops: an API restart forgets them, which costs at most one
/// more stop for a worker that came back still behind, and one notice.
#[derive(Debug, Default)]
pub(super) struct ProviderUpdates {
    requests: Mutex<HashMap<WorkerSessionId, UpdateRequest>>,
    /// The workers stopped and started again for the installed release, at
    /// most one entry per worker. An entry for an older release is dropped
    /// when a newer one is installed, so this holds one release's roster.
    stopped: Mutex<HashMap<WorkerId, Stopped>>,
    /// One pass at a time. The supervisor and the Restart button both run it,
    /// and two passes together could type `/restart` twice into one worker.
    pass: tokio::sync::Mutex<()>,
    /// The release a worker answered "Unknown command" for (ADR 0125). Claude
    /// switches the command on or off for the account, so one answer stands
    /// for every worker behind that release. A newer release is a new question.
    unknown_on: Mutex<Option<String>>,
}

impl ProviderUpdates {
    fn requests(&self) -> std::sync::MutexGuard<'_, HashMap<WorkerSessionId, UpdateRequest>> {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn stopped(&self) -> std::sync::MutexGuard<'_, HashMap<WorkerId, Stopped>> {
        self.stopped
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The sessions already asked onto `release` that are not on it yet, and
    /// did not answer that they have no `/restart`. Those are stopped and
    /// started instead, so they are not waiting on anyone.
    pub(super) fn asked_onto(&self, release: &ProviderRelease) -> Vec<WorkerSessionId> {
        self.requests()
            .iter()
            .filter(|(_, request)| {
                request.target == release.resolved_path && !request.answered_unknown
            })
            .map(|(session, _)| *session)
            .collect()
    }

    /// Whether this session answered Swarm's ask onto `release` with "Unknown
    /// command" (ADR 0197).
    fn answered_unknown(&self, session: WorkerSessionId, release: &ProviderRelease) -> bool {
        self.requests().get(&session).is_some_and(|request| {
            request.target == release.resolved_path && request.answered_unknown
        })
    }

    /// Whether Swarm moves this worker onto `release` by itself, in place or by
    /// stopping and starting it when it rests (ADR 0122, 0197): a Claude worker
    /// whose running executable shows it is behind, and that has not already
    /// been stopped once for this release. Queen is never stopped, so she is
    /// Swarm's only where `/restart` reaches her in place. The Updates view
    /// asks this, so it asks the operator only about the workers Swarm leaves
    /// to them.
    pub(super) fn moves_itself(
        &self,
        session: &ActiveWorkerSession,
        release: Option<&ProviderRelease>,
        running: Option<&str>,
        restart: Option<bool>,
        queen: Option<WorkerId>,
    ) -> bool {
        if queen == Some(session.worker_id) {
            return self.restarts_in_place(
                session.provider,
                release,
                restart,
                session.session_id,
                running,
            );
        }
        session.provider == ProviderKind::ClaudeCode
            && release.is_some_and(|release| {
                running
                    .and_then(|running| swarm_terminal::running_release_current(release, running))
                    == Some(false)
                    && self
                        .stopped()
                        .get(&session.worker_id)
                        .is_none_or(|stopped| stopped.target != release.resolved_path)
            })
    }

    /// Whether workers behind `release` can be moved onto it with `/restart`
    /// (ADR 0125). Claude's cached flag decides when Swarm can read it. When it
    /// cannot, a worker's answer that Claude has no such command stands in for
    /// it. Otherwise they take the stop-and-start every other provider gets.
    pub(super) fn moves_in_place(&self, release: &ProviderRelease, restart: Option<bool>) -> bool {
        restart.unwrap_or_else(|| {
            self.unknown_on
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_deref()
                != Some(release.resolved_path.as_str())
        })
    }

    /// Whether this session moves onto `release` with `/restart` (ADR 0122,
    /// 0125, 0197): a Claude worker known to be running an older release, while
    /// Claude's `/restart` can run for the release and this session has not
    /// answered that it has none. The Restart button asks this: it asks these
    /// again in place, and stops and starts every other worker behind.
    pub(super) fn restarts_in_place(
        &self,
        provider: ProviderKind,
        release: Option<&ProviderRelease>,
        restart: Option<bool>,
        session: WorkerSessionId,
        running: Option<&str>,
    ) -> bool {
        provider == ProviderKind::ClaudeCode
            && release.is_some_and(|release| {
                self.moves_in_place(release, restart)
                    && !self.answered_unknown(session, release)
                    && running.and_then(|running| {
                        swarm_terminal::running_release_current(release, running)
                    }) == Some(false)
            })
    }

    /// Lets these sessions be asked again: the Restart button.
    pub(super) fn ask_again(&self, sessions: &[WorkerSessionId]) {
        let mut requests = self.requests();
        for session in sessions {
            requests.remove(session);
        }
    }
}

/// What one session needs from this pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum UpdateStep {
    /// Nothing now.
    Wait,
    /// Type `/restart`.
    Restart,
    /// Stop it and start it again: its Claude has no `/restart` (ADR 0197).
    StopAndStart,
    /// It is on the installed release and had work in hand: tell it to carry on.
    CarryOn,
    /// It is back on the installed release after a stop-and-start: tell it what
    /// happened.
    Returned,
    /// The request is finished with.
    Forget,
}

/// Decides one session's step from what is known about it now.
///
/// `in_place` says whether `/restart` can move this session: Claude's flag or
/// the release's mark (ADR 0125), and the session's own answer (ADR 0197).
/// `stopped` is its worker's stop record, which outlives the session.
///
/// Every input is an observation; nothing here waits for time to pass.
#[must_use]
pub(super) fn update_step(
    release: &ProviderRelease,
    executable: Option<&str>,
    signals: Option<&ProviderSignals>,
    request: Option<&UpdateRequest>,
    in_place: bool,
    stopped: Option<&Stopped>,
) -> UpdateStep {
    // No executable, or one that cannot be compared, is no evidence: such a
    // session is left to the operator's Restart, because a move that cannot be
    // confirmed would be tried again forever.
    let current =
        executable.and_then(|running| swarm_terminal::running_release_current(release, running));
    let at_rest = at_rest(signals);
    let stopped = stopped.filter(|stopped| stopped.target == release.resolved_path);
    match (request, current) {
        (Some(request), Some(true)) if request.carry_on => UpdateStep::CarryOn,
        (Some(_), Some(true)) => UpdateStep::Forget,
        (_, Some(true)) if at_rest && stopped.is_some_and(|stopped| stopped.notice_owed) => {
            UpdateStep::Returned
        }
        // ONE ASK PER RELEASE. Still behind after it means Claude refused, most
        // likely over Remote Control or background work. Typing it again every
        // time the worker rests would be a loop; the Restart button asks again.
        (Some(request), _) if request.target == release.resolved_path && in_place => {
            UpdateStep::Wait
        }
        (_, Some(false)) if at_rest && in_place => UpdateStep::Restart,
        // ONE STOP PER RELEASE, for the same reason. A worker that comes back
        // still behind is left to the operator.
        (_, Some(false)) if at_rest && stopped.is_none() => UpdateStep::StopAndStart,
        // Asked onto a release that has itself been replaced since.
        (Some(request), _) if request.target != release.resolved_path => UpdateStep::Forget,
        _ => UpdateStep::Wait,
    }
}

/// At rest with nothing running in the background: the only time `/restart` is
/// typed.
fn at_rest(signals: Option<&ProviderSignals>) -> bool {
    signals.is_some_and(|signals| {
        signals.activity == ProviderActivity::Resting && !signals.background_work.is_running()
    })
}

/// The release `claude` resolves to on the terminal host's `PATH` now, and
/// whether its `/restart` is switched on (ADR 0125).
pub(super) async fn installed_claude(state: &AppState) -> Option<(ProviderRelease, Option<bool>)> {
    match request_host(state, HostRequest::ProviderCapabilities).await {
        Ok(HostResponse::ProviderCapabilities {
            claude_release,
            claude_restart,
            ..
        }) => claude_release.map(|release| (release, claude_restart)),
        _ => None,
    }
}

/// Whether a worker behind `release` shows Claude's answer that it has no
/// `/restart` (ADR 0125).
///
/// The backstop for the cached flag, which can be missing or renamed. It reads
/// the workers already asked, and the ones at rest that this pass would ask:
/// an API restart forgets every ask, and a worker still showing the answer to
/// the last one must not be typed into again to learn it twice.
async fn claude_answered_unknown(
    state: &AppState,
    release: &ProviderRelease,
    executables: &HashMap<WorkerSessionId, Option<String>>,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
) -> bool {
    let asked = state.provider_updates.asked_onto(release);
    for (&session, running) in executables {
        let behind = running
            .as_deref()
            .and_then(|running| swarm_terminal::running_release_current(release, running))
            == Some(false);
        if !behind || !(asked.contains(&session) || at_rest(observed.get(&session))) {
            continue;
        }
        if shows_unknown(state, session).await == Some(true) {
            return true;
        }
    }
    false
}

/// Whether this session's screen shows Claude's line saying it has no
/// `/restart`. `None` when the screen could not be read.
async fn shows_unknown(state: &AppState, session: WorkerSessionId) -> Option<bool> {
    match request_host(
        state,
        HostRequest::Read {
            session_id: session,
            after_sequence: None,
        },
    )
    .await
    {
        Ok(HostResponse::Output {
            session_id,
            resume: swarm_terminal::Resume::Snapshot { snapshot },
            ..
        }) if session_id == session => Some(swarm_terminal::claude_restart_unknown(&snapshot)),
        _ => None,
    }
}

/// Learns which sessions answered Swarm's ask onto `release` with "Unknown
/// command" (ADR 0197): asked, still behind, at rest, and showing the line now
/// when it was not there at the ask. A line already there says nothing about
/// this ask, which is how 2.1.312 was marked from an old answer on 2026-10-27.
async fn learn_answers(
    state: &AppState,
    release: &ProviderRelease,
    executables: &HashMap<WorkerSessionId, Option<String>>,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
) {
    let unanswered = state
        .provider_updates
        .requests()
        .iter()
        .filter(|(session, request)| {
            request.target == release.resolved_path
                && !request.unknown_before
                && !request.answered_unknown
                && at_rest(observed.get(session))
                && executables
                    .get(session)
                    .and_then(Option::as_deref)
                    .and_then(|running| swarm_terminal::running_release_current(release, running))
                    == Some(false)
        })
        .map(|(session, _)| *session)
        .collect::<Vec<_>>();
    for session in unanswered {
        if shows_unknown(state, session).await == Some(true) {
            tracing::warn!(
                %session,
                version = release.version.as_deref().unwrap_or("unknown"),
                "a Claude worker answered /restart as an unknown command; Swarm stops and starts it when it rests"
            );
            if let Some(request) = state.provider_updates.requests().get_mut(&session) {
                request.answered_unknown = true;
            }
        }
    }
}

/// The executable each live terminal is running, as the host reports it.
///
/// `None` when the host could not be asked. A host older than the field
/// reports every session without one, which leaves every worker on the
/// stop-and-start path.
pub(super) async fn running_executables(
    state: &AppState,
) -> Option<HashMap<WorkerSessionId, Option<String>>> {
    match request_host(state, HostRequest::ListSessions).await {
        Ok(HostResponse::Sessions { sessions }) => Some(
            sessions
                .into_iter()
                .map(|session| (session.session_id, session.provider_executable))
                .collect(),
        ),
        _ => None,
    }
}

/// Typed exactly as the operator would. Claude runs a command only when the
/// message begins with it, which is why an operator broadcast of `/restart`
/// arrived everywhere as plain text: it begins with the broadcast header.
fn restart_message() -> CoordinationMessage {
    CoordinationMessage {
        cadence: Cadence::Immediate,
        busy: BusyPolicy::Wait,
        bytes: b"/restart\r".to_vec(),
        marker: b"/restart".to_vec(),
    }
}

/// "Claude Code 2.1.310", or a plain name when the release has no version.
fn release_name(version: Option<&str>) -> String {
    version.map_or_else(
        || "the installed Claude Code".to_owned(),
        |version| format!("Claude Code {version}"),
    )
}

/// Sent once the worker is on the installed release, and only to one that had
/// Active work. It says what happened and asks for nothing new, so a worker
/// that was waiting on someone keeps waiting.
fn carry_on_message(version: Option<&str>) -> CoordinationMessage {
    let onto = release_name(version);
    CoordinationMessage {
        cadence: Cadence::Immediate,
        busy: BusyPolicy::Wait,
        bytes: format!(
            "[Swarm] This session was restarted onto {onto} to pick up an update. Your \
             conversation and your work are as you left them: carry on where you left off, and \
             if you were waiting on someone, keep waiting.\r"
        )
        .into_bytes(),
        marker: format!("restarted onto {onto}").into_bytes(),
    }
}

/// Sent once a worker Swarm stopped and started again is back on the installed
/// release and resting, whether or not it had Active work: its process ended,
/// so its scheduled jobs ended with it, and Swarm cannot list them. Like the
/// carry-on, it asks for nothing new.
fn returned_message(version: Option<&str>) -> CoordinationMessage {
    let onto = release_name(version);
    CoordinationMessage {
        cadence: Cadence::Immediate,
        busy: BusyPolicy::Wait,
        bytes: format!(
            "[Swarm] This session was stopped and started again onto {onto} to pick up an \
             update, because Claude here has no /restart. Your conversation and your work are as \
             you left them. Scheduled jobs (CronCreate, /loop) end with a session, so any you had \
             set are gone: set again the ones you still need. If you were waiting on someone, \
             keep waiting.\r"
        )
        .into_bytes(),
        marker: format!("started again onto {onto}").into_bytes(),
    }
}

/// The installed Claude release, and whether this pass may type `/restart`
/// onto it (ADR 0125). While Claude's flag cannot be read, a worker's answer
/// that Claude has no such command is recorded for the release here, so the
/// Restart button reads it too.
///
/// A flag that can be read is never overruled by the screen. Measured
/// 2026-10-27: a second after each API start Swarm marked 2.1.312 from an
/// answer already on a worker's screen, and the mark held after the flag
/// switched on.
async fn restart_target(
    state: &AppState,
    executables: &HashMap<WorkerSessionId, Option<String>>,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
) -> Option<(ProviderRelease, bool)> {
    let (release, restart) = installed_claude(state).await?;
    if let Some(on) = restart {
        return Some((release, on));
    }
    if !state.provider_updates.moves_in_place(&release, None) {
        return Some((release, false));
    }
    if !claude_answered_unknown(state, &release, executables, observed).await {
        return Some((release, true));
    }
    tracing::warn!(
        version = release.version.as_deref().unwrap_or("unknown"),
        "Claude answered /restart as an unknown command; Swarm stops and starts the workers behind this release as each rests"
    );
    *state
        .provider_updates
        .unknown_on
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(release.resolved_path.clone());
    Some((release, false))
}

/// One pass over every live Claude worker. Returns how many it moved: asked to
/// `/restart`, or stopped to be started again (ADR 0197). A caller that sees
/// any revives the workers owed a return, which brings the stopped one back.
pub(super) async fn advance(
    state: &AppState,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
) -> usize {
    let _pass = state.provider_updates.pass.lock().await;
    let (Some(client), Ok(store)) = (state.terminal_host.as_ref(), task_store(state)) else {
        return 0;
    };
    let Some(executables) = running_executables(state).await else {
        return 0;
    };
    let Some((release, in_place)) = restart_target(state, &executables, observed).await else {
        return 0;
    };
    let Ok(sessions) = store.active_worker_sessions() else {
        return 0;
    };
    // Queen is asked in place like any session, but never stopped (ADR 0197).
    // Unread, nobody is: a pass that cannot tell her apart stops nothing.
    let Ok(queen) = store.queen_worker_id() else {
        return 0;
    };
    let claude = sessions
        .into_iter()
        .filter(|session| session.provider == ProviderKind::ClaudeCode)
        .collect::<Vec<_>>();
    state
        .provider_updates
        .requests()
        .retain(|session, _| claude.iter().any(|live| live.session_id == *session));
    // A newer release is a new question, for the stops as for the asks.
    state
        .provider_updates
        .stopped()
        .retain(|_, stopped| stopped.target == release.resolved_path);
    learn_answers(state, &release, &executables, observed).await;
    let steps = plan(
        state,
        &release,
        in_place,
        &claude,
        &executables,
        observed,
        queen,
    );
    let mut moved = 0;
    let mut to_stop = Vec::new();
    for (session, step, request) in steps {
        match step {
            UpdateStep::Restart => {
                moved += ask_in_place(state, store, client, session, &release).await;
            }
            UpdateStep::CarryOn => carry_on(state, store, client, session, request).await,
            UpdateStep::Returned => tell_returned(state, store, client, session).await,
            UpdateStep::StopAndStart => to_stop.push(session),
            UpdateStep::Wait | UpdateStep::Forget => {}
        }
    }
    moved += stop_one(state, store, &to_stop, &release).await;
    if moved > 0 {
        state.control_room_notify.notify_waiters();
    }
    moved
}

/// Each live Claude session's step for this pass. A finished request is
/// dropped here.
fn plan(
    state: &AppState,
    release: &ProviderRelease,
    in_place: bool,
    claude: &[ActiveWorkerSession],
    executables: &HashMap<WorkerSessionId, Option<String>>,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
    queen: Option<WorkerId>,
) -> Vec<(ActiveWorkerSession, UpdateStep, Option<UpdateRequest>)> {
    let mut requests = state.provider_updates.requests();
    let stopped = state.provider_updates.stopped();
    let mut steps = Vec::new();
    for session in claude {
        let request = requests.get(&session.session_id).cloned();
        // The session's own answer outranks the account's flag (ADR 0197).
        let answered_unknown = request.as_ref().is_some_and(|request| {
            request.target == release.resolved_path && request.answered_unknown
        });
        match update_step(
            release,
            executables
                .get(&session.session_id)
                .and_then(Option::as_deref),
            observed.get(&session.session_id),
            request.as_ref(),
            in_place && !answered_unknown,
            stopped.get(&session.worker_id),
        ) {
            UpdateStep::Wait => {}
            // Queen stays on the operator's Restart where she has no
            // `/restart`, as before ADR 0197.
            UpdateStep::StopAndStart if queen == Some(session.worker_id) => {}
            UpdateStep::Forget => {
                requests.remove(&session.session_id);
            }
            step => steps.push((*session, step, request)),
        }
    }
    steps
}

/// Types `/restart` into one resting worker. Returns 1 when it was written.
async fn ask_in_place(
    state: &AppState,
    store: &TaskStore,
    client: &HostClient,
    session: ActiveWorkerSession,
    release: &ProviderRelease,
) -> usize {
    let carry_on = store
        .worker_has_active_task(session.worker_id)
        .unwrap_or(false);
    // Unreadable reads as already showing the line: the screen then cannot
    // say how this ask was answered, and the session keeps the one-ask rule.
    let unknown_before = shows_unknown(state, session.session_id)
        .await
        .unwrap_or(true);
    let outcome =
        submit_coordination_message(store, client, session.session_id, restart_message()).await;
    match outcome {
        // Not written. Asked again when the worker next rests.
        Ok(TerminalSubmission::Deferred(_)) => 0,
        outcome => {
            // Written, or possibly written: either way this release has had
            // its one ask. A refusal or an unreadable outcome is reported
            // rather than retried into a loop.
            let asked = matches!(outcome, Ok(TerminalSubmission::Acknowledged));
            if asked {
                tracing::info!(
                    worker_id = %session.worker_id,
                    version = release.version.as_deref().unwrap_or("unknown"),
                    "asked a Claude worker to restart onto the installed release"
                );
            } else {
                tracing::warn!(
                    worker_id = %session.worker_id,
                    outcome = ?outcome,
                    "a Claude worker's restart could not be confirmed as sent"
                );
            }
            state.provider_updates.requests().insert(
                session.session_id,
                UpdateRequest {
                    target: release.resolved_path.clone(),
                    version: release.version.clone(),
                    carry_on,
                    unknown_before,
                    answered_unknown: false,
                },
            );
            usize::from(asked)
        }
    }
}

/// Tells a worker that arrived in place with work in hand to carry on.
async fn carry_on(
    state: &AppState,
    store: &TaskStore,
    client: &HostClient,
    session: ActiveWorkerSession,
    request: Option<UpdateRequest>,
) {
    let version = request.and_then(|request| request.version);
    let outcome = submit_coordination_message(
        store,
        client,
        session.session_id,
        carry_on_message(version.as_deref()),
    )
    .await;
    // A deferral keeps the request, so the message goes when the worker can
    // take it. Anything else is final: an uncertain write may have landed, and
    // sending it twice is worse than once.
    if !matches!(outcome, Ok(TerminalSubmission::Deferred(_))) {
        state
            .provider_updates
            .requests()
            .remove(&session.session_id);
    }
}

/// Tells a worker Swarm stopped and started again what happened, once.
async fn tell_returned(
    state: &AppState,
    store: &TaskStore,
    client: &HostClient,
    session: ActiveWorkerSession,
) {
    let version = state
        .provider_updates
        .stopped()
        .get(&session.worker_id)
        .and_then(|stopped| stopped.version.clone());
    let outcome = submit_coordination_message(
        store,
        client,
        session.session_id,
        returned_message(version.as_deref()),
    )
    .await;
    // As with the carry-on: a deferral waits for the next rest, and anything
    // else is final.
    if matches!(outcome, Ok(TerminalSubmission::Deferred(_))) {
        return;
    }
    if let Some(stopped) = state.provider_updates.stopped().get_mut(&session.worker_id) {
        stopped.notice_owed = false;
    }
    if !matches!(outcome, Ok(TerminalSubmission::Acknowledged)) {
        tracing::warn!(
            worker_id = %session.worker_id,
            outcome = ?outcome,
            "a Claude worker Swarm stopped and started again could not be told so"
        );
    }
}

/// Stops the first of `candidates` that every stop rule clears, after
/// recording that it is owed a return (ADR 0197). Returns 1 when a stop was
/// tried, since a stop that failed partway may still have landed.
///
/// One a pass. The supervisor starts it again before it delivers anything,
/// and the next worker waits for the next pass, so several are never down at
/// once.
///
/// The rules are the worker engine update's (ADR 0156, 0163), on top of the
/// at-rest test `/restart` uses: nobody at the worker's terminal, a start
/// admitted now so the worker can come back, an engine neither draining nor
/// waiting to be replaced, nothing Swarm sends landing between the look and
/// the stop, and a second look at the screen showing it resting with nothing
/// typed.
///
/// It never waits for the worker lifecycle. The Restart button holds that
/// lock while it runs this pass, and it stops its own workers itself.
async fn stop_one(
    state: &AppState,
    store: &TaskStore,
    candidates: &[ActiveWorkerSession],
    release: &ProviderRelease,
) -> usize {
    if candidates.is_empty() {
        return 0;
    }
    // Unreadable counts as engaged: a stop while the operator types loses
    // what they typed.
    let Ok(engaged) = store.engaged_devices_by_worker(unix_timestamp()) else {
        return 0;
    };
    let (Ok(_lifecycle), Ok(_deliveries)) = (
        state.worker_lifecycle.try_lock(),
        state.coordination_delivery.try_lock(),
    ) else {
        return 0;
    };
    if !worker_runtime::automation_admitted(state, ProviderKind::ClaudeCode)
        || !crate::runtime::coordinator_start_admission(state)
            .await
            .permits_start()
    {
        return 0;
    }
    match crate::maintenance::host_status_snapshot(state).await {
        Ok(status)
            if !status.draining && !crate::maintenance::worker_engine_update_required(&status) => {}
        // The engine update starts every worker again anyway, onto whatever
        // Claude is installed then.
        _ => return 0,
    }
    for session in candidates {
        if engaged.contains_key(&session.worker_id)
            || !rests_untyped(state, session.session_id).await
        {
            continue;
        }
        // Recorded before the stop: one that fails partway may have landed,
        // and stopping a worker twice for one release is worse than once.
        state.provider_updates.stopped().insert(
            session.worker_id,
            Stopped {
                target: release.resolved_path.clone(),
                version: release.version.clone(),
                notice_owed: true,
            },
        );
        match stop_to_start_again(state, store, *session).await {
            Ok(()) => tracing::info!(
                worker_id = %session.worker_id,
                version = release.version.as_deref().unwrap_or("unknown"),
                "stopped a resting Claude worker to start it again onto the installed release, since its Claude has no /restart"
            ),
            Err(error) => tracing::warn!(
                worker_id = %session.worker_id,
                message = %error.message,
                "a resting Claude worker could not be stopped to start it again onto the installed release"
            ),
        }
        return 1;
    }
    0
}

/// The second look, just before a stop: resting, with nothing typed in the
/// prompt. Unread in time is not resting.
async fn rests_untyped(state: &AppState, session: WorkerSessionId) -> bool {
    match tokio::time::timeout(
        REREAD_TIMEOUT,
        provider_activity::observe_session_snapshot(state, session, ProviderKind::ClaudeCode),
    )
    .await
    {
        Ok(Some((signals, snapshot))) => {
            at_rest(Some(&signals))
                && !provider_activity::has_open_provider_input(ProviderKind::ClaudeCode, &snapshot)
        }
        _ => false,
    }
}

/// The Restart button's stop, for one worker: its return is recorded before
/// it is stopped, so an interruption still brings it back, and the stop keeps
/// its conversation for the start.
async fn stop_to_start_again(
    state: &AppState,
    store: &TaskStore,
    session: ActiveWorkerSession,
) -> Result<(), ApiError> {
    store
        .record_worker_revival_intents(&[session.worker_id], unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    worker_runtime::stop_worker_session_preserving_context(state, session.session_id).await?;
    store
        .release_worker_session_because(
            session.session_id,
            Some(("provider_update_restart", "swarm")),
        )
        .map_err(|error| task_store_error(&error))?;
    store
        .release_session_assignments(session.session_id)
        .map(|_| ())
        .map_err(|error| task_store_error(&error))
}

/// An on-or-off operator choice for this Hive's sessions: whether Claude
/// workers connect to Remote Control, or whether Queen's review is enough to
/// release code.
#[derive(Serialize)]
struct SessionChoiceView {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetSessionChoiceRequest {
    enabled: bool,
}

fn session_choice(enabled: bool) -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(SessionChoiceView { enabled }),
    )
        .into_response()
}

pub(super) async fn worker_remote_control(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let enabled = task_store(&state)?
        .worker_remote_control()
        .map_err(|error| task_store_error(&error))?;
    Ok(session_choice(enabled))
}

pub(super) async fn set_worker_remote_control(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetSessionChoiceRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let enabled = task_store(&state)?
        .set_worker_remote_control(request.enabled, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(session_choice(enabled))
}

/// Whether Queen's review is enough to release code on this Hive (ADR 0131).
pub(super) async fn queen_releases(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let enabled = task_store(&state)?
        .queen_releases()
        .map_err(|error| task_store_error(&error))?;
    Ok(session_choice(enabled))
}

/// The operator turning Queen's release authority on or off. It needs the
/// operator's own credential: a loopback request is not enough, because a
/// worker on this machine could otherwise widen its own authority.
pub(super) async fn set_queen_releases(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetSessionChoiceRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let enabled = task_store(&state)?
        .set_queen_releases(request.enabled, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(session_choice(enabled))
}

/// Whether a waiting worker engine update applies by itself (ADR 0156).
pub(super) async fn worker_engine_auto_update(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let enabled = task_store(&state)?
        .worker_engine_auto_update()
        .map_err(|error| task_store_error(&error))?
        .enabled;
    Ok(session_choice(enabled))
}

/// The operator turning automatic engine updates on or off. Turning it on lets
/// Swarm stop resting workers, so it needs the operator's own credential: a
/// worker on this machine must not be able to switch it.
pub(super) async fn set_worker_engine_auto_update(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetSessionChoiceRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let enabled = task_store(&state)?
        .set_worker_engine_auto_update(request.enabled, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(session_choice(enabled))
}

/// Whether a worker may read production for its own task unasked (ADR 0146).
pub(super) async fn task_reads(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let enabled = task_store(&state)?
        .task_reads()
        .map_err(|error| task_store_error(&error))?;
    Ok(session_choice(enabled))
}

/// The operator turning task reads on or off. Like Queen releases, it needs
/// the operator's own credential: a worker on this machine must not be able to
/// widen its own authority with a loopback request.
pub(super) async fn set_task_reads(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetSessionChoiceRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let enabled = task_store(&state)?
        .set_task_reads(request.enabled, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(session_choice(enabled))
}

/// Whether Queen may grant a worker's command card (ADR 0158).
pub(super) async fn queen_grants(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let enabled = task_store(&state)?
        .queen_grants()
        .map_err(|error| task_store_error(&error))?;
    Ok(session_choice(enabled))
}

/// The operator letting Queen grant command cards, or taking it back. It
/// needs the operator's own credential: a worker on this machine must not be
/// able to send its own cards to Queen with a loopback request.
pub(super) async fn set_queen_grants(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetSessionChoiceRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let enabled = task_store(&state)?
        .set_queen_grants(request.enabled, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(session_choice(enabled))
}

/// Whether Queen may post a drafted ticket reply that only states a fact (ADR
/// 0258).
pub(super) async fn queen_ticket_updates(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let enabled = task_store(&state)?
        .queen_ticket_updates()
        .map_err(|error| task_store_error(&error))?;
    Ok(session_choice(enabled))
}

/// The operator letting Queen post those, or taking it back. It needs the
/// operator's own credential, because what it permits reaches other people.
pub(super) async fn set_queen_ticket_updates(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetSessionChoiceRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let enabled = task_store(&state)?
        .set_queen_ticket_updates(request.enabled, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(session_choice(enabled))
}

#[cfg(test)]
mod tests {
    use swarm_terminal::BackgroundWork;

    use super::*;

    fn release() -> ProviderRelease {
        ProviderRelease {
            resolved_path: "/home/op/.local/share/claude/versions/2.1.310".into(),
            version: Some("2.1.310".into()),
            installed_at: Some(1_000),
        }
    }

    const OLDER: &str = "/home/op/.local/share/claude/versions/2.1.309";
    const INSTALLED: &str = "/home/op/.local/share/claude/versions/2.1.310";

    fn signals(activity: ProviderActivity, shells: u16) -> ProviderSignals {
        ProviderSignals {
            activity,
            background_work: BackgroundWork {
                shells,
                monitors: 0,
                workflow: false,
                others: 0,
            },
            turn_failure: None,
            denial: None,
            permission_prompt: None,
        }
    }

    fn asked(target: &str, carry_on: bool) -> UpdateRequest {
        UpdateRequest {
            target: target.into(),
            version: Some("2.1.310".into()),
            carry_on,
            unknown_before: false,
            answered_unknown: false,
        }
    }

    /// A session `/restart` can move, with no stop on record.
    fn in_place_step(
        release: &ProviderRelease,
        executable: Option<&str>,
        signals: Option<&ProviderSignals>,
        request: Option<&UpdateRequest>,
    ) -> UpdateStep {
        update_step(release, executable, signals, request, true, None)
    }

    fn stopped_for(target: &str, notice_owed: bool) -> Stopped {
        Stopped {
            target: target.into(),
            version: Some("2.1.310".into()),
            notice_owed,
        }
    }

    /// The operator, 2026-12-04: "stop and restart a worker if /restart
    /// doesn't exist. same logic, idle worker". The stop waits for exactly the
    /// rest a `/restart` waits for.
    #[test]
    fn a_worker_without_restart_is_stopped_and_started_only_at_rest() {
        let release = release();
        let step = |executable, signals: Option<&ProviderSignals>| {
            update_step(&release, executable, signals, None, false, None)
        };

        assert_eq!(
            step(Some(OLDER), Some(&signals(ProviderActivity::Resting, 0))),
            UpdateStep::StopAndStart
        );
        assert_eq!(
            step(Some(OLDER), Some(&signals(ProviderActivity::Active, 0))),
            UpdateStep::Wait
        );
        assert_eq!(
            step(Some(OLDER), Some(&signals(ProviderActivity::Resting, 2))),
            UpdateStep::Wait
        );
        assert_eq!(
            step(
                Some(OLDER),
                Some(&signals(ProviderActivity::AwaitingOperator, 0))
            ),
            UpdateStep::Wait
        );
        assert_eq!(step(Some(OLDER), None), UpdateStep::Wait);
        assert_eq!(
            step(
                Some(INSTALLED),
                Some(&signals(ProviderActivity::Resting, 0))
            ),
            UpdateStep::Wait
        );
        assert_eq!(
            step(
                Some("/usr/bin/bash"),
                Some(&signals(ProviderActivity::Resting, 0))
            ),
            UpdateStep::Wait,
            "a release that cannot be compared is left to the operator"
        );
    }

    /// One stop per worker per release: a worker that came back still behind
    /// is not stopped again, and a newer release is a new question.
    #[test]
    fn a_worker_is_stopped_once_per_release() {
        let release = release();
        let resting = Some(&signals(ProviderActivity::Resting, 0));

        assert_eq!(
            update_step(
                &release,
                Some(OLDER),
                resting,
                None,
                false,
                Some(&stopped_for(INSTALLED, false))
            ),
            UpdateStep::Wait
        );
        assert_eq!(
            update_step(
                &release,
                Some(OLDER),
                resting,
                None,
                false,
                Some(&stopped_for(OLDER, false))
            ),
            UpdateStep::StopAndStart
        );
    }

    /// A session asked in place that answered it has no `/restart` falls back
    /// to a stop, once, while the ask still stands.
    #[test]
    fn a_session_that_answered_unknown_is_stopped_instead_of_waiting() {
        let release = release();
        let resting = Some(&signals(ProviderActivity::Resting, 0));
        let request = UpdateRequest {
            answered_unknown: true,
            ..asked(INSTALLED, false)
        };

        assert_eq!(
            update_step(&release, Some(OLDER), resting, Some(&request), false, None),
            UpdateStep::StopAndStart
        );
        assert_eq!(
            update_step(
                &release,
                Some(OLDER),
                Some(&signals(ProviderActivity::Active, 0)),
                Some(&request),
                false,
                None
            ),
            UpdateStep::Wait
        );
        assert_eq!(
            update_step(
                &release,
                Some(OLDER),
                resting,
                Some(&request),
                false,
                Some(&stopped_for(INSTALLED, true))
            ),
            UpdateStep::Wait
        );
    }

    /// Back on the release, a stopped worker is told once, when it rests.
    #[test]
    fn a_worker_back_from_a_stop_is_told_once_at_rest() {
        let release = release();
        let resting = Some(&signals(ProviderActivity::Resting, 0));
        let owed = stopped_for(INSTALLED, true);

        assert_eq!(
            update_step(&release, Some(INSTALLED), resting, None, true, Some(&owed)),
            UpdateStep::Returned
        );
        assert_eq!(
            update_step(
                &release,
                Some(INSTALLED),
                Some(&signals(ProviderActivity::Active, 0)),
                None,
                true,
                Some(&owed)
            ),
            UpdateStep::Wait
        );
        assert_eq!(
            update_step(
                &release,
                Some(INSTALLED),
                resting,
                None,
                true,
                Some(&stopped_for(INSTALLED, false))
            ),
            UpdateStep::Wait
        );
    }

    /// The operator's rule: only a worker with an update, only when it is at
    /// rest with no shells running.
    #[test]
    fn a_worker_behind_the_installed_release_is_restarted_only_at_rest() {
        let release = release();
        let step = |executable, signals: Option<&ProviderSignals>| {
            in_place_step(&release, executable, signals, None)
        };

        assert_eq!(
            step(Some(OLDER), Some(&signals(ProviderActivity::Resting, 0))),
            UpdateStep::Restart
        );
        assert_eq!(
            step(Some(OLDER), Some(&signals(ProviderActivity::Active, 0))),
            UpdateStep::Wait
        );
        assert_eq!(
            step(Some(OLDER), Some(&signals(ProviderActivity::Resting, 2))),
            UpdateStep::Wait
        );
        assert_eq!(
            step(
                Some(OLDER),
                Some(&signals(ProviderActivity::AwaitingOperator, 0))
            ),
            UpdateStep::Wait
        );
        assert_eq!(step(Some(OLDER), None), UpdateStep::Wait);
        assert_eq!(
            step(
                Some(INSTALLED),
                Some(&signals(ProviderActivity::Resting, 0))
            ),
            UpdateStep::Wait
        );
    }

    /// With no comparable executable a restart could never be confirmed, so it
    /// would be asked for again on every rest.
    #[test]
    fn a_session_whose_release_cannot_be_read_is_never_restarted_in_place() {
        let release = release();
        let resting = Some(&signals(ProviderActivity::Resting, 0));

        assert_eq!(
            in_place_step(&release, None, resting, None),
            UpdateStep::Wait
        );
        assert_eq!(
            in_place_step(&release, Some("/usr/bin/bash"), resting, None),
            UpdateStep::Wait
        );
    }

    #[test]
    fn a_release_is_asked_for_once_and_then_left_to_the_operator() {
        let release = release();
        let request = asked(INSTALLED, true);

        assert_eq!(
            in_place_step(
                &release,
                Some(OLDER),
                Some(&signals(ProviderActivity::Resting, 0)),
                Some(&request)
            ),
            UpdateStep::Wait
        );
    }

    #[test]
    fn an_arrival_tells_a_worker_with_work_in_hand_to_carry_on() {
        let release = release();
        let resting = Some(&signals(ProviderActivity::Resting, 0));

        assert_eq!(
            in_place_step(
                &release,
                Some(INSTALLED),
                resting,
                Some(&asked(INSTALLED, true))
            ),
            UpdateStep::CarryOn
        );
        assert_eq!(
            in_place_step(
                &release,
                Some(INSTALLED),
                resting,
                Some(&asked(INSTALLED, false))
            ),
            UpdateStep::Forget
        );
    }

    /// A newer Claude landing while a worker still holds an ask for the last
    /// one is a new release, and gets its own ask.
    #[test]
    fn an_ask_for_a_replaced_release_gives_way_to_the_new_one() {
        let release = release();
        let stale = asked(OLDER, false);

        assert_eq!(
            in_place_step(
                &release,
                Some(OLDER),
                Some(&signals(ProviderActivity::Resting, 0)),
                Some(&stale)
            ),
            UpdateStep::Restart
        );
        assert_eq!(
            in_place_step(
                &release,
                Some(OLDER),
                Some(&signals(ProviderActivity::Active, 0)),
                Some(&stale)
            ),
            UpdateStep::Forget
        );
    }

    #[test]
    fn the_restart_is_typed_as_a_command_and_the_carry_on_names_the_release() {
        let restart = restart_message();
        assert_eq!(restart.bytes, b"/restart\r");
        assert_eq!(restart.busy, BusyPolicy::Wait);

        let carry_on = carry_on_message(Some("2.1.310"));
        let text = String::from_utf8(carry_on.bytes).unwrap();
        assert!(text.starts_with("[Swarm] This session was restarted onto Claude Code 2.1.310"));
        assert!(text.ends_with("keep waiting.\r"));
        assert!(text.contains(std::str::from_utf8(&carry_on.marker).unwrap()));
    }

    /// How the fake Claude answers `/restart`.
    #[cfg(unix)]
    #[derive(Clone, Copy)]
    enum Reply {
        /// Moves onto the installed release.
        Moves,
        /// Refuses, as it does with Remote Control connected.
        Refuses,
        /// Has no such command, as while its flag is off (ADR 0125).
        Unknown,
        /// Moves, though the screen still shows the answer Claude gave while
        /// its flag was off.
        MovesPastAnOldAnswer,
    }

    #[cfg(unix)]
    impl Reply {
        /// What the worker's screen shows before Swarm asks it anything.
        fn screen_before(self) -> &'static str {
            match self {
                Self::MovesPastAnOldAnswer => "● Unknown command: /restart\r\n● Done.\r\n",
                Self::Moves | Self::Refuses | Self::Unknown => "● Done.\r\n",
            }
        }
    }

    /// Wide enough that nothing typed into the fake prompt wraps.
    #[cfg(unix)]
    const WIDE: u16 = 240;

    /// The prompt as Claude draws it, measured 2026-10-31 on a 48-column
    /// worker: `❯ ` and the text, word-wrapped four columns short of the edge,
    /// each later row indented two columns, and the gap between words drawn as
    /// a cursor move rather than a space.
    #[cfg(unix)]
    fn claude_prompt(typed: &str, columns: u16) -> String {
        use std::fmt::Write as _;

        let width = usize::from(columns).saturating_sub(4);
        let mut rows: Vec<Vec<&str>> = vec![Vec::new()];
        let mut used = 0;
        for word in typed.split(' ') {
            if used > 0 && used + 1 + word.len() > width {
                rows.push(Vec::new());
                used = 0;
            }
            used += usize::from(used > 0) + word.len();
            rows.last_mut().expect("there is always a row").push(word);
        }
        let mut drawn = String::from("❯ ");
        for (index, row) in rows.iter().enumerate() {
            if index > 0 {
                drawn.push_str("\r\n  ");
            }
            let mut column = 3;
            for (position, word) in row.iter().enumerate() {
                if position > 0 {
                    let _ = write!(drawn, "\u{1b}[{column}G");
                }
                drawn.push_str(word);
                column += word.len() + 1;
            }
        }
        drawn
    }

    /// The whole fake screen: the transcript, then the prompt holding `typed`.
    #[cfg(unix)]
    fn claude_screen(transcript: &str, typed: &str, columns: u16) -> Vec<u8> {
        let prompt = claude_prompt(typed, columns);
        format!("\u{1b}[2J\u{1b}[H{transcript}\r\n{prompt}\r\n  ? for shortcuts").into_bytes()
    }

    /// What the fake engine holds and what it has been asked, shared with the
    /// test that drives it.
    #[cfg(unix)]
    #[derive(Debug)]
    struct FakeEngine {
        /// The one session it runs, and the release that session executes.
        session: WorkerSessionId,
        running: String,
        /// Stopped by a retained stop, and then released.
        stopped: bool,
        released: bool,
        /// Drawn at the next request: the worker came back on a new screen.
        fresh: bool,
        /// Left in the prompt at the next request, as a person typing would.
        typing: Option<String>,
        /// Every request the pass sent, by type.
        requests: Vec<String>,
    }

    #[cfg(unix)]
    impl FakeEngine {
        /// The worker came back from a stop as `session`, running `running`.
        fn come_back(&mut self, session: WorkerSessionId, running: &str) {
            self.session = session;
            self.running = running.to_owned();
            self.stopped = false;
            self.released = false;
            self.fresh = true;
        }

        fn asked(&self, request: &str) -> usize {
            self.requests.iter().filter(|name| *name == request).count()
        }
    }

    /// A fake terminal host holding one Claude session `columns` wide, which
    /// answers `/restart` with `reply`, and reports `restart` as Claude's cached
    /// flag.
    #[cfg(unix)]
    fn fake_host(
        session: WorkerSessionId,
        reply: Reply,
        restart: Option<bool>,
        columns: u16,
    ) -> (
        tempfile::TempDir,
        crate::HostClient,
        Arc<Mutex<Vec<String>>>,
    ) {
        let (directory, client, submitted, _) = fake_engine(session, reply, restart, columns);
        (directory, client, submitted)
    }

    /// The fake engine's directory and client, what was typed into it, and its
    /// state.
    #[cfg(unix)]
    type FakeEngineParts = (
        tempfile::TempDir,
        crate::HostClient,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<FakeEngine>>,
    );

    /// As `fake_host`, and the engine's state. It also stops a session the way
    /// the engine does for Swarm's own stop: a retained stop, then a release.
    #[cfg(unix)]
    #[allow(clippy::too_many_lines)]
    fn fake_engine(
        session: WorkerSessionId,
        reply: Reply,
        restart: Option<bool>,
        columns: u16,
    ) -> FakeEngineParts {
        use std::fmt::Write as _;

        use swarm_terminal::{CanonicalTerminalState, JournalLimits, TerminalSize};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("host.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let submitted = Arc::new(Mutex::new(Vec::<String>::new()));
        let recorder = submitted.clone();
        let engine = Arc::new(Mutex::new(FakeEngine {
            session,
            running: OLDER.to_owned(),
            stopped: false,
            released: false,
            fresh: false,
            typing: None,
            requests: Vec::new(),
        }));
        let shared = engine.clone();
        tokio::spawn(async move {
            let mut terminal = CanonicalTerminalState::new(
                JournalLimits::new(64 * 1024, 64),
                TerminalSize::new(30, columns),
            );
            let mut transcript = String::from(reply.screen_before());
            let mut typed = String::new();
            let redraw = |terminal: &mut CanonicalTerminalState, transcript: &str, typed: &str| {
                terminal.push(claude_screen(transcript, typed, columns));
            };
            redraw(&mut terminal, &transcript, &typed);
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                    continue;
                }
                let request: HostRequest = serde_json::from_str(&line).unwrap();
                // Scoped, so the lock is never held across an await.
                let response = {
                    let mut engine = shared.lock().unwrap();
                    engine.requests.push(
                        serde_json::to_value(&request).unwrap()["type"]
                            .as_str()
                            .unwrap()
                            .to_owned(),
                    );
                    if std::mem::take(&mut engine.fresh) {
                        transcript = String::from("● Done.\r\n");
                        typed.clear();
                        redraw(&mut terminal, &transcript, &typed);
                    }
                    if let Some(text) = engine.typing.take() {
                        typed = text;
                        redraw(&mut terminal, &transcript, &typed);
                    }
                    match request {
                        HostRequest::ProviderCapabilities => HostResponse::ProviderCapabilities {
                            claude_code: true,
                            codex: false,
                            experimental: None,
                            claude_release: Some(release()),
                            codex_release: None,
                            claude_restart: restart,
                        },
                        HostRequest::ListSessions => HostResponse::Sessions {
                            sessions: (!engine.released)
                                .then(|| swarm_terminal::HostSessionSummary {
                                    session_id: engine.session,
                                    running: !engine.stopped,
                                    stop_pending_release: engine.stopped,
                                    resources: None,
                                    last_output_at: None,
                                    recovery_attempt: None,
                                    provider_start: None,
                                    provider_selection: None,
                                    continuation_unavailable: false,
                                    continuation_recovery: None,
                                    provider_executable: Some(engine.running.clone()),
                                    provider_tools_relay: None,
                                })
                                .into_iter()
                                .collect(),
                        },
                        HostRequest::Read { .. } => HostResponse::Output {
                            session_id: engine.session,
                            running: !engine.stopped,
                            resume: swarm_terminal::Resume::Snapshot {
                                snapshot: terminal.snapshot(),
                            },
                            provider_turn: None,
                            last_output_at: None,
                        },
                        HostRequest::Write { bytes, .. } => {
                            if bytes == b"\r" {
                                let _ = write!(transcript, "\r\n❯ {typed}\r\n");
                                if typed == "/restart" {
                                    match reply {
                                    Reply::Moves | Reply::MovesPastAnOldAnswer => {
                                        engine.running = INSTALLED.to_owned();
                                        transcript.push_str("  ⎿  Successfully updated from 2.1.309 to version 2.1.310\r\n");
                                    }
                                    Reply::Refuses => transcript.push_str(
                                        "  ⎿  Can't restart while Remote Control is connected.\r\n",
                                    ),
                                    Reply::Unknown => {
                                        transcript.push_str("\r\n● Unknown command: /restart\r\n");
                                    }
                                }
                                }
                                recorder.lock().unwrap().push(std::mem::take(&mut typed));
                            } else {
                                typed.push_str(&String::from_utf8(bytes).unwrap());
                            }
                            redraw(&mut terminal, &transcript, &typed);
                            HostResponse::Acknowledged
                        }
                        HostRequest::HostStatus => HostResponse::HostStatus {
                            status: swarm_terminal::TerminalHostStatus {
                                protocol_version: swarm_terminal::PROTOCOL_VERSION,
                                host_version: crate::build_version().to_owned(),
                                host_build_id: Some(crate::worker_engine_build_id().to_owned()),
                                draining: false,
                                running_sessions: usize::from(!engine.stopped),
                                retained_sessions: usize::from(!engine.released),
                                busy_sessions: Some(0),
                                unreadable_sessions: Some(0),
                                resources: None,
                                takeover_relay: true,
                            },
                        },
                        HostRequest::Ping => HostResponse::Pong {
                            protocol_version: swarm_terminal::PROTOCOL_VERSION,
                        },
                        HostRequest::StopRetained { session_id } => {
                            assert_eq!(
                                session_id, engine.session,
                                "only the live session is stopped"
                            );
                            engine.stopped = true;
                            HostResponse::Acknowledged
                        }
                        HostRequest::Stop { session_id } => {
                            assert!(
                                session_id == engine.session && engine.stopped,
                                "only a session a retained stop stopped is released"
                            );
                            engine.released = true;
                            HostResponse::Acknowledged
                        }
                        other => panic!("the update pass sent an unexpected request: {other:?}"),
                    }
                };
                let mut bytes = serde_json::to_vec(&response).unwrap();
                bytes.push(b'\n');
                let _ = reader.get_mut().write_all(&bytes).await;
            }
        });
        (directory, crate::HostClient::new(socket), submitted, engine)
    }

    #[cfg(unix)]
    fn hive_with_working_worker(
        client: crate::HostClient,
        session: WorkerSessionId,
    ) -> (AppState, HashMap<WorkerSessionId, ProviderSignals>) {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Fix the build", "/workspace/petal")
            .unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Active)
            .unwrap();
        let mut state = AppState::default()
            .with_terminal_host(client, "fixture-only")
            .with_task_store(store);
        // A start admitted, as on a quiet machine, so a stop can be followed by
        // one. The machine running the test is not the one under test.
        state.test_start_admission = Some(crate::runtime::CoordinatorStartAdmission::Allowed);
        let observed = HashMap::from([(session, signals(ProviderActivity::Resting, 0))]);
        (state, observed)
    }

    /// The whole slice against a terminal: a resting worker on an older Claude
    /// is sent `/restart`, comes back on the installed release, is told once to
    /// carry on because it had Active work, and is then left alone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_resting_worker_is_restarted_onto_the_update_and_told_to_carry_on() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted) = fake_host(session, Reply::Moves, None, WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(*submitted.lock().unwrap(), vec!["/restart".to_owned()]);

        assert_eq!(advance(&state, &observed).await, 0);
        {
            let sent = submitted.lock().unwrap();
            assert_eq!(sent.len(), 2);
            assert!(
                sent[1].starts_with("[Swarm] This session was restarted onto Claude Code 2.1.310")
            );
        }

        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(
            submitted.lock().unwrap().len(),
            2,
            "nothing more once it has arrived"
        );
    }

    /// The operator's report, 2026-10-31: on a 48-column worker Claude wraps
    /// the notice inside the words delivery looks for. It must still be seen,
    /// and Enter pressed, rather than left in the prompt.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_carry_on_is_submitted_when_a_narrow_prompt_wraps_it() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted) = fake_host(session, Reply::Moves, None, 48);
        let (state, observed) = hive_with_working_worker(client, session);
        let wrapped = claude_prompt(
            std::str::from_utf8(&carry_on_message(Some("2.1.310")).bytes)
                .unwrap()
                .trim_end_matches('\r'),
            48,
        );
        assert!(
            wrapped.contains("restarted\u{1b}[38Gonto\r\n  Claude"),
            "the fixture must wrap inside the marker: {wrapped:?}"
        );

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(advance(&state, &observed).await, 0);
        let sent = submitted.lock().unwrap();
        assert_eq!(sent.len(), 2, "the notice was typed but never submitted");
        assert!(sent[1].starts_with("[Swarm] This session was restarted onto Claude Code 2.1.310"));
    }

    /// Claude refused, so the worker is still behind. It is not asked again on
    /// every rest; the Restart button is what asks again.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_refused_restart_is_not_repeated_until_the_operator_asks() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted) = fake_host(session, Reply::Refuses, None, WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(*submitted.lock().unwrap(), vec!["/restart".to_owned()]);
        assert_eq!(state.provider_updates.asked_onto(&release()), vec![session]);

        state.provider_updates.ask_again(&[session]);
        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(submitted.lock().unwrap().len(), 2);
    }

    /// Measured 2026-10-26: Claude's flag was off, and every worker Swarm asked
    /// onto 2.1.311 answered "Unknown command: /restart", twice. With the flag
    /// read first, nothing is typed at all: the worker is stopped and started
    /// instead (ADR 0197).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_switched_off_restart_is_never_typed() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(false), WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);
        state.provider_updates.ask_again(&[session]);
        assert_eq!(advance(&state, &observed).await, 0);
        assert!(submitted.lock().unwrap().is_empty());
        assert!(
            !state
                .provider_updates
                .moves_in_place(&release(), Some(false))
        );
    }

    /// The backstop for a flag Swarm cannot read: Claude's own answer stops the
    /// asking for that release, and the worker that gave it is stopped and
    /// started instead, once.
    #[cfg(unix)]
    #[tokio::test]
    async fn claudes_unknown_command_answer_ends_in_place_updates_for_the_release() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted, engine) =
            fake_engine(session, Reply::Unknown, None, WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(advance(&state, &observed).await, 1);
        assert!(!state.provider_updates.moves_in_place(&release(), None));
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);

        state.provider_updates.ask_again(&[session]);
        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(*submitted.lock().unwrap(), vec!["/restart".to_owned()]);
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);

        // A newer release is asked about afresh.
        let newer = ProviderRelease {
            resolved_path: "/home/op/.local/share/claude/versions/2.1.311".into(),
            version: Some("2.1.311".into()),
            installed_at: Some(2_000),
        };
        assert!(state.provider_updates.moves_in_place(&newer, None));

        // And the flag, once Swarm can read it again, outranks the answer.
        assert!(
            state
                .provider_updates
                .moves_in_place(&release(), Some(true))
        );
    }

    /// Measured 2026-10-27: a second after each API start Swarm marked 2.1.312
    /// from an answer already on a worker's screen, and the mark held after
    /// Claude's flag switched on. A flag Swarm can read is never overruled by
    /// what a screen still shows.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_flag_that_reads_on_outranks_an_old_answer_on_screen() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted) =
            fake_host(session, Reply::MovesPastAnOldAnswer, Some(true), WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(submitted.lock().unwrap()[0], "/restart");
        assert!(
            state
                .provider_updates
                .moves_in_place(&release(), Some(true))
        );
    }

    /// An API restart forgets every ask. The worker still shows Claude's answer
    /// to the last one, so it is read before anything is typed again, and the
    /// worker is stopped and started rather than asked twice.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_answer_still_on_screen_is_read_before_asking_again() {
        let session = WorkerSessionId::new();
        let (directory, client, submitted, engine) =
            fake_engine(session, Reply::Unknown, None, WIDE);
        let (state, observed) = hive_with_working_worker(client, session);
        assert_eq!(advance(&state, &observed).await, 1);

        let reloaded = hive_with_working_worker(
            crate::HostClient::new(directory.path().join("host.sock")),
            session,
        )
        .0;
        assert_eq!(advance(&reloaded, &observed).await, 1);
        assert_eq!(*submitted.lock().unwrap(), vec!["/restart".to_owned()]);
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);
        assert!(!reloaded.provider_updates.moves_in_place(&release(), None));
    }

    /// A refusal over Remote Control is not Claude lacking the command, so it
    /// leaves the button asking again in place.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_refusal_is_not_read_as_a_missing_command() {
        let session = WorkerSessionId::new();
        let (_directory, client, _submitted) = fake_host(session, Reply::Refuses, None, WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(advance(&state, &observed).await, 0);
        assert!(state.provider_updates.moves_in_place(&release(), None));
        assert!(
            state
                .provider_updates
                .moves_in_place(&release(), Some(true))
        );
    }

    #[test]
    fn the_button_lets_a_refused_worker_be_asked_again() {
        let updates = ProviderUpdates::default();
        let session = WorkerSessionId::new();
        updates.requests().insert(session, asked(INSTALLED, false));

        assert_eq!(updates.asked_onto(&release()), vec![session]);
        updates.ask_again(&[session]);
        assert!(updates.asked_onto(&release()).is_empty());
    }

    #[test]
    fn the_button_stops_a_session_that_answered_it_has_no_restart() {
        let updates = ProviderUpdates::default();
        let session = WorkerSessionId::new();
        let release = release();
        let in_place = |updates: &ProviderUpdates| {
            updates.restarts_in_place(
                ProviderKind::ClaudeCode,
                Some(&release),
                Some(true),
                session,
                Some(OLDER),
            )
        };
        updates.requests().insert(session, asked(INSTALLED, false));
        assert!(in_place(&updates));

        updates
            .requests()
            .get_mut(&session)
            .unwrap()
            .answered_unknown = true;
        assert!(!in_place(&updates));
        assert!(
            updates.asked_onto(&release).is_empty(),
            "a worker Swarm will stop is not waiting on the operator"
        );
    }

    /// What the Updates view counts as Swarm's to move, so it asks the
    /// operator only about the rest.
    #[test]
    fn swarm_moves_a_claude_worker_itself_until_it_has_been_stopped_once() {
        let updates = ProviderUpdates::default();
        let worker = WorkerId::new();
        let release = release();
        let queen = Some(WorkerId::new());
        let session = |provider| ActiveWorkerSession {
            worker_id: worker,
            session_id: WorkerSessionId::new(),
            provider,
            started_at: 0,
        };
        let moves = |updates: &ProviderUpdates, provider, running| {
            updates.moves_itself(
                &session(provider),
                Some(&release),
                running,
                Some(false),
                queen,
            )
        };

        assert!(moves(&updates, ProviderKind::ClaudeCode, Some(OLDER)));
        assert!(!moves(&updates, ProviderKind::ClaudeCode, Some(INSTALLED)));
        assert!(!moves(
            &updates,
            ProviderKind::ClaudeCode,
            Some("/usr/bin/bash")
        ));
        assert!(!moves(&updates, ProviderKind::Codex, Some(OLDER)));

        updates
            .stopped()
            .insert(worker, stopped_for(INSTALLED, false));
        assert!(!moves(&updates, ProviderKind::ClaudeCode, Some(OLDER)));
    }

    /// Queen is never stopped (ADR 0197). She is Swarm's to move only where
    /// `/restart` reaches her in place; otherwise the Updates view asks the
    /// operator about her, as before.
    #[test]
    fn swarm_moves_queen_itself_only_in_place() {
        let updates = ProviderUpdates::default();
        let release = release();
        let queen = ActiveWorkerSession {
            worker_id: WorkerId::new(),
            session_id: WorkerSessionId::new(),
            provider: ProviderKind::ClaudeCode,
            started_at: 0,
        };
        let moves = |updates: &ProviderUpdates, restart| {
            updates.moves_itself(
                &queen,
                Some(&release),
                Some(OLDER),
                restart,
                Some(queen.worker_id),
            )
        };

        assert!(moves(&updates, Some(true)), "/restart reaches her in place");
        assert!(
            !moves(&updates, Some(false)),
            "never stopped, so the operator's"
        );
        updates.requests().insert(
            queen.session_id,
            UpdateRequest {
                answered_unknown: true,
                ..asked(INSTALLED, false)
            },
        );
        assert!(
            !moves(&updates, Some(true)),
            "she answered she has no /restart, so the operator's"
        );
    }

    #[test]
    fn the_notice_after_a_stop_says_why_and_that_scheduled_jobs_are_gone() {
        let notice = returned_message(Some("2.1.310"));
        assert_eq!(notice.busy, BusyPolicy::Wait);
        let text = String::from_utf8(notice.bytes).unwrap();
        assert!(text.starts_with(
            "[Swarm] This session was stopped and started again onto Claude Code 2.1.310"
        ));
        assert!(text.contains("because Claude here has no /restart"));
        assert!(text.contains("Scheduled jobs (CronCreate, /loop)"));
        assert!(text.ends_with("keep waiting.\r"));
        assert!(text.contains(std::str::from_utf8(&notice.marker).unwrap()));
    }

    #[cfg(unix)]
    fn petal(state: &AppState) -> WorkerId {
        task_store(state)
            .unwrap()
            .list_worker_profiles()
            .unwrap()
            .into_iter()
            .find(|profile| profile.name == "Petal")
            .unwrap()
            .id
    }

    /// The whole fallback against a terminal: a resting worker on an account
    /// without `/restart` is stopped with its conversation kept, owed a return,
    /// keeps its identity and its Active task, and once it is back on the
    /// installed release it is told what happened, once.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_worker_without_restart_comes_back_on_the_release_and_is_told_once() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(false), WIDE);
        let (state, observed) = hive_with_working_worker(client, session);
        let store = task_store(&state).unwrap();
        let worker = petal(&state);

        assert_eq!(advance(&state, &observed).await, 1);
        {
            let engine = engine.lock().unwrap();
            assert_eq!(
                (engine.asked("stop_retained"), engine.asked("stop")),
                (1, 1)
            );
        }
        assert_eq!(store.worker_revival_intents().unwrap(), vec![worker]);
        assert_eq!(
            store.last_session_end_reason(worker).unwrap().as_deref(),
            Some("provider_update_restart")
        );
        assert!(store.worker_has_active_task(worker).unwrap());
        assert_eq!(
            advance(&state, &observed).await,
            0,
            "nothing more while it is down"
        );

        // The supervisor starts it again: a new session on the installed release.
        let back = WorkerSessionId::new();
        store.bind_worker_session(worker, back).unwrap();
        engine.lock().unwrap().come_back(back, INSTALLED);
        let observed = HashMap::from([(back, signals(ProviderActivity::Resting, 0))]);

        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(advance(&state, &observed).await, 0);
        let sent = submitted.lock().unwrap();
        assert_eq!(sent.len(), 1, "told once: {sent:?}");
        assert!(sent[0].starts_with(
            "[Swarm] This session was stopped and started again onto Claude Code 2.1.310"
        ));
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);
    }

    /// "Learned from the session itself" (2026-12-04): the account's flag says
    /// `/restart` is on, but this session answers that it has none. It falls
    /// back to one stop, and is never stopped twice for the release, even if
    /// it comes back still behind.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_session_that_answers_unknown_is_stopped_once_whatever_the_flag() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(true), WIDE);
        let (state, observed) = hive_with_working_worker(client, session);
        let store = task_store(&state).unwrap();
        let worker = petal(&state);

        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(*submitted.lock().unwrap(), vec!["/restart".to_owned()]);
        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);
        assert!(state.provider_updates.asked_onto(&release()).is_empty());
        assert!(
            state
                .provider_updates
                .moves_in_place(&release(), Some(true)),
            "one session's answer does not speak for the account"
        );

        let back = WorkerSessionId::new();
        store.bind_worker_session(worker, back).unwrap();
        engine.lock().unwrap().come_back(back, OLDER);
        let observed = HashMap::from([(back, signals(ProviderActivity::Resting, 0))]);
        assert_eq!(
            advance(&state, &observed).await,
            1,
            "a new session is asked once"
        );
        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);
        assert_eq!(submitted.lock().unwrap().len(), 2);
    }

    /// The same rest a `/restart` waits for, and the engine update's second
    /// look: never mid-turn, and never over what someone has typed.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_worker_is_stopped_only_when_it_rests_with_nothing_typed() {
        let session = WorkerSessionId::new();
        let (_directory, client, _submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(false), WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        let working = HashMap::from([(session, signals(ProviderActivity::Active, 0))]);
        assert_eq!(advance(&state, &working).await, 0);
        let shells = HashMap::from([(session, signals(ProviderActivity::Resting, 1))]);
        assert_eq!(advance(&state, &shells).await, 0);
        engine.lock().unwrap().typing = Some("half a thought".to_owned());
        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(engine.lock().unwrap().asked("ping"), 0);

        engine.lock().unwrap().typing = Some(String::new());
        assert_eq!(advance(&state, &observed).await, 1);
        assert_eq!(engine.lock().unwrap().asked("stop_retained"), 1);
    }

    /// Someone at the worker's terminal holds the stop, as for the engine
    /// update: a stop while the operator types loses what they typed.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_worker_someone_is_at_is_not_stopped() {
        let session = WorkerSessionId::new();
        let (_directory, client, _submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(false), WIDE);
        let (state, observed) = hive_with_working_worker(client, session);
        let store = task_store(&state).unwrap();
        let device = swarm_domain::PresenceDeviceId::new();
        let now = unix_timestamp();
        store
            .record_presence_observation(
                device,
                swarm_domain::PresenceDeviceClass::Desktop,
                swarm_domain::PresenceObservationState::Active,
                now,
            )
            .unwrap();
        store
            .renew_worker_engagement(session, Some(device), now, 300)
            .unwrap();

        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(engine.lock().unwrap().asked("ping"), 0);
    }

    /// Queen is never stopped by this pass, whatever her flag says and however
    /// she rests. She stays on the operator's Restart, as before ADR 0197.
    #[cfg(unix)]
    #[tokio::test]
    async fn queen_behind_the_release_is_never_stopped() {
        let session = WorkerSessionId::new();
        let (_directory, client, submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(false), WIDE);
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        store.bind_worker_session(queen.id, session).unwrap();
        let mut state = AppState::default()
            .with_terminal_host(client, "fixture-only")
            .with_task_store(store);
        state.test_start_admission = Some(crate::runtime::CoordinatorStartAdmission::Allowed);
        let observed = HashMap::from([(session, signals(ProviderActivity::Resting, 0))]);

        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(advance(&state, &observed).await, 0);
        let engine = engine.lock().unwrap();
        assert_eq!(
            (engine.asked("stop_retained"), engine.asked("stop")),
            (0, 0)
        );
        assert!(submitted.lock().unwrap().is_empty(), "nothing typed either");
        assert!(state.provider_updates.stopped().is_empty());
    }

    /// A worker is stopped only when it can be started again now.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_stop_waits_for_a_start_that_is_admitted() {
        let session = WorkerSessionId::new();
        let (_directory, client, _submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(false), WIDE);
        let (mut state, observed) = hive_with_working_worker(client, session);

        state.test_start_admission =
            Some(crate::runtime::CoordinatorStartAdmission::DeferredUnavailable);
        assert_eq!(advance(&state, &observed).await, 0);
        assert_eq!(engine.lock().unwrap().asked("ping"), 0);

        state.test_start_admission = Some(crate::runtime::CoordinatorStartAdmission::Allowed);
        assert_eq!(advance(&state, &observed).await, 1);
    }

    /// The Restart button runs this pass while it holds the worker lifecycle.
    /// The pass must not wait for that lock, or the button would wait on itself.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_pass_run_under_the_worker_lifecycle_stops_nobody_and_does_not_wait() {
        let session = WorkerSessionId::new();
        let (_directory, client, _submitted, engine) =
            fake_engine(session, Reply::Unknown, Some(false), WIDE);
        let (state, observed) = hive_with_working_worker(client, session);

        let lifecycle = state.worker_lifecycle.lock().await;
        let moved = tokio::time::timeout(Duration::from_secs(10), advance(&state, &observed))
            .await
            .expect("the pass waited for the lock its caller holds");
        assert_eq!(moved, 0);
        assert_eq!(engine.lock().unwrap().asked("ping"), 0);
        drop(lifecycle);

        assert_eq!(advance(&state, &observed).await, 1);
    }
}
