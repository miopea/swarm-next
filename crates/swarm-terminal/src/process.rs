use std::{
    collections::{HashMap, VecDeque},
    io::Read,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use swarm_engine_types::{
    ConversationRecoveryAttempt, FederationStewardTakeoverLeaseId, ProviderKind,
    TerminalControlError, TerminalControlGrant, TerminalControlIdentity, WorkerSessionId,
};
use thiserror::Error;
use tokio::sync::watch;
use tracing::warn;

use crate::control_gate::{ControlGateError, TerminalControlGate};

use crate::{
    CanonicalTerminalState, HistoryAppendOutcome, HistoryCursor, HistoryDiagnostics, HistoryError,
    HistoryPage, HistorySessionSummary, HistoryStore, JournalLimits, ProviderActivity,
    ProviderCommand, Resume, TerminalTakeoverLease, TerminalWriteAuditEntry,
    TerminalWriteProvenance, TerminalWriteResult, classify_provider_activity,
};

pub const MAX_TERMINAL_ROWS: u16 = 200;
pub const MAX_TERMINAL_COLUMNS: u16 = 320;
pub const MAX_TERMINAL_CELLS: usize = 32_000;
pub const MIN_TERMINAL_ROWS: u16 = 4;
pub const MIN_TERMINAL_COLUMNS: u16 = 20;
const MAX_WRITE_AUDIT_ENTRIES: usize = 10_000;
const WRITE_AUDIT_RETENTION_SECONDS: i64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub rows: u16,
    pub columns: u16,
}

impl TerminalSize {
    #[must_use]
    pub const fn new(rows: u16, columns: u16) -> Self {
        Self { rows, columns }
    }

    fn as_pty_size(self) -> PtySize {
        PtySize {
            rows: self.rows,
            cols: self.columns,
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    fn validate(self) -> Result<(), SessionRegistryError> {
        let cells = usize::from(self.rows) * usize::from(self.columns);
        if self.rows < MIN_TERMINAL_ROWS
            || self.columns < MIN_TERMINAL_COLUMNS
            || self.rows > MAX_TERMINAL_ROWS
            || self.columns > MAX_TERMINAL_COLUMNS
            || cells > MAX_TERMINAL_CELLS
        {
            return Err(SessionRegistryError::Terminal(format!(
                "terminal dimensions must be at least {MIN_TERMINAL_ROWS} rows and \
                 {MIN_TERMINAL_COLUMNS} columns, and within {MAX_TERMINAL_ROWS} rows, \
                 {MAX_TERMINAL_COLUMNS} columns, and {MAX_TERMINAL_CELLS} cells"
            )));
        }
        Ok(())
    }
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self::new(24, 80)
    }
}

#[derive(Debug, Error)]
pub enum SessionRegistryError {
    #[error("terminal session limit of {limit} reached")]
    SessionLimitReached { limit: usize },
    #[error("terminal host is draining for an update")]
    HostDraining,
    #[error("workspace is outside the configured roots: {0}")]
    WorkspaceNotAllowed(PathBuf),
    #[error("workspace cannot be resolved: {0}")]
    WorkspaceUnavailable(PathBuf),
    #[error("terminal session was not found")]
    SessionNotFound,
    #[error("terminal takeover authority conflicts with the active lease")]
    TakeoverConflict,
    #[error("terminal takeover authority is missing, stale, or expired")]
    TakeoverDenied,
    #[error("terminal control refused: {0:?}")]
    ControlDenied(TerminalControlError),
    #[error("this terminal requires generation-bound control")]
    ControlGenerationRequired,
    #[error("terminal input must contain between 1 and 65536 bytes")]
    InvalidControlInput,
    #[error("terminal operation failed: {0}")]
    Terminal(String),
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error("terminal session lock was poisoned")]
    LockPoisoned,
    /// The terminal has not yet taken earlier input, which its writer still
    /// holds. Nothing of this input was written, so sending it again later
    /// cannot duplicate it (ADR 0215).
    #[error("the terminal has not read earlier input yet; none of this input was written")]
    InputPending,
    /// ⚠️ SEVEN CONDITIONS USED TO SHARE ONE SENTENCE, and the sentence named
    /// none of them. An operator on 2026-09-22 reported a worker that flashed
    /// "No conversation found to continue" and went back to sleep, on a build
    /// where every gate had been checked and looked open; nothing anywhere said
    /// which one refused, so the only way to narrow it was to read the code and
    /// guess. Same disease as `apiary_join_not_ready`, which collapsed twenty
    /// causes into one unclassifiable code.
    ///
    /// The reason is a detail, not a decision: recovery still refuses in exactly
    /// the cases it refused before.
    #[error("continuation recovery was refused: {0}")]
    RecoveryRefused(RecoveryRefusal),
    #[error("the recorded recovery successor is no longer available; it will not be restarted")]
    RecoverySuccessorUnavailable,
    #[error("the final fresh startup failed; manual recovery is required")]
    RecoveryLaunchFailed,
}

/// Which gate refused a continuation recovery.
///
/// Each of these was reachable before and indistinguishable from the others.
/// They are worded for an operator reading a stuck worker, because that is who
/// ends up holding the question.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryRefusal {
    /// The engine was asked about a recovery this session is not on.
    AttemptMismatch,
    /// No fresh launch was retained, so there is nothing to start instead.
    NoRetainedLaunch,
    /// The provider is still running; nothing has failed yet.
    StillRunning,
    /// Somebody has used this terminal, so it is theirs and is never replaced.
    Engaged,
    /// The process has not exited, so its outcome is not yet known.
    StillAlive,
    /// It exited cleanly or was killed by a signal: neither is a failed start.
    NotAFailedStart,
    /// The ladder has no further step, so a fresh start is not the next move.
    LadderExhausted,
    /// The fresh start could not be built at all, so none was ever retained.
    UnusableLaunch,
}

/// Whether the evidence forbids replacing this session, and why.
///
/// ⚠️ STRUCTURAL, NOT TEXTUAL. This used to also require the provider's exact
/// refusal wording and exit code exactly 1, which is what made the 1.13.1
/// relaxation of the fallback invisible — the gate in front of it still
/// demanded the thing it had stopped needing. A clean exit is not a failure and
/// a signalled exit was somebody else's decision, so both still refuse; and
/// engagement always refuses, because typing into a terminal makes it yours.
fn refuse_recovery(
    reader_running: bool,
    capture: &crate::startup_failure::StartupFailureCapture,
    exit: Option<portable_pty::ExitStatus>,
) -> Option<RecoveryRefusal> {
    if reader_running {
        return Some(RecoveryRefusal::StillRunning);
    }
    if !capture.failed_before_anyone_used_it() {
        return Some(RecoveryRefusal::Engaged);
    }
    let Some(exit) = exit else {
        return Some(RecoveryRefusal::StillAlive);
    };
    if exit.signal().is_some() || exit.exit_code() == 0 {
        return Some(RecoveryRefusal::NotAFailedStart);
    }
    None
}

impl std::fmt::Display for RecoveryRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::AttemptMismatch => "this session is not on the recovery attempt it was asked about",
            Self::NoRetainedLaunch => "no fresh start was retained for this session, so there is nothing to start instead",
            Self::StillRunning => "the provider is still running",
            Self::Engaged => "somebody has already used this terminal, and it is never replaced once they have",
            Self::StillAlive => "the provider has not exited, so nothing has failed yet",
            Self::NotAFailedStart => "the provider exited cleanly or was stopped by a signal, neither of which is a failed start",
            Self::LadderExhausted => "there is no further recovery step after this one",
            Self::UnusableLaunch => {
                "the replacement start could not be built, so none was retained for this session"
            }
        })
    }
}

/// Prepared by the provider adapter, never accepted as a caller-supplied IPC
/// command. Retained only for one eligible engine-owned continuation attempt.
pub struct FreshRecoveryLaunch {
    command: ProviderCommand,
    size: TerminalSize,
    allow_outside_roots: bool,
}

impl FreshRecoveryLaunch {
    /// Bounds retained launch configuration before any provider is created.
    /// # Errors
    /// Refuses invalid geometry, relative workspaces or oversized commands.
    pub fn new(
        mut command: ProviderCommand,
        size: TerminalSize,
        allow_outside_roots: bool,
    ) -> Result<Self, SessionRegistryError> {
        size.validate()?;
        let bytes = command.arguments.iter().try_fold(
            command
                .executable
                .as_os_str()
                .len()
                .saturating_add(command.working_directory.as_os_str().len()),
            |total, argument| {
                total
                    .checked_add(std::mem::size_of::<String>())?
                    .checked_add(argument.len())
            },
        );
        if !command.working_directory.is_absolute()
            || bytes
                .and_then(|bytes| u64::try_from(bytes).ok())
                .is_none_or(|bytes| bytes > crate::MAX_REQUEST_BYTES)
        {
            return Err(SessionRegistryError::RecoveryRefused(
                RecoveryRefusal::UnusableLaunch,
            ));
        }
        // Do not retain oversized spare capacities supplied by a builder.
        command.executable.shrink_to_fit();
        command.working_directory.shrink_to_fit();
        for argument in &mut command.arguments {
            argument.shrink_to_fit();
        }
        command.arguments.shrink_to_fit();
        Ok(Self {
            command,
            size,
            allow_outside_roots,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ContinuationRecoveryOutcome {
    SessionCreated { session_id: WorkerSessionId },
    LaunchFailed,
}

/// What the host knows about one live terminal without reading its contents.
#[derive(Clone, Debug)]
pub struct SessionResourceState {
    pub session_id: WorkerSessionId,
    pub running: bool,
    pub stop_pending_release: bool,
    pub resources: Option<crate::ProcessResourceSample>,
    /// Wall-clock second of this terminal's most recent output.
    pub last_output_at: i64,
    pub recovery_attempt: Option<ConversationRecoveryAttempt>,
    pub provider_start: Option<crate::ProviderSessionStartObservation>,
    pub provider_selection: Option<swarm_engine_types::ProviderConversationSelection>,
    pub continuation_unavailable: bool,
    pub continuation_recovery: Option<ContinuationRecoveryOutcome>,
    /// The executable the session's process is running now.
    pub provider_executable: Option<String>,
    /// Whether Swarm's tools relay runs under the provider (ADR 0123). `None`
    /// for a shell and whenever the process table cannot say.
    pub provider_tools_relay: Option<bool>,
}

/// Seconds since the Unix epoch, saturating rather than panicking on a clock
/// set before it.
fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs().cast_signed())
}

pub struct ProcessTerminalSession {
    id: WorkerSessionId,
    stop_pending_release: AtomicBool,
    /// Latches the single log line a provider exit gets.
    ///
    /// A child could die at any moment and nothing anywhere recorded it. The
    /// only trace was an API warning ~20 seconds later saying the host "no
    /// longer reports" the session, which reads as a host fault; one Queen
    /// outage was investigated as exactly that before the real cause — her
    /// provider exiting — was found. The exit status is read in eleven places
    /// in this file and was logged in none of them. The poll observes the
    /// transition on every pass, so this keeps it to one line, not one a pass.
    exit_reported: AtomicBool,
    recovery_attempt: OnceLock<ConversationRecoveryAttempt>,
    startup_failure: Arc<Mutex<crate::startup_failure::StartupFailureCapture>>,
    continuation_launch: OnceLock<FreshRecoveryLaunch>,
    recovery_successor: OnceLock<ContinuationRecoveryOutcome>,
    provider_lifecycle: Mutex<Option<crate::ProviderLifecycleGate>>,
    /// Claude's own report of its current turn (ADR 0123). `None` until the
    /// first hook lands, which is what an older engine's sessions always say.
    provider_turn: Mutex<Option<crate::ProviderTurn>>,
    /// Text held for the worker's next tool batch (ADR 0305).
    turn_context: Mutex<crate::turn_context::TurnContextSlot>,
    /// What maintenance admission may believe about this session's turns and
    /// the input written since them (ADR 0156). Taken after `provider_turn`,
    /// and after `input`; never before either.
    turn_ledger: Mutex<crate::turn_ledger::TurnLedger>,
    control: TerminalControlGate,
    control_changes: watch::Sender<()>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    /// The session's input: its guard, its writer thread, the release a stop
    /// uses, and its order (ADR 0215).
    input: crate::session_input::TerminalInput,
    master: Mutex<Box<dyn MasterPty + Send>>,
    terminal_state: Arc<Mutex<CanonicalTerminalState>>,
    output_state: watch::Sender<bool>,
    reader_running: Arc<AtomicBool>,
    reader_thread: Mutex<Option<JoinHandle<()>>>,
    history: Option<Arc<HistoryStore>>,
    /// Wall-clock second of the most recent PTY output. The reader already sees
    /// every byte, so this is the one owner of how long a worker has been
    /// silent; nothing has to poll a terminal to find out.
    last_output_at: Arc<AtomicI64>,
    /// Which provider this session is running, when that is known.
    ///
    /// `None` for a shell, which carries no agent and is deliberately excluded
    /// from activity classification — see `HostRequest::StartShell`. The host
    /// knows the provider from the request variant it handled, so this is
    /// recorded rather than guessed from the executable name.
    provider: Option<ProviderKind>,
}

/// Owns history from successful registration through reader shutdown, including
/// setup failure and a reader closure dropped because thread creation failed.
struct ReaderHistoryOwner {
    session_id: WorkerSessionId,
    history: Option<Arc<HistoryStore>>,
}

impl ReaderHistoryOwner {
    fn start(
        session_id: WorkerSessionId,
        history: Option<Arc<HistoryStore>>,
    ) -> Result<Self, HistoryError> {
        if let Some(history) = &history {
            history.start_session(session_id)?;
        }
        Ok(Self {
            session_id,
            history,
        })
    }

    fn append(&self, sequence: u64, output: &[u8], state: &Mutex<CanonicalTerminalState>) -> bool {
        let Some(history) = &self.history else {
            return true;
        };
        match history.append(self.session_id, sequence, output) {
            Ok(HistoryAppendOutcome::CheckpointRequired) => {
                let snapshot = match state.lock() {
                    Ok(state) => state.snapshot(),
                    Err(_) => return false,
                };
                if let Err(error) = history.append_checkpoint(self.session_id, &snapshot) {
                    warn!(session_id = %self.session_id, %error, "terminal history checkpoint failed");
                }
            }
            Ok(_) => {}
            Err(error) => {
                warn!(session_id = %self.session_id, %error, "terminal history append failed");
            }
        }
        true
    }
}

impl Drop for ReaderHistoryOwner {
    fn drop(&mut self) {
        if let Some(history) = &self.history
            && let Err(error) = history.finish_session(self.session_id)
        {
            warn!(session_id = %self.session_id, %error, "terminal history finalization failed");
        }
    }
}

impl std::fmt::Debug for ProcessTerminalSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProcessTerminalSession")
            .field("id", &self.id)
            .field(
                "reader_running",
                &self.reader_running.load(Ordering::Acquire),
            )
            .finish_non_exhaustive()
    }
}

impl ProcessTerminalSession {
    /// Spawns a process under a new pseudo-terminal.
    ///
    /// # Errors
    ///
    /// Returns an error when the PTY, reader, writer, or child process cannot
    /// be created.
    pub fn spawn(
        id: WorkerSessionId,
        command: &ProviderCommand,
        limits: JournalLimits,
        size: TerminalSize,
    ) -> Result<Self, SessionRegistryError> {
        Self::spawn_with_history(id, command, limits, size, None, None)
    }

    fn spawn_with_history(
        id: WorkerSessionId,
        command: &ProviderCommand,
        limits: JournalLimits,
        size: TerminalSize,
        history: Option<Arc<HistoryStore>>,
        provider: Option<ProviderKind>,
    ) -> Result<Self, SessionRegistryError> {
        size.validate()?;
        let pair = native_pty_system()
            .openpty(size.as_pty_size())
            .map_err(terminal_error)?;
        let mut command_builder = CommandBuilder::new(&command.executable);
        command_builder.args(&command.arguments);
        command_builder.cwd(&command.working_directory);
        let fork = command.forked_conversation();
        let provider_lifecycle =
            configure_provider_lifecycle(id, provider, fork, &mut command_builder)?;
        configure_terminal_environment(&mut command_builder, &command.executable);
        let mut reader = pair.master.try_clone_reader().map_err(terminal_error)?;
        let input = start_input(id, pair.master.as_ref())?;
        let terminal_state = Arc::new(Mutex::new(CanonicalTerminalState::new(limits, size)));
        let history_owner = ReaderHistoryOwner::start(id, history.as_ref().map(Arc::clone))?;
        if let Some(history) = &history {
            history.append_checkpoint(id, &lock(&terminal_state)?.snapshot())?;
        }
        let reader_terminal_state = Arc::clone(&terminal_state);
        let (output_state, _) = watch::channel(true);
        let reader_output_state = output_state.clone();
        let reader_running = Arc::new(AtomicBool::new(true));
        let reader_state = Arc::clone(&reader_running);
        let last_output_at = Arc::new(AtomicI64::new(unix_seconds()));
        let reader_last_output_at = Arc::clone(&last_output_at);
        let startup_failure = Arc::new(Mutex::new(
            crate::startup_failure::StartupFailureCapture::new(
                provider == Some(ProviderKind::ClaudeCode),
            ),
        ));
        let reader_startup_failure = Arc::clone(&startup_failure);
        let reader_thread = thread::Builder::new()
            .name(format!("terminal-reader-{id:?}"))
            .spawn(move || {
                let mut buffer = vec![0_u8; 8192];
                let mut stream_complete = false;
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => {
                            stream_complete = true;
                            break;
                        }
                        Err(_) => break,
                        Ok(read) => {
                            let output = &buffer[..read];
                            if let Ok(mut capture) = reader_startup_failure.lock() {
                                capture.push(output);
                            }
                            reader_last_output_at.store(unix_seconds(), Ordering::Release);
                            let sequence =
                                if let Ok(mut terminal_state) = reader_terminal_state.lock() {
                                    terminal_state.push(output.to_vec())
                                } else {
                                    break;
                                };
                            if !history_owner.append(sequence, output, &reader_terminal_state) {
                                break;
                            }
                            reader_output_state.send_replace(true);
                        }
                    }
                }
                if let Ok(mut capture) = reader_startup_failure.lock() {
                    capture.finish(stream_complete);
                }
                drop(history_owner);
                reader_state.store(false, Ordering::Release);
                reader_output_state.send_replace(false);
            })
            .map_err(terminal_error)?;

        // Prepare every fallible owned resource before creating the provider.
        // The parent holds the slave open while the reader waits. Spawn failure
        // closes it, ending the reader and its history owner without a child to
        // orphan. After successful spawn there are no fallible setup steps.
        let child = pair
            .slave
            .spawn_command(command_builder)
            .map_err(terminal_error)?;
        drop(pair.slave);

        Ok(Self {
            id,
            stop_pending_release: AtomicBool::new(false),
            exit_reported: AtomicBool::new(false),
            control: TerminalControlGate::default(),
            recovery_attempt: OnceLock::new(),
            startup_failure,
            continuation_launch: OnceLock::new(),
            recovery_successor: OnceLock::new(),
            provider_lifecycle: Mutex::new(provider_lifecycle),
            provider_turn: Mutex::new(None),
            turn_context: Mutex::new(crate::turn_context::TurnContextSlot::default()),
            turn_ledger: Mutex::new(crate::turn_ledger::TurnLedger::default()),
            control_changes: watch::channel(()).0,
            child: Mutex::new(child),
            input,
            master: Mutex::new(pair.master),
            terminal_state,
            output_state,
            reader_running,
            reader_thread: Mutex::new(Some(reader_thread)),
            history,
            last_output_at,
            provider,
        })
    }

    #[must_use]
    pub const fn id(&self) -> WorkerSessionId {
        self.id
    }

    /// Records startup provenance, not evidence of restored provider context.
    /// Owned by this process incarnation and retained across browser/API reloads.
    /// Returns false if a caller tries to replace already recorded provenance.
    pub fn record_recovery_attempt(&self, attempt: ConversationRecoveryAttempt) -> bool {
        let recorded = self.recovery_attempt.set(attempt).is_ok();
        if recorded
            && !matches!(
                attempt.step,
                swarm_engine_types::ConversationRecoveryStep::Continue
            )
            && let Ok(mut capture) = self.startup_failure.lock()
        {
            capture.disarm();
        }
        recorded
    }

    /// Positive evidence from this attempt's actual interactive startup, never
    /// from a timeout, transcript scan or a live prompt. This does not authorize
    /// replacing a worker binding or launching a successor on its own.
    /// # Errors
    /// Returns lock/process errors rather than claiming missing context.
    pub fn continuation_unavailable(&self) -> Result<bool, SessionRegistryError> {
        let Some(attempt) = self.recovery_attempt() else {
            return Ok(false);
        };
        if !matches!(
            attempt.step,
            swarm_engine_types::ConversationRecoveryStep::Continue
        ) || swarm_engine_types::ConversationRecovery::from_attempt(attempt).is_none()
            || self.reader_running()
        {
            return Ok(false);
        }
        let Some(exit) = lock(&self.child)?.try_wait().map_err(terminal_error)? else {
            return Ok(false);
        };
        // ⚠️ STRUCTURAL, NOT TEXTUAL, AND THE API GATES ON THIS BEFORE IT ASKS
        // THE HOST TO RECOVER. Requiring the provider's exact wording and exit
        // code exactly 1 here is what made the 1.13.1 relaxation of
        // `recover_continuation` invisible: the fallback was reachable only
        // through a gate that still demanded the thing it had stopped needing,
        // so a worker printed the message and went back to sleep unchanged.
        //
        // A clean exit is not a failure and a signalled exit was somebody else's
        // decision, so both still refuse. Engagement is respected through
        // `failed_before_anyone_used_it`: a session a human typed into is never
        // replaced, whatever it printed.
        Ok(exit.signal().is_none()
            && exit.exit_code() != 0
            && lock(&self.startup_failure)?.failed_before_anyone_used_it())
    }

    #[must_use]
    pub fn recovery_attempt(&self) -> Option<ConversationRecoveryAttempt> {
        self.recovery_attempt.get().copied()
    }

    /// Installs the adapter-prepared final launch once, without starting it.
    /// Only Claude continuation attempts may own this fallback plan.
    pub fn record_continuation_launch(&self, launch: FreshRecoveryLaunch) -> bool {
        self.provider == Some(ProviderKind::ClaudeCode)
            && self.recovery_attempt().is_some_and(|attempt| {
                matches!(
                    attempt.step,
                    swarm_engine_types::ConversationRecoveryStep::Continue
                ) && swarm_engine_types::ConversationRecovery::from_attempt(attempt).is_some()
            })
            && self.continuation_launch.set(launch).is_ok()
    }

    #[must_use]
    pub fn recovery_successor(&self) -> Option<WorkerSessionId> {
        match self.recovery_successor.get() {
            Some(ContinuationRecoveryOutcome::SessionCreated { session_id }) => Some(*session_id),
            _ => None,
        }
    }

    #[must_use]
    pub fn recovery_launch_failed(&self) -> bool {
        matches!(
            self.recovery_successor.get(),
            Some(ContinuationRecoveryOutcome::LaunchFailed)
        )
    }

    /// Returns retained startup evidence, not a claim of current process liveness
    /// or permission to replace a worker's durable conversation binding.
    ///
    /// # Errors
    /// Returns an error if the lifecycle lock is poisoned.
    pub fn provider_start(
        &self,
    ) -> Result<Option<crate::ProviderSessionStartObservation>, SessionRegistryError> {
        Ok(lock(&self.provider_lifecycle)?
            .as_ref()
            .and_then(crate::ProviderLifecycleGate::observation))
    }

    /// Returns the latest accepted selection revision for this process.
    /// # Errors
    /// Returns an error if the lifecycle lock is poisoned.
    pub fn provider_selection(
        &self,
    ) -> Result<Option<swarm_engine_types::ProviderConversationSelection>, SessionRegistryError>
    {
        Ok(lock(&self.provider_lifecycle)?
            .as_ref()
            .and_then(crate::ProviderLifecycleGate::selection))
    }

    /// Fences provider selection observations without changing the live context.
    /// # Errors
    /// Returns lock/process errors; None means the process cannot be fenced.
    pub fn fence_provider_selection(&self) -> Result<Option<u64>, SessionRegistryError> {
        let mut child = lock(&self.child)?;
        lock(&self.startup_failure)?.disarm();
        let mut gate = lock(&self.provider_lifecycle)?;
        let Some(gate) = gate.as_mut() else {
            return Ok(None);
        };
        if child.try_wait().map_err(terminal_error)?.is_some() {
            gate.revoke();
            return Ok(None);
        }
        Ok(gate.fence_selection())
    }

    /// Holds `text` for this session's next tool batch (ADR 0305).
    /// # Errors
    /// Returns an error when the lock is poisoned.
    pub fn hold_turn_context(
        &self,
        hold_id: &str,
        text: &str,
    ) -> Result<Result<(), crate::TurnContextRefusal>, SessionRegistryError> {
        Ok(lock(&self.turn_context)?.hold(hold_id, text))
    }

    /// Hands what is held to the hook of this incarnation, once. `None` when
    /// the capability does not authenticate, the provider has exited, or
    /// nothing is held.
    /// # Errors
    /// Returns lock or process-status errors without exposing the capability.
    pub fn take_turn_context(
        &self,
        capability: &[u8; 32],
    ) -> Result<Option<String>, SessionRegistryError> {
        let mut child = lock(&self.child)?;
        let mut gate = lock(&self.provider_lifecycle)?;
        let Some(gate) = gate.as_mut() else {
            return Ok(None);
        };
        if !gate.authenticates(self.id, capability) {
            tracing::warn!(session_id = %self.id, "held text refused: capability did not authenticate");
            return Ok(None);
        }
        if child.try_wait().map_err(terminal_error)?.is_some() {
            gate.revoke();
            return Ok(None);
        }
        Ok(lock(&self.turn_context)?.take(unix_seconds()))
    }

    /// How the hold `hold_id` stands; ends it unless it is still held and
    /// `withdraw` is false (ADR 0305).
    /// # Errors
    /// Returns an error when the lock is poisoned.
    pub fn settle_turn_context(
        &self,
        hold_id: &str,
        withdraw: bool,
    ) -> Result<crate::TurnContextSettlement, SessionRegistryError> {
        Ok(lock(&self.turn_context)?.settle(hold_id, withdraw))
    }

    /// The latest turn report Claude's hooks delivered, if any.
    /// # Errors
    /// Returns an error when the turn lock is poisoned.
    pub fn provider_turn(&self) -> Result<Option<crate::ProviderTurn>, SessionRegistryError> {
        Ok(lock(&self.provider_turn)?.clone())
    }

    /// Applies one turn observation from the live provider process only.
    ///
    /// The capability proves the hook came from this incarnation. The
    /// conversation must be the current one whenever the startup gate has
    /// selected one; a turn reported before startup evidence landed is still
    /// accepted, because what it changes is how the worker reads, not which
    /// conversation the worker is bound to.
    /// # Errors
    /// Returns lock or process-status errors without exposing the capability.
    pub fn observe_provider_turn(
        &self,
        capability: &[u8; 32],
        observation: &crate::ProviderTurnObservation,
    ) -> Result<bool, SessionRegistryError> {
        let mut child = lock(&self.child)?;
        let mut gate = lock(&self.provider_lifecycle)?;
        let Some(gate) = gate.as_mut() else {
            return Ok(false);
        };
        if !gate.authenticates(self.id, capability) {
            tracing::warn!(session_id = %self.id, "turn report refused: capability did not authenticate");
            return Ok(false);
        }
        if child.try_wait().map_err(terminal_error)?.is_some() {
            gate.revoke();
            return Ok(false);
        }
        if gate.selection().is_some() && !gate.is_current_conversation(observation.conversation) {
            tracing::warn!(session_id = %self.id, "turn report refused: it belongs to another conversation");
            return Ok(false);
        }
        let mut turn = lock(&self.provider_turn)?;
        // A plan reading never starts a turn report: a report's presence is
        // what makes the API trust the hooks over the screen. Claude has no
        // reading before an API response, so a prompt has been taken by then
        // and the report exists (ADR 0238).
        if matches!(observation.event, crate::ProviderTurnEvent::PlanUsage(_)) && turn.is_none() {
            return Ok(true);
        }
        turn.get_or_insert_with(crate::ProviderTurn::default)
            .apply(&observation.event);
        if let Some(lost) = lock(&self.turn_ledger)?.observe(
            &observation.event,
            observation.prompt.as_deref(),
            observation.scheduled,
        ) {
            warn!(
                session_id = %self.id,
                case = lost.case,
                reported = lost.reported.as_deref(),
                open = lost.open.as_deref(),
                last_closed = lost.last_closed.as_deref(),
                queued = lost.queued,
                "the engine lost count of this session's turns, so it will not stop it unattended until the session ends"
            );
        }
        Ok(true)
    }

    /// Arms an interactive-resume boundary only for this still-live process.
    /// # Errors
    /// Returns lock or process-status errors without exposing capability data.
    pub fn observe_resume_end(
        &self,
        capability: &[u8; 32],
        previous: swarm_engine_types::ProviderConversationId,
    ) -> Result<bool, SessionRegistryError> {
        let mut child = lock(&self.child)?;
        let mut gate = lock(&self.provider_lifecycle)?;
        let Some(gate) = gate.as_mut() else {
            return Ok(false);
        };
        if child.try_wait().map_err(terminal_error)?.is_some() {
            gate.revoke();
            return Ok(false);
        }
        Ok(gate.begin_resume(self.id, capability, previous))
    }

    /// Accepts startup evidence only while the bound provider process is live.
    ///
    /// # Errors
    /// Returns lock or process-status errors, without exposing the capability.
    pub fn observe_provider_start(
        &self,
        capability: &[u8; 32],
        observation: crate::ProviderSessionStartObservation,
    ) -> Result<crate::ProviderLifecycleAcceptance, SessionRegistryError> {
        let mut child = lock(&self.child)?;
        let mut gate = lock(&self.provider_lifecycle)?;
        let Some(gate) = gate.as_mut() else {
            return Ok(crate::ProviderLifecycleAcceptance::Denied);
        };
        if child.try_wait().map_err(terminal_error)?.is_some() {
            gate.revoke();
            return Ok(crate::ProviderLifecycleAcceptance::Denied);
        }
        let acceptance = gate.observe(self.id, capability, observation);
        if matches!(
            acceptance,
            crate::ProviderLifecycleAcceptance::Accepted
                | crate::ProviderLifecycleAcceptance::Duplicate
                | crate::ProviderLifecycleAcceptance::ConversationChanged
        ) {
            lock(&self.startup_failure)?.disarm();
        }
        Ok(acceptance)
    }

    /// Writes input directly to the PTY master.
    ///
    /// # Errors
    ///
    /// Returns an error when the session lock is poisoned or the PTY rejects
    /// the write.
    pub fn write_input(&self, bytes: &[u8]) -> Result<(), SessionRegistryError> {
        self.control
            .legacy(false, || self.write_input_unchecked(bytes))
            .map_err(input_error)
    }

    fn write_input_unchecked(&self, bytes: &[u8]) -> Result<(), SessionRegistryError> {
        use crate::session_input::{InputRefusal, Written};
        let input = lock(&self.input.guard)?;
        if self.stop_pending_release.load(Ordering::Acquire) {
            return Err(SessionRegistryError::Terminal(
                "session is stopped pending context release".into(),
            ));
        }
        // Refuse before counting anything: input refused here wrote nothing.
        if input.busy() {
            return Err(SessionRegistryError::InputPending);
        }
        // Disarm and count before attempting bytes: a failed write may have
        // been partial.
        lock(&self.startup_failure)?.disarm();
        lock(&self.turn_ledger)?.observe_write(bytes);
        match input.write(bytes) {
            Ok(Written::Whole) => Ok(()),
            // ⚠️ ACKNOWLEDGED, NOT YET IN THE TERMINAL. The writer finishes it
            // whole, in order, when the program reads again, so the bytes are
            // committed. Saying otherwise would have a caller send them twice.
            Ok(Written::Finishing) => {
                warn!(
                    session_id = %self.id,
                    byte_count = bytes.len(),
                    "terminal is not reading its input; the session's writer will finish this write when it does"
                );
                Ok(())
            }
            Err(InputRefusal::Pending) => Err(SessionRegistryError::InputPending),
            Err(InputRefusal::Closed) => Err(SessionRegistryError::Terminal(
                "the session's terminal writer has ended".into(),
            )),
            Err(InputRefusal::Failed(error)) => Err(terminal_error(error)),
        }
    }

    /// Whether stopping this session now can lose nothing (ADR 0156).
    ///
    /// Called by maintenance admission while it holds this session's control
    /// guard, so no input can land between this answer and the stop. Each
    /// check can only refuse: none of them can make another one pass.
    fn maintenance_settled(&self) -> Result<(), crate::MaintenanceRefusal> {
        use crate::{MaintenanceRefusal, ProviderTurnPhase};
        let poisoned = |_| MaintenanceRefusal::LockPoisoned;
        if self.provider != Some(ProviderKind::ClaudeCode) {
            return Err(MaintenanceRefusal::NotClaude);
        }
        // Startup evidence proves Swarm's hooks run in this process. Without
        // it, no turn report arriving proves nothing.
        if lock(&self.provider_lifecycle)
            .map_err(poisoned)?
            .as_ref()
            .and_then(crate::ProviderLifecycleGate::selection)
            .is_none()
        {
            return Err(MaintenanceRefusal::ProviderEvidenceUnavailable);
        }
        if let Some(turn) = lock(&self.provider_turn).map_err(poisoned)?.as_ref() {
            match turn.phase {
                ProviderTurnPhase::Working => return Err(MaintenanceRefusal::TurnInProgress),
                ProviderTurnPhase::Failed => return Err(MaintenanceRefusal::TurnFailed),
                ProviderTurnPhase::Ended => {}
            }
            if turn.waiting.is_some() || turn.denial.is_some() {
                return Err(MaintenanceRefusal::WaitingOnOperator);
            }
        }
        lock(&self.turn_ledger).map_err(poisoned)?.settled()?;
        // A Stop hook that continues the turn sends nothing first; Claude's
        // working footer stays up until every Stop hook has returned.
        let snapshot = lock(&self.terminal_state).map_err(poisoned)?.snapshot();
        match classify_provider_activity(ProviderKind::ClaudeCode, &snapshot) {
            ProviderActivity::Resting => Ok(()),
            ProviderActivity::AwaitingOperator => Err(MaintenanceRefusal::WaitingOnOperator),
            ProviderActivity::Active | ProviderActivity::Unknown => {
                Err(MaintenanceRefusal::ScreenNotResting)
            }
        }
    }

    /// Commits a new non-zero terminal size.
    ///
    /// # Errors
    ///
    /// Returns an error for a zero dimension, poisoned lock, or PTY failure.
    pub fn resize(&self, size: TerminalSize) -> Result<(), SessionRegistryError> {
        self.control
            .legacy(false, || self.resize_unchecked(size))
            .map_err(control_error)
    }

    fn resize_unchecked(&self, size: TerminalSize) -> Result<(), SessionRegistryError> {
        size.validate()?;
        let mut terminal_state = lock(&self.terminal_state)?;
        if terminal_state.size() == size {
            return Ok(());
        }
        lock(&self.master)?
            .resize(size.as_pty_size())
            .map_err(terminal_error)?;
        let canonical_resized = terminal_state.resize(size);
        debug_assert!(canonical_resized);
        if let Some(history) = &self.history {
            let snapshot = terminal_state.snapshot();
            if let Err(error) = history.append_checkpoint(self.id, &snapshot) {
                warn!(session_id = %self.id, %error, "terminal history resize checkpoint failed");
            }
        }
        drop(terminal_state);
        self.output_state.send_replace(true);
        Ok(())
    }

    /// Current engine-owned control revision and live owner. Reading never renews.
    ///
    /// # Errors
    /// Fails closed if the session control lock is poisoned.
    pub fn control_status(
        &self,
    ) -> Result<(u64, Option<TerminalControlGrant>), SessionRegistryError> {
        self.control.status().map_err(control_error)
    }

    /// A wire-safe snapshot with remaining duration instead of a private epoch.
    ///
    /// # Errors
    /// Fails closed on a poisoned control lock.
    pub fn control_wire_status(
        &self,
    ) -> Result<crate::TerminalControlStatus, SessionRegistryError> {
        let (generation, owner, now) = self.control.snapshot().map_err(control_error)?;
        Ok(crate::TerminalControlStatus {
            generation,
            owner: owner.map(|grant| grant.identity),
            lease_remaining_ms: owner.map_or(0, |grant| grant.expires_at_ms.saturating_sub(now)),
        })
    }

    /// Acquires an unowned view, or explicitly takes over the observed revision.
    /// Geometry and ownership commit under one session guard; no input is sent.
    ///
    /// # Errors
    /// Refuses competing/stale ownership, invalid geometry, or PTY failure.
    pub fn claim_control(
        &self,
        identity: TerminalControlIdentity,
        observed_generation: Option<u64>,
        size: TerminalSize,
    ) -> Result<TerminalControlGrant, SessionRegistryError> {
        let grant = self
            .control
            .claim(identity, observed_generation, || {
                self.resize_unchecked(size)
            })
            .map_err(control_error)?;
        self.control_changes.send_replace(());
        Ok(grant)
    }

    /// Renews a confirmed foreground view, without changing geometry or input.
    ///
    /// # Errors
    /// Refuses missing, stale, or expired control.
    pub fn renew_control(
        &self,
        identity: TerminalControlIdentity,
        generation: u64,
    ) -> Result<TerminalControlGrant, SessionRegistryError> {
        self.control
            .renew(identity, generation)
            .map_err(control_error)
    }

    /// Releases only this exact live owner; disconnect must not call this.
    ///
    /// # Errors
    /// Refuses missing, stale, or expired control.
    pub fn release_control(
        &self,
        identity: TerminalControlIdentity,
        generation: u64,
    ) -> Result<(), SessionRegistryError> {
        self.control
            .release(identity, generation)
            .map_err(control_error)?;
        self.control_changes.send_replace(());
        Ok(())
    }

    /// Changes geometry only while this exact view still owns the generation.
    ///
    /// # Errors
    /// Refuses stale control, invalid dimensions, poisoned locks, or PTY failure.
    pub fn resize_controlled(
        &self,
        identity: TerminalControlIdentity,
        generation: u64,
        size: TerminalSize,
    ) -> Result<(), SessionRegistryError> {
        self.control
            .resize(identity, generation, || self.resize_unchecked(size))
            .map_err(control_error)
    }

    fn write_controlled(
        &self,
        identity: TerminalControlIdentity,
        generation: u64,
        bytes: &[u8],
    ) -> Result<(), SessionRegistryError> {
        self.control
            .input(identity, generation, || self.write_input_unchecked(bytes))
            .map_err(input_error)
    }

    /// Writes input under takeover authority the registry has already checked.
    fn write_takeover_input(&self, bytes: &[u8]) -> Result<(), SessionRegistryError> {
        self.control
            .takeover(|| self.write_input_unchecked(bytes))
            .map_err(input_error)
    }

    fn write_coordination(&self, bytes: &[u8]) -> Result<(), SessionRegistryError> {
        self.control
            .legacy(true, || self.write_input_unchecked(bytes))
            .map_err(input_error)
    }

    /// Returns retained deltas or a deterministic snapshot requirement.
    ///
    /// # Errors
    ///
    /// Returns an error if the bounded journal lock was poisoned.
    pub fn resume_after(&self, sequence: Option<u64>) -> Result<Resume, SessionRegistryError> {
        Ok(lock(&self.terminal_state)?.resume_after(sequence))
    }

    /// Waits until output advances or the PTY reader closes, then returns a
    /// bounded resume result. Subscribing before the initial read prevents a
    /// notification race between checking the journal and sleeping.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal lock is poisoned or the notification
    /// channel closes unexpectedly.
    pub async fn wait_after(
        &self,
        sequence: Option<u64>,
    ) -> Result<(Resume, bool), SessionRegistryError> {
        let mut changes = self.output_state.subscribe();
        loop {
            let reader_running = *changes.borrow_and_update();
            let resume = self.resume_after(sequence)?;
            if resume_has_output(&resume) || !reader_running {
                return Ok((resume, reader_running));
            }
            changes.changed().await.map_err(|_| {
                SessionRegistryError::Terminal("terminal output notifier closed".into())
            })?;
        }
    }

    /// Waits for bytes, a control transition, process exit, or lease expiry.
    /// Subscription precedes observation; no periodic poll establishes truth.
    ///
    /// # Errors
    /// Fails if terminal/control state or an owned notification channel fails.
    pub async fn wait_controlled_after(
        &self,
        sequence: Option<u64>,
        after_control: crate::TerminalControlCursor,
    ) -> Result<(Resume, bool, crate::TerminalControlStatus), SessionRegistryError> {
        let mut output = self.output_state.subscribe();
        let mut controls = self.control_changes.subscribe();
        loop {
            let running = *output.borrow_and_update();
            drop(controls.borrow_and_update());
            let control = self.control_wire_status()?;
            let resume = self.resume_after(sequence)?;
            if control.cursor() != after_control || resume_has_output(&resume) || !running {
                return Ok((resume, running, control));
            }
            if control.owner.is_some() {
                // This is the authoritative lease deadline, not a guessed delay.
                // Renewal may extend it; waking at the previous deadline simply
                // rechecks state without revoking or publishing a false expiry.
                tokio::select! {
                    result = output.changed() => result.map_err(terminal_error)?,
                    result = controls.changed() => result.map_err(terminal_error)?,
                    () = tokio::time::sleep(Duration::from_millis(control.lease_remaining_ms)) => {},
                }
            } else {
                tokio::select! {
                    result = output.changed() => result.map_err(terminal_error)?,
                    result = controls.changed() => result.map_err(terminal_error)?,
                }
            }
        }
    }

    /// Checks process state without blocking.
    ///
    /// # Errors
    ///
    /// Returns an error if the process lock is poisoned or the OS query fails.
    pub fn is_running(&self) -> Result<bool, SessionRegistryError> {
        Ok(lock(&self.child)?
            .try_wait()
            .map_err(terminal_error)?
            .is_none())
    }

    /// Reports whether the provider is still running, recording the
    /// running → exited transition exactly once.
    ///
    /// This is the only place a provider death is written down. Call it from
    /// the periodic poll. `is_running` stays a silent query for the call sites
    /// that ask mid-operation, where narrating an exit they are about to
    /// handle would be noise.
    ///
    /// # Errors
    ///
    /// Returns an error if the child process lock is poisoned or the wait
    /// fails.
    pub fn running_reporting_exit(&self) -> Result<bool, SessionRegistryError> {
        let Some(exit) = lock(&self.child)?.try_wait().map_err(terminal_error)? else {
            return Ok(true);
        };
        if !self.exit_reported.swap(true, Ordering::AcqRel) {
            warn!(
                session_id = %self.id,
                exit_code = exit.exit_code(),
                signal = exit.signal().unwrap_or("none"),
                "provider process exited"
            );
        }
        Ok(false)
    }

    /// Samples the provider process tree owned by this terminal session.
    ///
    /// # Errors
    ///
    /// Returns an error if the child process lock is poisoned.
    pub fn resource_sample(
        &self,
    ) -> Result<Option<crate::ProcessResourceSample>, SessionRegistryError> {
        let process_id = lock(&self.child)?.process_id();
        Ok(process_id.map(crate::sample_process_tree))
    }

    /// Wall-clock second of the most recent output this terminal produced.
    #[must_use]
    pub fn last_output_at(&self) -> i64 {
        self.last_output_at.load(Ordering::Acquire)
    }

    /// Stops execution but retains final evidence until its owner acknowledges it.
    /// # Errors
    /// Returns the same process/lock failures as stop; failed stops are not ready.
    pub fn stop_retained(&self) -> Result<(), SessionRegistryError> {
        self.stop()?;
        self.stop_pending_release.store(true, Ordering::Release);
        Ok(())
    }

    /// Revokes lifecycle admission and terminates the child if it still runs.
    /// # Errors
    /// Returns process or poisoned-lock failures.
    pub fn stop(&self) -> Result<(), SessionRegistryError> {
        self.control
            .stop(|| self.stop_unchecked())
            .map_err(control_error)?;
        self.control_changes.send_replace(());
        Ok(())
    }

    fn stop_unchecked(&self) -> Result<(), SessionRegistryError> {
        let mut child = lock(&self.child)?;
        // An exit we asked for is not news. Spend the report here so the poll
        // stays quiet for every deliberate stop, and the one line it does write
        // always means a provider died without being told to.
        self.exit_reported.store(true, Ordering::Release);
        lock(&self.startup_failure)?.disarm();
        if let Some(gate) = lock(&self.provider_lifecycle)?.as_mut() {
            gate.revoke();
        }
        if child.try_wait().map_err(terminal_error)?.is_none() {
            child.kill().map_err(terminal_error)?;
        }
        drop(child);
        // A write the program had not read would otherwise wait forever: the
        // kernel does not wake it when the program dies (ADR 0215).
        self.input.release.release();
        Ok(())
    }

    #[must_use]
    pub fn reader_running(&self) -> bool {
        self.reader_running.load(Ordering::Acquire)
    }
}

fn configure_terminal_environment(command: &mut CommandBuilder, executable: &std::path::Path) {
    // Match the browser's xterm contract even when the host service has no TERM.
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("FORCE_COLOR", "3");
    command.env("CLICOLOR_FORCE", "1");
    command.env_remove("NO_COLOR");
    // Keep Claude in the main buffer so bounded scrollback remains available.
    if is_claude_executable(executable) {
        command.env("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN", "1");
    }
}

fn is_claude_executable(executable: &std::path::Path) -> bool {
    executable
        .file_name()
        .is_some_and(|name| name == "claude" || name == "claude.exe")
}

/// `fork` is the conversation a Claude process is launched to fork into. Its
/// startup reports that fork, so the gate is told the id before the process
/// exists (ADR 0160).
fn configure_provider_lifecycle(
    session: WorkerSessionId,
    provider: Option<ProviderKind>,
    fork: Option<swarm_engine_types::ProviderConversationId>,
    command: &mut CommandBuilder,
) -> Result<Option<crate::ProviderLifecycleGate>, SessionRegistryError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    command.env_remove("SWARM_PROVIDER_SESSION");
    command.env_remove("SWARM_PROVIDER_START_CAPABILITY");
    if provider != Some(ProviderKind::ClaudeCode) {
        return Ok(None);
    }
    let mut secret = [0_u8; 32];
    getrandom::fill(&mut secret).map_err(|_| {
        SessionRegistryError::Terminal("provider startup entropy unavailable".into())
    })?;
    let encoded: String = secret
        .iter()
        .flat_map(|byte| {
            [
                char::from(HEX[usize::from(byte >> 4)]),
                char::from(HEX[usize::from(byte & 15)]),
            ]
        })
        .collect();
    command.env("SWARM_PROVIDER_SESSION", session.to_string());
    command.env("SWARM_PROVIDER_START_CAPABILITY", encoded);
    let gate = crate::ProviderLifecycleGate::new(session, secret);
    Ok(Some(match fork {
        Some(into) => gate.expecting_fork(into),
        None => gate,
    }))
}

fn resume_has_output(resume: &Resume) -> bool {
    match resume {
        Resume::Deltas { frames } => !frames.is_empty(),
        Resume::Snapshot { .. } => true,
    }
}

impl Drop for ProcessTerminalSession {
    fn drop(&mut self) {
        if let Ok(child) = self.child.get_mut()
            && child.try_wait().ok().flatten().is_none()
        {
            let _ = child.kill();
        }
        if let Ok(reader_thread) = self.reader_thread.get_mut()
            && let Some(reader_thread) = reader_thread.take()
        {
            // Destructors must not wait indefinitely on an OS reader. The
            // journal stays bounded while this detached reader observes PTY
            // closure after the child is killed.
            drop(reader_thread);
        }
    }
}

#[derive(Debug)]
pub struct SessionRegistry {
    sessions: Mutex<HashMap<WorkerSessionId, Arc<ProcessTerminalSession>>>,
    takeovers: Mutex<HashMap<WorkerSessionId, TerminalTakeoverLease>>,
    limits: JournalLimits,
    max_sessions: usize,
    allowed_roots: Vec<PathBuf>,
    history: Option<Arc<HistoryStore>>,
    write_audit: Mutex<VecDeque<TerminalWriteAuditEntry>>,
    next_write_audit_sequence: Mutex<u64>,
    native_interviews: Mutex<crate::native_interview_capture::NativeInterviewCapture>,
    draining: AtomicBool,
}

impl SessionRegistry {
    /// Creates a registry and resolves every configured workspace root.
    ///
    /// # Errors
    ///
    /// Returns an error when any allowed root cannot be canonicalized.
    pub fn new(
        limits: JournalLimits,
        max_sessions: usize,
        allowed_roots: impl IntoIterator<Item = PathBuf>,
    ) -> Result<Self, SessionRegistryError> {
        Self::new_with_history(limits, max_sessions, allowed_roots, None)
    }

    /// Creates a registry with optional host-owned durable history.
    ///
    /// # Errors
    ///
    /// Returns an error when any allowed root cannot be canonicalized.
    pub fn new_with_history(
        limits: JournalLimits,
        max_sessions: usize,
        allowed_roots: impl IntoIterator<Item = PathBuf>,
        history: Option<Arc<HistoryStore>>,
    ) -> Result<Self, SessionRegistryError> {
        let allowed_roots = allowed_roots
            .into_iter()
            .map(|root| {
                root.canonicalize()
                    .map_err(|_| SessionRegistryError::WorkspaceUnavailable(root))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            sessions: Mutex::new(HashMap::new()),
            takeovers: Mutex::new(HashMap::new()),
            limits,
            max_sessions,
            allowed_roots,
            history,
            write_audit: Mutex::new(VecDeque::new()),
            next_write_audit_sequence: Mutex::new(1),
            native_interviews: Mutex::new(
                crate::native_interview_capture::NativeInterviewCapture::default(),
            ),
            draining: AtomicBool::new(false),
        })
    }

    /// Spawns a validated provider command and registers its immutable session.
    ///
    /// # Errors
    ///
    /// Returns an error for a disallowed workspace, capacity exhaustion, lock
    /// poisoning, or PTY/process failure.
    pub fn spawn(
        &self,
        command: &ProviderCommand,
        size: TerminalSize,
    ) -> Result<Arc<ProcessTerminalSession>, SessionRegistryError> {
        self.spawn_with_root_override(command, size, false)
    }

    /// Spawns a session and RECORDS which provider it is, so the host can later
    /// say whether that session is mid-turn.
    ///
    /// The host knows this from the request variant it handled — `StartClaude`,
    /// `StartCodex`, `StartAlphaProvider` — so nothing here infers a provider
    /// from an executable name. `None` is for a shell, which has no agent and
    /// is excluded from classification by design.
    ///
    /// # Errors
    ///
    /// As [`SessionRegistry::spawn_with_root_override`].
    pub fn spawn_provider_session(
        &self,
        command: &ProviderCommand,
        size: TerminalSize,
        allow_outside_roots: bool,
        provider: Option<ProviderKind>,
    ) -> Result<Arc<ProcessTerminalSession>, SessionRegistryError> {
        self.spawn_inner(command, size, allow_outside_roots, provider)
    }

    /// Spawns a command with an explicit trusted-caller exception to configured roots.
    ///
    /// # Errors
    ///
    /// Returns an error when the workspace is unavailable or unsafe, the
    /// registry cannot accept a session, or the PTY process cannot be started.
    pub fn spawn_with_root_override(
        &self,
        command: &ProviderCommand,
        size: TerminalSize,
        allow_outside_roots: bool,
    ) -> Result<Arc<ProcessTerminalSession>, SessionRegistryError> {
        self.spawn_inner(command, size, allow_outside_roots, None)
    }

    /// Creates the final fresh attempt only from positive native-Continue
    /// failure. Duplicate requests return the same immutable successor, even
    /// while draining. A removed successor is never silently recreated.
    /// # Errors
    /// Refuses stale/disarmed attempts, drain/capacity, invalid roots and spawn
    /// failures. The API must separately validate and persist its worker binding.
    pub fn recover_continuation(
        &self,
        previous: WorkerSessionId,
        attempt: ConversationRecoveryAttempt,
    ) -> Result<WorkerSessionId, SessionRegistryError> {
        let mut sessions = lock(&self.sessions)?;
        let session = sessions
            .get(&previous)
            .cloned()
            .ok_or(SessionRegistryError::SessionNotFound)?;
        if session.recovery_attempt() != Some(attempt) {
            return Err(SessionRegistryError::RecoveryRefused(
                RecoveryRefusal::AttemptMismatch,
            ));
        }
        if session.recovery_launch_failed() {
            return Err(SessionRegistryError::RecoveryLaunchFailed);
        }
        if let Some(successor) = session.recovery_successor() {
            return sessions
                .contains_key(&successor)
                .then_some(successor)
                .ok_or(SessionRegistryError::RecoverySuccessorUnavailable);
        }
        let launch =
            session
                .continuation_launch
                .get()
                .ok_or(SessionRegistryError::RecoveryRefused(
                    RecoveryRefusal::NoRetainedLaunch,
                ))?;
        if self.draining.load(Ordering::Acquire) {
            return Err(SessionRegistryError::HostDraining);
        }
        if sessions.len() >= self.max_sessions {
            return Err(SessionRegistryError::SessionLimitReached {
                limit: self.max_sessions,
            });
        }
        // Span the evidence check AND spawn. Input owns `input`; stop, callbacks
        // and manual fences own child. No one can disarm between check/effect.
        let _input = lock(&session.input.guard)?;
        let mut child = lock(&session.child)?;
        let capture = lock(&session.startup_failure)?;
        let exit = child.try_wait().map_err(terminal_error)?;
        // ⚠️ THE EXACT MESSAGE IS NO LONGER REQUIRED, and this is the fix for a
        // Hive whose Queen was stuck on 2026-09-22. The gate used to demand the
        // captured startup bytes be EXACTLY the provider's wording; a prefix, a
        // full stop, or a second line and it refused — leaving the ONLY route
        // out of a Continue start closed, permanently, because every restart
        // chooses the same branch again.
        //
        // ⚠️ NOTHING IS AT RISK ON THIS PATH, which is what makes that safe. A
        // continuation launch is only ever retained for a Continue start, and a
        // Continue start is one where Swarm holds NO conversation id at all.
        // The exactness was protecting a known conversation from being replaced
        // — and on this path there is no known conversation to protect.
        //
        // What still has to be true is structural rather than textual: the
        // provider never produced a usable terminal (the reader never ran) and
        // the process died. Any non-zero exit counts, because a Hive stuck
        // forever is worse than one fresh conversation, and the exact code a
        // provider chooses for this is not something Swarm should depend on.
        // `capture` remains for what it is actually good at: telling the
        // operator WHY, not deciding whether to recover.
        if let Some(refusal) = refuse_recovery(session.reader_running(), &capture, exit) {
            return Err(SessionRegistryError::RecoveryRefused(refusal));
        }
        let mut recovery = swarm_engine_types::ConversationRecovery::from_attempt(attempt).ok_or(
            SessionRegistryError::RecoveryRefused(RecoveryRefusal::LadderExhausted),
        )?;
        recovery.observe(
            attempt,
            swarm_engine_types::ConversationRecoveryEvidence::ContextUnavailable,
        );
        let swarm_engine_types::ConversationRecoveryState::Attempt { attempt: fresh } =
            recovery.state()
        else {
            return Err(SessionRegistryError::RecoveryRefused(
                RecoveryRefusal::LadderExhausted,
            ));
        };
        if !matches!(
            fresh.step,
            swarm_engine_types::ConversationRecoveryStep::Fresh
        ) {
            return Err(SessionRegistryError::RecoveryRefused(
                RecoveryRefusal::LadderExhausted,
            ));
        }
        self.validate_workspace(&launch.command, launch.allow_outside_roots)?;
        let successor = WorkerSessionId::new();
        let next = match ProcessTerminalSession::spawn_with_history(
            successor,
            &launch.command,
            self.limits,
            launch.size,
            self.history.as_ref().map(Arc::clone),
            Some(ProviderKind::ClaudeCode),
        ) {
            Ok(next) => Arc::new(next),
            Err(error) => {
                let _ = session
                    .recovery_successor
                    .set(ContinuationRecoveryOutcome::LaunchFailed);
                return Err(error);
            }
        };
        next.record_recovery_attempt(fresh);
        // Both cells are new and the registry mutex owns this transition.
        let _ = session
            .recovery_successor
            .set(ContinuationRecoveryOutcome::SessionCreated {
                session_id: successor,
            });
        sessions.insert(successor, next);
        Ok(successor)
    }

    fn validate_workspace(
        &self,
        command: &ProviderCommand,
        allow_outside_roots: bool,
    ) -> Result<(), SessionRegistryError> {
        let canonical_workspace = command.working_directory.canonicalize().map_err(|_| {
            SessionRegistryError::WorkspaceUnavailable(command.working_directory.clone())
        })?;
        if !allow_outside_roots
            && !self
                .allowed_roots
                .iter()
                .any(|root| canonical_workspace.starts_with(root))
        {
            return Err(SessionRegistryError::WorkspaceNotAllowed(
                canonical_workspace,
            ));
        }
        Ok(())
    }

    fn spawn_inner(
        &self,
        command: &ProviderCommand,
        size: TerminalSize,
        allow_outside_roots: bool,
        provider: Option<ProviderKind>,
    ) -> Result<Arc<ProcessTerminalSession>, SessionRegistryError> {
        self.validate_workspace(command, allow_outside_roots)?;

        // Held through process spawn and registration. A startup hook's get()
        // waits for insertion rather than observing an unregistered live child.
        let mut sessions = lock(&self.sessions)?;
        if self.draining.load(Ordering::Acquire) {
            return Err(SessionRegistryError::HostDraining);
        }
        if sessions.len() >= self.max_sessions {
            return Err(SessionRegistryError::SessionLimitReached {
                limit: self.max_sessions,
            });
        }
        let id = WorkerSessionId::new();
        let session = Arc::new(ProcessTerminalSession::spawn_with_history(
            id,
            command,
            self.limits,
            size,
            self.history.as_ref().map(Arc::clone),
            provider,
        )?);
        sessions.insert(id, Arc::clone(&session));
        Ok(session)
    }

    /// Counts live sessions that are mid-turn, and those that cannot be read.
    ///
    /// # Errors
    ///
    /// Returns an error when a lock is poisoned or a child cannot be polled.
    pub fn activity_census(&self) -> Result<SessionActivityCensus, SessionRegistryError> {
        self.observe_sessions(activity_census)
    }

    // Registry membership is sampled once. Slow per-session observations must not
    // hold the identity lock used by terminal attach/input lookup. These reads are
    // diagnostics, not an atomic maintenance admission or permission to stop.
    fn observe_sessions<T>(
        &self,
        observe: impl FnOnce(&[Arc<ProcessTerminalSession>]) -> Result<T, SessionRegistryError>,
    ) -> Result<T, SessionRegistryError> {
        let sessions = lock(&self.sessions)?.values().cloned().collect::<Vec<_>>();
        observe(&sessions)
    }

    /// Returns a session by immutable identity.
    ///
    /// # Errors
    ///
    /// Returns an error for a poisoned registry lock or unknown session.
    pub fn get(
        &self,
        id: WorkerSessionId,
    ) -> Result<Arc<ProcessTerminalSession>, SessionRegistryError> {
        lock(&self.sessions)?
            .get(&id)
            .cloned()
            .ok_or(SessionRegistryError::SessionNotFound)
    }

    /// Stops and removes an explicitly identified session.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown session or stop failure.
    pub fn stop(&self, id: WorkerSessionId) -> Result<(), SessionRegistryError> {
        let session = lock(&self.sessions)?
            .remove(&id)
            .ok_or(SessionRegistryError::SessionNotFound)?;
        lock(&self.takeovers)?.remove(&id);
        let result = session.stop();
        if let Ok(mut capture) = self.native_interviews.lock() {
            capture.invalidate_pending(id);
        }
        result
    }

    /// Installs or idempotently confirms one exact, unexpired takeover lease.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown session, expired lease, or conflicting
    /// authority. A later revision of the same lease may replace an older one.
    pub fn install_takeover(
        &self,
        session_id: WorkerSessionId,
        lease: TerminalTakeoverLease,
    ) -> Result<(), SessionRegistryError> {
        if lease.revision == 0 || lease.expires_at <= unix_timestamp() {
            return Err(SessionRegistryError::TakeoverDenied);
        }
        let session = self.get(session_id)?;
        // Ordered against this session's writes, which check takeovers before
        // writing and do not hold the registry's takeover lock while they do.
        let _ordered = lock(&session.input.order)?;
        let mut takeovers = lock(&self.takeovers)?;
        if session.control_status()?.1.is_some() {
            return Err(SessionRegistryError::TakeoverConflict);
        }
        if let Some(current) = takeovers.get(&session_id).copied()
            && current.expires_at > unix_timestamp()
            && (current.lease_id != lease.lease_id || current.revision > lease.revision)
        {
            return Err(SessionRegistryError::TakeoverConflict);
        }
        takeovers.insert(session_id, lease);
        Ok(())
    }

    /// Writes only when the exact active takeover authority is installed.
    ///
    /// # Errors
    ///
    /// Returns an error for stale, conflicting, expired, or missing authority.
    pub fn write_takeover(
        &self,
        session_id: WorkerSessionId,
        lease_id: FederationStewardTakeoverLeaseId,
        revision: u64,
        bytes: &[u8],
    ) -> Result<(), SessionRegistryError> {
        self.audit_write(
            session_id,
            TerminalWriteProvenance::steward(lease_id, bytes),
            false,
            bytes,
            || {
                self.require_takeover(session_id, lease_id, revision)?;
                self.get(session_id)?.write_takeover_input(bytes)
            },
        )
    }

    /// Atomically removes exact remote authority before accepting local input.
    /// Local reclaim therefore wins even if Keeper has not yet observed it.
    ///
    /// # Errors
    ///
    /// Returns an error for stale authority or terminal write failure.
    pub fn reclaim_takeover_and_write(
        &self,
        session_id: WorkerSessionId,
        lease_id: FederationStewardTakeoverLeaseId,
        revision: u64,
        bytes: &[u8],
    ) -> Result<(), SessionRegistryError> {
        self.audit_write(
            session_id,
            TerminalWriteProvenance::operator(None, bytes),
            false,
            bytes,
            || {
                self.require_takeover(session_id, lease_id, revision)?;
                lock(&self.takeovers)?.remove(&session_id);
                self.get(session_id)?.write_input(bytes)
            },
        )
    }

    /// Ends one lease's authority without writing terminal input, whatever
    /// revision of it is installed.
    ///
    /// ⚠️ NOT FENCED BY REVISION, AS ADR 0036 REQUIRES OF ENDING CONTROL. A
    /// renewal moves the lease's revision everywhere except here, where it moves
    /// only when the held Hive reinstalls. A fenced release named the newer
    /// revision, this held the older one, and the release was refused — so on
    /// 2026-10-03, after a Keeper handed back, the operator at the held Hive
    /// could not type or resume until the lease ran out. Ending a lease grants
    /// nothing, so its id is enough; the revision is kept on the wire only so the
    /// protocol does not change.
    ///
    /// # Errors
    ///
    /// Returns an error when no authority for that lease is installed.
    pub fn release_takeover(
        &self,
        session_id: WorkerSessionId,
        lease_id: FederationStewardTakeoverLeaseId,
        _revision: u64,
    ) -> Result<(), SessionRegistryError> {
        let mut takeovers = lock(&self.takeovers)?;
        if takeovers
            .get(&session_id)
            .is_some_and(|installed| installed.lease_id == lease_id)
        {
            takeovers.remove(&session_id);
            return Ok(());
        }
        Err(SessionRegistryError::TakeoverDenied)
    }

    /// Writes ordinary local or automation input only when remote takeover is
    /// absent or expired. Reclaim must use the explicit atomic operation.
    ///
    /// # Errors
    ///
    /// Returns an error while an unexpired takeover owns the session.
    pub fn write_local(
        &self,
        session_id: WorkerSessionId,
        bytes: &[u8],
        provenance: TerminalWriteProvenance,
    ) -> Result<(), SessionRegistryError> {
        self.audit_write(session_id, provenance, false, bytes, || {
            let now = unix_timestamp();
            let mut takeovers = lock(&self.takeovers)?;
            if takeovers
                .get(&session_id)
                .is_some_and(|takeover| takeover.expires_at > now)
            {
                return Err(SessionRegistryError::TakeoverDenied);
            }
            takeovers.remove(&session_id);
            drop(takeovers);
            let session = self.get(session_id)?;
            if matches!(
                provenance.actor,
                crate::TerminalWriteActor::SwarmCoordination
            ) {
                session.write_coordination(bytes)
            } else {
                session.write_input(bytes)
            }
        })
    }

    /// Claims are routed through the registry so a remote takeover cannot appear
    /// between checking that boundary and committing local geometry/ownership.
    ///
    /// # Errors
    /// Refuses active remote authority, stale control, invalid size, or PTY failure.
    pub fn claim_control(
        &self,
        session_id: WorkerSessionId,
        identity: TerminalControlIdentity,
        observed_generation: Option<u64>,
        size: TerminalSize,
    ) -> Result<TerminalControlGrant, SessionRegistryError> {
        let mut takeovers = lock(&self.takeovers)?;
        if takeovers
            .get(&session_id)
            .is_some_and(|lease| lease.expires_at > unix_timestamp())
        {
            return Err(SessionRegistryError::TakeoverDenied);
        }
        takeovers.remove(&session_id);
        self.get(session_id)?
            .claim_control(identity, observed_generation, size)
    }

    /// Audited operator input whose generation is checked through the PTY write.
    ///
    /// # Errors
    /// Refuses active remote takeover, stale control, or terminal failure. A write
    /// failure may have accepted a prefix and must never be retried automatically.
    pub fn write_controlled(
        &self,
        session_id: WorkerSessionId,
        identity: TerminalControlIdentity,
        generation: u64,
        bytes: &[u8],
    ) -> Result<(), SessionRegistryError> {
        if bytes.is_empty() || bytes.len() > crate::MAX_CONTROL_INPUT_BYTES {
            return Err(SessionRegistryError::InvalidControlInput);
        }
        self.audit_write(
            session_id,
            TerminalWriteProvenance::operator(Some(identity.device), bytes),
            true,
            bytes,
            || {
                let mut takeovers = lock(&self.takeovers)?;
                if takeovers
                    .get(&session_id)
                    .is_some_and(|lease| lease.expires_at > unix_timestamp())
                {
                    return Err(SessionRegistryError::TakeoverDenied);
                }
                takeovers.remove(&session_id);
                // Remote authority cannot appear between this check and the
                // write: installing it takes this session's input order, which
                // audit_write holds until the write has ended. The registry's
                // takeover lock is not held across the write (ADR 0215).
                drop(takeovers);
                self.get(session_id)?
                    .write_controlled(identity, generation, bytes)
            },
        )
    }

    /// Returns the newest bounded, content-free terminal write records.
    ///
    /// # Errors
    ///
    /// Returns an error for a zero or oversized page or a poisoned audit lock.
    pub fn recent_write_audit(
        &self,
        limit: u16,
    ) -> Result<Vec<TerminalWriteAuditEntry>, SessionRegistryError> {
        if limit == 0 || limit > crate::MAX_WRITE_AUDIT_PAGE {
            return Err(SessionRegistryError::Terminal(format!(
                "terminal write audit limit must be between 1 and {}",
                crate::MAX_WRITE_AUDIT_PAGE
            )));
        }
        let now = unix_timestamp();
        let mut audit = lock(&self.write_audit)?;
        prune_write_audit(&mut audit, now);
        Ok(audit
            .iter()
            .rev()
            .take(usize::from(limit))
            .cloned()
            .collect())
    }

    fn audit_write(
        &self,
        session_id: WorkerSessionId,
        provenance: TerminalWriteProvenance,
        controlled: bool,
        bytes: &[u8],
        write: impl FnOnce() -> Result<(), SessionRegistryError>,
    ) -> Result<(), SessionRegistryError> {
        let now = unix_timestamp();
        // ⚠️ THIS SESSION'S ORDER ONLY. The registry-wide audit lock used to be
        // held across `write()`, which waited on the kernel, so one terminal
        // that stopped reading held up every write and hook report on the host
        // (ADR 0215). Each session's input order keeps its own writes, takeover
        // changes and hook reports in order; the audit lock is held only to
        // append. An unknown session writes nothing, so it needs no order.
        let session = self.get(session_id).ok();
        let _ordered = session
            .as_ref()
            .map(|session| lock(&session.input.order))
            .transpose()?;
        let result = write();
        let mut audit = lock(&self.write_audit)?;
        prune_write_audit(&mut audit, now);
        let mut sequence = lock(&self.next_write_audit_sequence)?;
        let entry = TerminalWriteAuditEntry {
            sequence: *sequence,
            session_id,
            actor: provenance.actor,
            input_kind: provenance.input_kind,
            byte_count: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
            result: if result.is_ok() {
                TerminalWriteResult::Acknowledged
            } else {
                TerminalWriteResult::Rejected
            },
            occurred_at: now,
        };
        // Capture failure must never report an already-written input as unsent.
        // A poisoned capture owner also refuses callbacks/reads, so skipped
        // provenance cannot later be promoted into evidence.
        if let Ok(mut capture) = self.native_interviews.lock() {
            capture.record_write(&entry, controlled);
        }
        audit.push_back(entry);
        *sequence = sequence.saturating_add(1);
        while audit.len() > MAX_WRITE_AUDIT_ENTRIES {
            audit.pop_front();
        }
        result
    }

    /// Accepts bounded native observations only from the live provider capability.
    /// Its ordering lock is shared with actual PTY effects, not inferred timestamps.
    /// # Errors
    /// Returns unavailable on registry/process/lock failures without source content.
    pub fn observe_native_interview(
        &self,
        session_id: WorkerSessionId,
        capability: &[u8; 32],
        payload: &[u8],
    ) -> Result<bool, SessionRegistryError> {
        if let Some(conversation) = crate::provider_interview::final_batch_conversation(payload) {
            let session = self.get(session_id)?;
            let _ordered = lock(&session.input.order)?;
            let mut child = lock(&session.child)?;
            let mut gate = lock(&session.provider_lifecycle)?;
            // ⚠️ EVERY REFUSAL SAYS WHICH GATE IT WAS. This function had six ways
            // to return false and none of them said anything, so an operator
            // answering in a terminal got "hook error ... provider startup
            // evidence unavailable" and nobody could tell which check refused.
            // That silence cost 2026-09-12 five failed proof attempts and a
            // worker restart: the failure was always visible as a refusal here
            // and never attributable to a cause.
            let Some(gate) = gate.as_mut() else {
                tracing::warn!(%session_id, "native interview refused: no provider lifecycle gate");
                return Ok(false);
            };
            if !gate.authenticates(session_id, capability) {
                tracing::warn!(%session_id, "native interview refused: capability did not authenticate");
                return Ok(false);
            }
            let mut capture = lock(&self.native_interviews)?;
            if child.try_wait().map_err(terminal_error)?.is_some() {
                gate.revoke();
                capture.invalidate_pending(session_id);
                tracing::warn!(%session_id, "native interview refused: provider process already exited");
                return Ok(false);
            }
            if !gate.is_current_conversation(conversation) {
                capture.invalidate_pending(session_id);
                tracing::warn!(%session_id, %conversation, "native interview refused: batch belongs to another conversation");
                return Ok(false);
            }
            let Some(selection) = gate.selection() else {
                tracing::warn!(%session_id, "native interview refused: gate holds no selection");
                return Ok(false);
            };
            let finalized = capture.finalize(session_id, selection.revision, payload);
            if !finalized {
                tracing::warn!(
                    %session_id,
                    revision = selection.revision,
                    "native interview not confirmed: no answer was pending, or the final batch did not match it and the answer was handed on unconfirmed"
                );
            }
            return Ok(finalized);
        }
        self.with_native_interview(
            session_id,
            capability,
            payload,
            |capture, revision, observation| {
                observation.phase == crate::NativeInterviewPhase::Completed
                    && capture.observe_at_revision(session_id, revision, observation)
            },
        )
    }

    /// Prepares a bounded ticket which must return to the helper before admission.
    /// # Errors
    /// Returns unavailable on process, registry or lock failures.
    pub fn prepare_native_interview(
        &self,
        session_id: WorkerSessionId,
        capability: &[u8; 32],
        payload: &[u8],
    ) -> Result<Option<swarm_engine_types::OperatorSubmissionId>, SessionRegistryError> {
        self.with_native_interview(
            session_id,
            capability,
            payload,
            |capture, revision, observation| capture.prepare(session_id, revision, observation),
        )
    }

    /// Admits only the exact preparation, with no input received in the gap.
    /// # Errors
    /// Returns unavailable on process, registry or lock failures.
    pub fn begin_native_interview(
        &self,
        session_id: WorkerSessionId,
        capability: &[u8; 32],
        ticket: swarm_engine_types::OperatorSubmissionId,
        payload: &[u8],
    ) -> Result<bool, SessionRegistryError> {
        self.with_native_interview(
            session_id,
            capability,
            payload,
            |capture, revision, observation| {
                capture.begin_prepared(session_id, revision, ticket, observation)
            },
        )
    }

    fn with_native_interview<T: Default>(
        &self,
        session_id: WorkerSessionId,
        capability: &[u8; 32],
        payload: &[u8],
        apply: impl FnOnce(
            &mut crate::native_interview_capture::NativeInterviewCapture,
            u64,
            crate::NativeInterviewObservation,
        ) -> T,
    ) -> Result<T, SessionRegistryError> {
        let observation = crate::read_claude_interview(payload);
        let session = self.get(session_id)?;
        let _ordered = lock(&session.input.order)?;
        let mut child = lock(&session.child)?;
        let mut gate = lock(&session.provider_lifecycle)?;
        // Same reasoning as observe_native_interview: a refusal that names no
        // cause is indistinguishable from the bug it produces.
        let Some(gate) = gate.as_mut() else {
            tracing::warn!(%session_id, "native interview refused: no provider lifecycle gate");
            return Ok(T::default());
        };
        if !gate.authenticates(session_id, capability) {
            tracing::warn!(%session_id, "native interview refused: capability did not authenticate");
            return Ok(T::default());
        }
        if child.try_wait().map_err(terminal_error)?.is_some() {
            gate.revoke();
            lock(&self.native_interviews)?.invalidate_pending(session_id);
            tracing::warn!(%session_id, "native interview refused: provider process already exited");
            return Ok(T::default());
        }
        let mut capture = lock(&self.native_interviews)?;
        let Some(observation) = observation else {
            capture.refuse_unreadable(session_id, payload);
            tracing::warn!(%session_id, "native interview refused: payload is not a readable Claude interview");
            return Ok(T::default());
        };
        if !gate.is_current_conversation(observation.conversation) {
            capture.invalidate_pending(session_id);
            tracing::warn!(%session_id, conversation = %observation.conversation, "native interview refused: observation belongs to another conversation");
            return Ok(T::default());
        }
        let Some(selection) = gate.selection() else {
            tracing::warn!(%session_id, "native interview refused: gate holds no selection");
            return Ok(T::default());
        };
        Ok(apply(&mut capture, selection.revision, observation))
    }

    /// Read-only private evidence survives API replacement until exact acknowledgement.
    /// # Errors
    /// A poisoned owner is unavailable, never an empty successful read.
    pub fn native_interview_evidence(
        &self,
    ) -> Result<Vec<crate::NativeInterviewEvidence>, SessionRegistryError> {
        Ok(lock(&self.native_interviews)?.retained())
    }

    /// Call only after durable admission or an explicitly recorded rejection.
    /// # Errors
    /// Returns an error if the evidence owner is unavailable.
    pub fn acknowledge_native_interview(
        &self,
        id: swarm_engine_types::OperatorSubmissionId,
    ) -> Result<(), SessionRegistryError> {
        lock(&self.native_interviews)?.acknowledge(id);
        Ok(())
    }

    fn require_takeover(
        &self,
        session_id: WorkerSessionId,
        lease_id: FederationStewardTakeoverLeaseId,
        revision: u64,
    ) -> Result<TerminalTakeoverLease, SessionRegistryError> {
        let now = unix_timestamp();
        let mut takeovers = lock(&self.takeovers)?;
        let Some(lease) = takeovers.get(&session_id).copied() else {
            return Err(SessionRegistryError::TakeoverDenied);
        };
        if lease.expires_at <= now {
            takeovers.remove(&session_id);
            return Err(SessionRegistryError::TakeoverDenied);
        }
        if lease.lease_id != lease_id || lease.revision != revision {
            return Err(SessionRegistryError::TakeoverDenied);
        }
        Ok(lease)
    }

    /// Returns the current bounded session count.
    ///
    /// # Errors
    ///
    /// Returns an error if the registry lock is poisoned.
    pub fn len(&self) -> Result<usize, SessionRegistryError> {
        Ok(lock(&self.sessions)?.len())
    }

    /// Returns whether the registry is empty.
    ///
    /// # Errors
    ///
    /// Returns an error if the registry lock is poisoned.
    pub fn is_empty(&self) -> Result<bool, SessionRegistryError> {
        Ok(self.len()? == 0)
    }

    /// Returns immutable identities and current process state.
    ///
    /// # Errors
    ///
    /// Returns an error for a poisoned registry or failed OS process query.
    pub fn session_states(&self) -> Result<Vec<(WorkerSessionId, bool)>, SessionRegistryError> {
        self.observe_sessions(|sessions| {
            sessions
                .iter()
                .map(|session| Ok((session.id(), session.is_running()?)))
                .collect()
        })
    }

    /// Returns immutable identities, process state, and content-free process-tree resources.
    ///
    /// # Errors
    ///
    /// Returns an error for a poisoned registry or failed OS process query.
    pub fn session_resource_states(
        &self,
    ) -> Result<Vec<SessionResourceState>, SessionRegistryError> {
        self.observe_sessions(|sessions| {
            let resources = crate::resources::ProcessResourceSnapshot::capture();
            sessions
                .iter()
                .map(|session| {
                    let process_id = lock(&session.child)?.process_id();
                    Ok(SessionResourceState {
                        session_id: session.id(),
                        running: session.running_reporting_exit()?,
                        stop_pending_release: session.stop_pending_release.load(Ordering::Acquire),
                        resources: process_id.map(|pid| resources.sample(pid)),
                        last_output_at: session.last_output_at(),
                        recovery_attempt: session.recovery_attempt(),
                        provider_start: session.provider_start()?,
                        provider_selection: session.provider_selection()?,
                        continuation_unavailable: session.continuation_unavailable()?,
                        continuation_recovery: session.recovery_successor.get().copied(),
                        provider_executable: process_id.and_then(crate::running_executable),
                        provider_tools_relay: process_id
                            .filter(|_| session.provider.is_some())
                            .and_then(|pid| resources.tools_relay_running(pid)),
                    })
                })
                .collect()
        })
    }

    /// Returns content-free durable-history diagnostics when history is
    /// enabled for this host.
    ///
    /// # Errors
    ///
    /// Returns an error if the history store lock is poisoned.
    pub fn history_diagnostics(&self) -> Result<Option<HistoryDiagnostics>, SessionRegistryError> {
        self.history
            .as_ref()
            .map(|history| history.diagnostics().map_err(SessionRegistryError::from))
            .transpose()
    }

    /// Lists durable terminal sessions when history is enabled.
    ///
    /// # Errors
    ///
    /// Returns an error if history is disabled or unavailable.
    pub fn history_sessions(&self) -> Result<Vec<HistorySessionSummary>, SessionRegistryError> {
        self.history
            .as_ref()
            .ok_or_else(|| SessionRegistryError::Terminal("terminal history is disabled".into()))?
            .sessions()
            .map_err(SessionRegistryError::from)
    }

    /// Reads a bounded durable-history page.
    ///
    /// # Errors
    ///
    /// Returns an error if history is disabled, the session is unknown, or
    /// the store is unavailable.
    pub fn history_page(
        &self,
        id: WorkerSessionId,
        cursor: Option<HistoryCursor>,
    ) -> Result<HistoryPage, SessionRegistryError> {
        self.history
            .as_ref()
            .ok_or_else(|| SessionRegistryError::Terminal("terminal history is disabled".into()))?
            .page(id, cursor)
            .map_err(SessionRegistryError::from)
    }

    /// Atomically prevents new sessions and returns the number of still-running
    /// sessions that must drain before host replacement.
    ///
    /// # Errors
    ///
    /// Returns an error for a poisoned registry or failed process query.
    pub fn begin_drain(&self) -> Result<usize, SessionRegistryError> {
        let sessions = lock(&self.sessions)?;
        self.draining.store(true, Ordering::Release);
        running_sessions(&sessions)
    }

    /// Stops only an atomically admitted complete running set. The trusted API
    /// must first durably record return obligations for these exact identities.
    /// Every session must be a Claude session whose turns, input, background
    /// work and screen all say it is resting (ADR 0156); anything else refuses
    /// the whole set before any stop.
    ///
    /// # Errors
    /// Registry poisoning or a failed process-status observation refuses the
    /// operation before any stop. A partial stop is returned explicitly.
    pub fn admit_maintenance(
        &self,
        return_sessions: &[WorkerSessionId],
    ) -> Result<crate::MaintenanceOutcome, SessionRegistryError> {
        use crate::{MaintenanceOutcome, MaintenanceRefusal};
        // Match local claim/input lock ordering: remote authority -> registry
        // -> per-session stop/control. Never wait behind a remote/local write.
        let takeovers = match self.takeovers.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                return Ok(MaintenanceOutcome::refused(
                    MaintenanceRefusal::InputOrStopInFlight,
                    None,
                ));
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Ok(MaintenanceOutcome::refused(
                    MaintenanceRefusal::LockPoisoned,
                    None,
                ));
            }
        };
        // Freeze membership and drain cancellation through the entire operation.
        // try_maintenance never waits behind an input effect needing the registry.
        let sessions = lock(&self.sessions)?;
        if !self.draining.load(Ordering::Acquire) {
            return Ok(MaintenanceOutcome::refused(
                MaintenanceRefusal::NotDraining,
                None,
            ));
        }
        if return_sessions.len() > self.max_sessions {
            return Ok(MaintenanceOutcome::refused(
                MaintenanceRefusal::ReturnSetMismatch,
                None,
            ));
        }
        let mut running = Vec::new();
        for session in sessions.values() {
            if session.is_running()? {
                running.push(session);
            }
        }
        running.sort_by_key(|session| session.id.to_string());
        let expected = return_sessions
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        if expected.len() != return_sessions.len()
            || expected.len() != running.len()
            || running
                .iter()
                .any(|session| !expected.contains(&session.id))
        {
            return Ok(MaintenanceOutcome::refused(
                MaintenanceRefusal::ReturnSetMismatch,
                None,
            ));
        }
        let controls = running
            .iter()
            .map(|session| (session.id, &session.control))
            .collect::<Vec<_>>();
        Ok(crate::maintenance::stop_set(
            &controls,
            // No caller-supplied "idle" boolean, provider name, Stop callback or
            // resting screen may manufacture a settled execution proof. Shells
            // also lack this proof: a shell prompt can own background jobs.
            |index| {
                if takeovers
                    .get(&running[index].id)
                    .is_some_and(|lease| lease.expires_at > unix_timestamp())
                {
                    Err(MaintenanceRefusal::InteractiveOwner)
                } else {
                    running[index].maintenance_settled()
                }
            },
            |index| {
                let session = running[index];
                session.stop_unchecked()?;
                session.stop_pending_release.store(true, Ordering::Release);
                session.control_changes.send_replace(());
                Ok::<_, SessionRegistryError>(())
            },
        ))
    }

    /// Cancels a pending update drain and allows new sessions again.
    ///
    /// # Errors
    ///
    /// Returns an error if the registry lock is poisoned.
    pub fn cancel_drain(&self) -> Result<(), SessionRegistryError> {
        let _sessions = lock(&self.sessions)?;
        self.draining.store(false, Ordering::Release);
        Ok(())
    }

    /// Returns whether new session creation is currently disabled for update.
    #[must_use]
    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    /// Returns the number of live provider processes. Exited sessions retained
    /// for status or history do not block host replacement.
    ///
    /// # Errors
    ///
    /// Returns an error for a poisoned registry or failed process query.
    pub fn running_session_count(&self) -> Result<usize, SessionRegistryError> {
        let sessions = lock(&self.sessions)?;
        running_sessions(&sessions)
    }
}

fn unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

fn prune_write_audit(audit: &mut VecDeque<TerminalWriteAuditEntry>, now: i64) {
    let oldest = now.saturating_sub(WRITE_AUDIT_RETENTION_SECONDS);
    while audit
        .front()
        .is_some_and(|entry| entry.occurred_at < oldest)
    {
        audit.pop_front();
    }
}

/// How many live sessions are mid-turn, and how many cannot be read.
///
/// THE COUNT OF SESSIONS WAS NEVER THE QUESTION. Autostart guarantees sessions
/// exist, so `running_sessions` is a constant rather than a reading — which is
/// why the reconcile deferred forever on it. This answers the question that was
/// actually being asked: is anyone doing something losable.
///
/// Three outcomes rather than two, because "I cannot tell" is a real answer and
/// collapsing it into either of the others is what makes a safety check lie.
/// Shells are in neither count: they carry no agent, and classifying one would
/// invent a busy worker out of a person's prompt.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SessionActivityCensus {
    /// Active or awaiting an operator. Stopping one of these loses work.
    pub busy: usize,
    /// A provider whose screen this build cannot classify. Not safe to treat as
    /// idle, and not a reason to defer forever either.
    pub unreadable: usize,
}

fn activity_census(
    sessions: &[Arc<ProcessTerminalSession>],
) -> Result<SessionActivityCensus, SessionRegistryError> {
    let mut census = SessionActivityCensus::default();
    for session in sessions {
        if !session.is_running()? {
            continue;
        }
        let Some(provider) = session.provider else {
            continue;
        };
        let snapshot = lock(&session.terminal_state)?.snapshot();
        match classify_provider_activity(provider, &snapshot) {
            ProviderActivity::Active | ProviderActivity::AwaitingOperator => census.busy += 1,
            ProviderActivity::Unknown => census.unreadable += 1,
            ProviderActivity::Resting => {}
        }
    }
    Ok(census)
}

fn running_sessions(
    sessions: &HashMap<WorkerSessionId, Arc<ProcessTerminalSession>>,
) -> Result<usize, SessionRegistryError> {
    sessions.values().try_fold(0, |count, session| {
        Ok(count + usize::from(session.is_running()?))
    })
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, SessionRegistryError> {
    mutex.lock().map_err(|_| SessionRegistryError::LockPoisoned)
}

fn control_error<E: std::fmt::Display>(error: ControlGateError<E>) -> SessionRegistryError {
    match error {
        ControlGateError::Authority(reason) => SessionRegistryError::ControlDenied(reason),
        ControlGateError::GenerationRequired => SessionRegistryError::ControlGenerationRequired,
        ControlGateError::Poisoned => SessionRegistryError::LockPoisoned,
        ControlGateError::Stopped => SessionRegistryError::Terminal(
            "terminal session has been stopped; input was not delivered".into(),
        ),
        ControlGateError::Interrupted => SessionRegistryError::Terminal(
            "terminal stopped during this operation; delivery is uncertain and must not be replayed".into(),
        ),
        ControlGateError::Effect(error) => terminal_error(error),
    }
}

/// As [`control_error`], keeping a refusal that wrote nothing as itself, so
/// the caller can tell it from a write that may have landed (ADR 0215).
fn input_error(error: ControlGateError<SessionRegistryError>) -> SessionRegistryError {
    match error {
        ControlGateError::Effect(SessionRegistryError::InputPending) => {
            SessionRegistryError::InputPending
        }
        other => control_error(other),
    }
}

/// Starts the session's writer thread on the terminal's writing end
/// (ADR 0215).
fn start_input(
    id: WorkerSessionId,
    master: &dyn MasterPty,
) -> Result<crate::session_input::TerminalInput, SessionRegistryError> {
    let writer = master.take_writer().map_err(terminal_error)?;
    #[cfg(unix)]
    let terminal_end = master.tty_name();
    #[cfg(not(unix))]
    let terminal_end = None;
    crate::session_input::SessionInput::start(
        format!("terminal-writer-{id:?}"),
        writer,
        terminal_end,
    )
    .map_err(terminal_error)
}

fn terminal_error(error: impl std::fmt::Display) -> SessionRegistryError {
    SessionRegistryError::Terminal(error.to_string())
}

#[cfg(all(test, any(unix, windows)))]
#[path = "native_interview_process_tests.rs"]
mod native_interview_tests;

#[cfg(all(test, unix))]
#[path = "maintenance_process_tests.rs"]
mod maintenance_process_tests;

#[cfg(all(test, unix))]
#[path = "stalled_input_tests.rs"]
mod stalled_input_tests;

#[cfg(all(test, any(unix, windows)))]
pub(crate) mod control_tests {
    use super::*;
    use swarm_engine_types::{PresenceDeviceId, TerminalViewId};

    fn identity() -> TerminalControlIdentity {
        TerminalControlIdentity {
            device: PresenceDeviceId::new(),
            view: TerminalViewId::new(),
        }
    }

    pub(crate) fn fixture() -> (SessionRegistry, Arc<ProcessTerminalSession>) {
        let workspace = std::env::temp_dir();
        let registry =
            SessionRegistry::new(JournalLimits::default(), 1, [workspace.clone()]).unwrap();
        let (executable, arguments) = if cfg!(windows) {
            (
                PathBuf::from(
                    std::env::var_os("COMSPEC")
                        .unwrap_or_else(|| "C:/Windows/System32/cmd.exe".into()),
                ),
                vec!["/D".into(), "/Q".into()],
            )
        } else {
            (PathBuf::from("/bin/sh"), vec!["-c".into(), "cat".into()])
        };
        let command = ProviderCommand {
            executable,
            arguments,
            working_directory: workspace,
        };
        let session = registry.spawn(&command, TerminalSize::new(24, 80)).unwrap();
        (registry, session)
    }

    fn size(session: &ProcessTerminalSession) -> TerminalSize {
        let Resume::Snapshot { snapshot } = session.resume_after(None).unwrap() else {
            panic!("fresh snapshot required")
        };
        TerminalSize::new(snapshot.rows, snapshot.columns)
    }

    #[test]
    fn maintenance_requires_exact_return_set_and_native_evidence_without_stopping() {
        use crate::{MaintenanceOutcome, MaintenanceRefusal};
        let (registry, session) = fixture();
        assert_eq!(
            registry.admit_maintenance(&[session.id]).unwrap(),
            MaintenanceOutcome::refused(MaintenanceRefusal::NotDraining, None)
        );
        registry.begin_drain().unwrap();
        let remote = TerminalTakeoverLease {
            lease_id: FederationStewardTakeoverLeaseId::new(),
            revision: 1,
            expires_at: unix_timestamp() + 300,
        };
        registry.install_takeover(session.id, remote).unwrap();
        assert_eq!(
            registry.admit_maintenance(&[session.id]).unwrap(),
            MaintenanceOutcome::refused(MaintenanceRefusal::InteractiveOwner, Some(session.id))
        );
        registry
            .release_takeover(session.id, remote.lease_id, remote.revision)
            .unwrap();
        {
            let _remote_write = registry.takeovers.lock().unwrap();
            assert_eq!(
                registry.admit_maintenance(&[session.id]).unwrap(),
                MaintenanceOutcome::refused(MaintenanceRefusal::InputOrStopInFlight, None)
            );
        }
        for expected in [
            vec![],
            vec![WorkerSessionId::new()],
            vec![session.id, session.id],
        ] {
            assert_eq!(
                registry.admit_maintenance(&expected).unwrap(),
                MaintenanceOutcome::refused(MaintenanceRefusal::ReturnSetMismatch, None)
            );
        }
        assert_eq!(
            registry.admit_maintenance(&[session.id]).unwrap(),
            MaintenanceOutcome::refused(MaintenanceRefusal::NotClaude, Some(session.id))
        );
        assert!(session.is_running().unwrap());
        assert!(!session.stop_pending_release.load(Ordering::Acquire));
        session.control.legacy(false, || Ok::<_, ()>(())).unwrap();
        registry.cancel_drain().unwrap();
        session.stop_retained().unwrap();
        registry.begin_drain().unwrap();
        // Even after a lost response, old identities cannot authorize a new set.
        assert_eq!(
            registry.admit_maintenance(&[session.id]).unwrap(),
            MaintenanceOutcome::refused(MaintenanceRefusal::ReturnSetMismatch, None)
        );
    }

    /// ⚠️ A RELEASE NAMING A NEWER REVISION STILL ENDS THE TAKEOVER. The held
    /// Hive's record of a lease moves on with every renewal and release, and
    /// this engine's copy does not; refusing that release left an operator
    /// locked out of their own Queen until the lease ran out.
    #[cfg(unix)]
    #[test]
    fn ending_a_takeover_is_not_fenced_by_its_revision() {
        let (registry, session) = fixture();
        let lease_id = FederationStewardTakeoverLeaseId::new();
        registry
            .install_takeover(
                session.id(),
                TerminalTakeoverLease {
                    lease_id,
                    revision: 2,
                    expires_at: unix_timestamp() + 300,
                },
            )
            .unwrap();
        // Another lease's release ends nothing.
        assert!(matches!(
            registry.release_takeover(session.id(), FederationStewardTakeoverLeaseId::new(), 2),
            Err(SessionRegistryError::TakeoverDenied)
        ));
        registry
            .release_takeover(session.id(), lease_id, 3)
            .expect("the Keeper's newer revision of the same lease ends it");
        registry
            .claim_control(session.id(), identity(), None, TerminalSize::new(24, 80))
            .expect("the operator at the machine has it back at once");
        assert!(matches!(
            registry.release_takeover(session.id(), lease_id, 3),
            Err(SessionRegistryError::TakeoverDenied)
        ));
    }

    /// ⚠️ EVERY REAL HIVE'S BROWSER HAS HELD QUEEN BEFORE A TAKEOVER ARRIVES.
    /// Takeover input went through the pre-generation compatibility path,
    /// which refuses raw writes forever once anyone has claimed control, so a
    /// Keeper's keystrokes all failed in the field while every test passed.
    #[cfg(unix)]
    #[test]
    fn takeover_input_lands_after_a_browser_has_held_the_terminal() {
        let (registry, session) = fixture();
        let local = identity();
        let grant = registry
            .claim_control(session.id(), local, None, TerminalSize::new(24, 80))
            .unwrap();
        // While a local owner holds it, takeover input is refused outright.
        assert!(matches!(
            session.write_takeover_input(b"too-early\n"),
            Err(SessionRegistryError::ControlDenied(
                TerminalControlError::OwnedElsewhere
            ))
        ));
        session.release_control(local, grant.generation).unwrap();
        let lease_id = FederationStewardTakeoverLeaseId::new();
        registry
            .install_takeover(
                session.id(),
                TerminalTakeoverLease {
                    lease_id,
                    revision: 2,
                    expires_at: unix_timestamp() + 300,
                },
            )
            .unwrap();

        registry
            .write_takeover(session.id(), lease_id, 2, b"remote-typed\n")
            .expect("a takeover keystroke is written after a browser held Queen");

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let output = match session.resume_after(None).unwrap() {
                Resume::Snapshot { snapshot } => snapshot.bytes,
                Resume::Deltas { frames } => {
                    frames.into_iter().flat_map(|frame| frame.bytes).collect()
                }
            };
            if String::from_utf8_lossy(&output).contains("remote-typed") {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the keystroke never reached the terminal"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn retained_stop_revokes_control_but_preserves_final_snapshot() {
        let (registry, session) = fixture();
        let desktop = identity();
        let grant = session
            .claim_control(desktop, None, TerminalSize::new(24, 100))
            .unwrap();
        session.stop_retained().unwrap();
        assert_eq!(session.control_status().unwrap(), (grant.generation, None));
        assert!(
            session
                .claim_control(
                    identity(),
                    Some(grant.generation),
                    TerminalSize::new(40, 36)
                )
                .is_err()
        );
        assert!(
            session
                .resize_controlled(desktop, grant.generation, TerminalSize::new(40, 36))
                .is_err()
        );
        assert!(
            registry
                .write_controlled(
                    session.id(),
                    desktop,
                    grant.generation,
                    b"must not reach stopped provider"
                )
                .is_err()
        );
        assert_eq!(
            registry.recent_write_audit(1).unwrap()[0].result,
            TerminalWriteResult::Rejected
        );
        assert_eq!(size(&session), TerminalSize::new(24, 100));
        session.stop_retained().unwrap();
        assert!(session.stop_pending_release.load(Ordering::Acquire));
    }

    #[test]
    fn real_pty_handoff_preserves_process_and_rejects_previous_view() {
        let (registry, session) = fixture();
        let id = session.id();
        let desktop = identity();
        let phone = identity();
        let original = session
            .claim_control(desktop, None, TerminalSize::new(24, 100))
            .unwrap();
        assert!(
            session
                .claim_control(phone, None, TerminalSize::new(40, 36))
                .is_err()
        );
        assert_eq!(size(&session), TerminalSize::new(24, 100));
        let transferred = session
            .claim_control(phone, Some(original.generation), TerminalSize::new(40, 36))
            .unwrap();
        assert_eq!(size(&session), TerminalSize::new(40, 36));
        assert!(
            session
                .resize_controlled(desktop, original.generation, TerminalSize::new(24, 100))
                .is_err()
        );
        assert!(
            registry
                .write_controlled(id, desktop, original.generation, b"stale")
                .is_err()
        );
        assert!(session.resize(TerminalSize::new(24, 100)).is_err());
        assert!(
            registry
                .write_local(
                    id,
                    b"legacy",
                    TerminalWriteProvenance::operator(Some(desktop.device), b"legacy")
                )
                .is_err()
        );
        assert_eq!(size(&session), TerminalSize::new(40, 36));
        registry
            .write_controlled(
                id,
                phone,
                transferred.generation,
                b"echo SWARM_CONTROL_OK\r\n",
            )
            .unwrap();
        let audit = registry.recent_write_audit(10).unwrap();
        assert_eq!(audit[0].result, TerminalWriteResult::Acknowledged);
        assert_eq!(audit[1].result, TerminalWriteResult::Rejected);
        assert_eq!(audit[2].result, TerminalWriteResult::Rejected);
        assert_eq!(session.id(), id);
        assert!(session.is_running().unwrap());
        session
            .release_control(phone, transferred.generation)
            .unwrap();
        assert!(session.is_running().unwrap());
    }

    #[test]
    fn invalid_handoff_geometry_leaves_current_owner_and_pty_unchanged() {
        let (_registry, session) = fixture();
        let desktop = identity();
        let original = session
            .claim_control(desktop, None, TerminalSize::new(24, 100))
            .unwrap();
        assert!(
            session
                .claim_control(
                    identity(),
                    Some(original.generation),
                    TerminalSize::new(0, 0)
                )
                .is_err()
        );
        assert_eq!(
            session.control_status().unwrap(),
            (original.generation, Some(original))
        );
        assert_eq!(size(&session), TerminalSize::new(24, 100));
        session
            .resize_controlled(desktop, original.generation, TerminalSize::new(25, 100))
            .unwrap();
        assert_eq!(size(&session), TerminalSize::new(25, 100));
    }

    #[tokio::test]
    async fn control_changes_are_observable_without_requiring_terminal_output() {
        let (registry, session) = fixture();
        let initial = session.control_wire_status().unwrap();
        let sequence = || {
            let Resume::Snapshot { snapshot } = session.resume_after(None).unwrap() else {
                panic!("expected snapshot");
            };
            Some(snapshot.sequence)
        };
        let mut changes = session.control_changes.subscribe();
        let desktop = identity();
        // Keep geometry unchanged: the control notification must own this event.
        let grant = registry
            .claim_control(session.id(), desktop, None, TerminalSize::new(24, 80))
            .unwrap();
        assert!(changes.has_changed().unwrap());
        drop(changes.borrow_and_update());
        let (_, _, claimed) = tokio::time::timeout(
            Duration::from_secs(2),
            session.wait_controlled_after(sequence(), initial.cursor()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(claimed.owner, Some(desktop));
        session.release_control(desktop, grant.generation).unwrap();
        assert!(changes.has_changed().unwrap());
        let (_, _, released) = tokio::time::timeout(
            Duration::from_secs(2),
            session.wait_controlled_after(sequence(), claimed.cursor()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(released.owner, None);
        assert_ne!(released.cursor(), claimed.cursor());
    }

    #[test]
    fn remote_takeover_and_local_control_do_not_overlap() {
        let (registry, session) = fixture();
        let lease = TerminalTakeoverLease {
            lease_id: FederationStewardTakeoverLeaseId::new(),
            revision: 1,
            expires_at: unix_timestamp() + 300,
        };
        registry.install_takeover(session.id(), lease).unwrap();
        let desktop = identity();
        assert!(matches!(
            registry.claim_control(session.id(), desktop, None, TerminalSize::new(24, 100)),
            Err(SessionRegistryError::TakeoverDenied)
        ));
        assert_eq!(session.control_status().unwrap().1, None);
        assert_eq!(size(&session), TerminalSize::new(24, 80));
        registry
            .release_takeover(session.id(), lease.lease_id, lease.revision)
            .unwrap();
        registry
            .claim_control(session.id(), desktop, None, TerminalSize::new(24, 100))
            .unwrap();
        assert!(matches!(
            registry.install_takeover(session.id(), lease),
            Err(SessionRegistryError::TakeoverConflict)
        ));
    }
}

#[cfg(test)]
mod lifecycle_environment_tests {
    #[test]
    fn provider_lifecycle_environment_is_private_to_the_selected_claude_process() {
        let session = swarm_engine_types::WorkerSessionId::new();
        let mut command = portable_pty::CommandBuilder::new("unused");
        let gate = super::configure_provider_lifecycle(
            session,
            Some(swarm_engine_types::ProviderKind::ClaudeCode),
            None,
            &mut command,
        )
        .unwrap();
        assert!(gate.is_some());
        assert_eq!(
            command
                .get_env("SWARM_PROVIDER_SESSION")
                .unwrap()
                .to_str()
                .unwrap(),
            session.to_string()
        );
        let secret = command
            .get_env("SWARM_PROVIDER_START_CAPABILITY")
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(secret.len(), 64);
        assert!(secret.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(!format!("{gate:?}").contains(secret));
        assert!(
            super::configure_provider_lifecycle(session, None, None, &mut command)
                .unwrap()
                .is_none()
        );
        assert!(command.get_env("SWARM_PROVIDER_SESSION").is_none());
        assert!(command.get_env("SWARM_PROVIDER_START_CAPABILITY").is_none());
    }

    /// A Claude launched to fork reports its startup as that fork and nothing
    /// else, so the gate its process gets must already know the id (ADR 0160).
    #[test]
    fn a_process_launched_as_a_fork_settles_its_startup_on_that_fork() {
        let session = swarm_engine_types::WorkerSessionId::new();
        let into = swarm_engine_types::ProviderConversationId::new();
        let mut command = portable_pty::CommandBuilder::new("unused");
        let mut gate = super::configure_provider_lifecycle(
            session,
            Some(swarm_engine_types::ProviderKind::ClaudeCode),
            Some(into),
            &mut command,
        )
        .unwrap()
        .unwrap();
        // The capability the process is handed, as its hook would present it.
        let encoded = command.get_env("SWARM_PROVIDER_START_CAPABILITY").unwrap();
        let mut capability = [0_u8; 32];
        for (byte, pair) in capability
            .iter_mut()
            .zip(encoded.to_str().unwrap().as_bytes().chunks(2))
        {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
        }

        let fork = crate::ProviderSessionStartObservation {
            conversation: into,
            kind: swarm_engine_types::ProviderSessionStartKind::Forked,
        };
        assert_eq!(
            gate.observe(session, &capability, fork),
            crate::ProviderLifecycleAcceptance::Accepted
        );
        assert_eq!(gate.selection().unwrap().conversation, into);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        env,
        path::Path,
        thread,
        time::{Duration, Instant},
    };

    use super::*;
    use crate::{HistoryLimits, HistoryRecord, TerminalWriteActor};
    use tempfile::TempDir;

    fn shell_command(script: &str) -> ProviderCommand {
        ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec!["-lc".into(), script.into()],
            working_directory: env::temp_dir(),
        }
    }

    /// The spawn reads the fork from the command it launches, so the gate a
    /// forking Claude reports to already knows the id (ADR 0160).
    #[test]
    fn a_spawned_fork_settles_its_startup_on_the_fork_it_reports() {
        let into = swarm_engine_types::ProviderConversationId::new();
        let mut command = shell_command(
            "printf 'capability=%s.end' \"$SWARM_PROVIDER_START_CAPABILITY\"; read value",
        );
        // `sh -c` takes what follows its script as positional arguments, so
        // the fork's own arguments ride along unused.
        command.arguments.extend([
            "--resume".into(),
            swarm_engine_types::ProviderConversationId::new().to_string(),
            "--fork-session".into(),
            "--session-id".into(),
            into.to_string(),
        ]);
        let session = ProcessTerminalSession::spawn_with_history(
            WorkerSessionId::new(),
            &command,
            JournalLimits::new(4096, 64),
            TerminalSize::default(),
            None,
            Some(ProviderKind::ClaudeCode),
        )
        .unwrap();
        let output = output_until(&session, ".end");
        let start = output.find("capability=").unwrap() + "capability=".len();
        let mut capability = [0_u8; 32];
        for (byte, pair) in capability
            .iter_mut()
            .zip(output.as_bytes()[start..start + 64].chunks(2))
        {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
        }

        let fork = crate::ProviderSessionStartObservation {
            conversation: into,
            kind: swarm_engine_types::ProviderSessionStartKind::Forked,
        };
        assert_eq!(
            session.observe_provider_start(&capability, fork).unwrap(),
            crate::ProviderLifecycleAcceptance::Accepted
        );
    }

    #[test]
    fn slow_observation_does_not_hold_the_registry_needed_by_control_status() {
        let (registry, session) = control_tests::fixture();
        let (entered, observed) = std::sync::mpsc::sync_channel(0);
        let (release, released) = std::sync::mpsc::sync_channel(0);
        let available = thread::scope(|scope| {
            let registry_ref = &registry;
            let reader = scope.spawn(move || {
                registry_ref.observe_sessions(|sessions| {
                    assert_eq!(sessions.len(), 1);
                    entered.send(()).unwrap();
                    released.recv().unwrap();
                    Ok(sessions[0].id())
                })
            });
            observed.recv().unwrap();
            // The observer is definitely paused, not merely unscheduled. Avoid
            // waiting on a contended lock so a regression can unwind cleanly.
            let available = registry.sessions.try_lock().is_ok();
            let response = available.then(|| {
                crate::dispatch_terminal_control(
                    &registry,
                    session.id(),
                    crate::TerminalControlCommand::Status,
                )
            });
            release.send(()).unwrap();
            assert_eq!(reader.join().unwrap().unwrap(), session.id());
            if let Some(response) = response {
                assert!(matches!(response, crate::HostResponse::Control { .. }));
            }
            available
        });
        assert!(
            available,
            "slow fleet observation blocked terminal identity lookup"
        );
        assert!(session.is_running().unwrap());
    }

    #[test]
    fn failed_observation_releases_membership_and_does_not_change_session_authority() {
        let (registry, session) = control_tests::fixture();
        let failed: Result<(), _> =
            registry.observe_sessions(|_| Err(SessionRegistryError::LockPoisoned));
        assert!(matches!(failed, Err(SessionRegistryError::LockPoisoned)));
        assert!(registry.get(session.id()).unwrap().is_running().unwrap());
        assert_eq!(
            registry.session_states().unwrap(),
            vec![(session.id(), true)]
        );
        assert_eq!(registry.session_resource_states().unwrap().len(), 1);
        assert_eq!(session.control_status().unwrap().1, None);
    }

    #[test]
    fn only_claude_provider_executables_disable_the_alternate_screen() {
        assert!(is_claude_executable(Path::new("claude")));
        assert!(is_claude_executable(Path::new("/opt/bin/claude")));
        assert!(is_claude_executable(Path::new("C:/tools/claude.exe")));
        assert!(!is_claude_executable(Path::new("codex")));
        assert!(!is_claude_executable(Path::new("claude-helper")));
    }

    fn output_until(session: &ProcessTerminalSession, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let output = match session.resume_after(None).unwrap() {
                Resume::Snapshot { snapshot } => snapshot.bytes,
                Resume::Deltas { frames } => frames
                    .into_iter()
                    .flat_map(|frame| frame.bytes)
                    .collect::<Vec<_>>(),
            };
            let output = String::from_utf8_lossy(&output).into_owned();
            if output.contains(text) {
                return output;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {text:?}; output={output:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn takeover_authority_is_exact_bounded_and_local_reclaim_wins() {
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry =
            SessionRegistry::new(JournalLimits::new(4096, 64), 2, [workspace]).expect("registry");
        let session = registry
            .spawn(
                &shell_command(
                    "read first; printf 'remote:%s\\n' \"$first\"; read second; printf 'local:%s\\n' \"$second\"",
                ),
                TerminalSize::default(),
            )
            .expect("session");
        let lease_id = FederationStewardTakeoverLeaseId::new();
        let lease = TerminalTakeoverLease {
            lease_id,
            revision: 2,
            expires_at: unix_timestamp() + 300,
        };
        registry
            .install_takeover(session.id(), lease)
            .expect("install");
        assert!(matches!(
            registry.write_local(
                session.id(),
                b"unsafe-local\n",
                TerminalWriteProvenance::operator(None, b"unsafe-local\n"),
            ),
            Err(SessionRegistryError::TakeoverDenied)
        ));
        assert!(matches!(
            registry.write_takeover(session.id(), lease_id, 1, b"stale\n"),
            Err(SessionRegistryError::TakeoverDenied)
        ));
        registry
            .write_takeover(session.id(), lease_id, 2, b"bounded\n")
            .expect("remote write");
        assert!(output_until(&session, "remote:bounded").contains("remote:bounded"));

        registry
            .reclaim_takeover_and_write(session.id(), lease_id, 2, b"returned\n")
            .expect("local reclaim");
        assert!(output_until(&session, "local:returned").contains("local:returned"));
        assert!(matches!(
            registry.write_takeover(session.id(), lease_id, 2, b"too-late\n"),
            Err(SessionRegistryError::TakeoverDenied)
        ));
        let audit = registry.recent_write_audit(10).unwrap();
        assert_eq!(audit.len(), 5);
        assert_eq!(audit[0].result, TerminalWriteResult::Rejected);
        assert_eq!(audit[1].result, TerminalWriteResult::Acknowledged);
        assert_eq!(audit[2].result, TerminalWriteResult::Acknowledged);
        assert_eq!(audit[3].result, TerminalWriteResult::Rejected);
        assert_eq!(audit[4].result, TerminalWriteResult::Rejected);
        assert!(matches!(
            audit[1].actor,
            TerminalWriteActor::Operator { device_id: None }
        ));
        assert!(matches!(
            audit[2].actor,
            TerminalWriteActor::Steward { lease_id: recorded } if recorded == lease_id
        ));
        assert!(audit.iter().all(|entry| entry.byte_count > 0));
    }

    #[test]
    fn captures_real_pty_output_with_sequences() {
        let session = ProcessTerminalSession::spawn(
            WorkerSessionId::new(),
            &shell_command("printf first; printf second"),
            JournalLimits::new(1024, 16),
            TerminalSize::default(),
        )
        .unwrap();
        assert!(output_until(&session, "firstsecond").contains("firstsecond"));
    }

    #[test]
    fn startup_history_failure_precedes_provider_spawn_and_releases_history() {
        let temp = TempDir::new().unwrap();
        let history = Arc::new(
            HistoryStore::open(
                temp.path().join("history"),
                HistoryLimits::new(1, 1024, 4096, 8192, 3600),
            )
            .unwrap(),
        );
        let mut command = shell_command("unused");
        // Both operations would fail. The history failure must happen first:
        // no provider may be launched before its checkpoint can be prepared.
        command.executable = temp.path().join("no-such-provider");
        let result = ProcessTerminalSession::spawn_with_history(
            WorkerSessionId::new(),
            &command,
            JournalLimits::new(1024, 16),
            TerminalSize::default(),
            Some(Arc::clone(&history)),
            None,
        );
        assert!(matches!(
            result,
            Err(SessionRegistryError::History(
                HistoryError::RecordTooLarge { .. }
            ))
        ));
        assert_eq!(history.diagnostics().unwrap().session_count, 0);
    }

    #[test]
    fn history_owner_cleans_up_when_reader_closure_is_not_started() {
        let temp = TempDir::new().unwrap();
        let history = Arc::new(
            HistoryStore::open(temp.path().join("history"), HistoryLimits::default()).unwrap(),
        );
        let owner =
            ReaderHistoryOwner::start(WorkerSessionId::new(), Some(Arc::clone(&history))).unwrap();
        // Thread creation failure drops its closure instead of executing it.
        let reader = move || drop(owner);
        drop(reader);
        assert_eq!(history.diagnostics().unwrap().session_count, 0);
    }

    #[test]
    fn failed_provider_spawn_finishes_prepared_reader_and_allows_retry() {
        let temp = TempDir::new().unwrap();
        let history = Arc::new(
            HistoryStore::open(temp.path().join("history"), HistoryLimits::default()).unwrap(),
        );
        let registry = SessionRegistry::new_with_history(
            JournalLimits::new(1024, 16),
            1,
            [env::temp_dir().canonicalize().unwrap()],
            Some(Arc::clone(&history)),
        )
        .unwrap();
        let mut command = shell_command("unused");
        command.executable = temp.path().join("no-such-provider");
        assert!(matches!(
            registry.spawn(&command, TerminalSize::default()),
            Err(SessionRegistryError::Terminal(_))
        ));
        assert!(registry.session_resource_states().unwrap().is_empty());
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let sessions = history.sessions().unwrap();
            assert_eq!(sessions.len(), 1);
            if !sessions[0].active {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "failed startup left history active"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let session = registry
            .spawn(
                &shell_command("printf retry-ready"),
                TerminalSize::default(),
            )
            .unwrap();
        assert!(output_until(&session, "retry-ready").contains("retry-ready"));
    }

    #[test]
    fn provider_pty_declares_color_terminal_capabilities() {
        let session = ProcessTerminalSession::spawn(
            WorkerSessionId::new(),
            &shell_command(
                "printf '%s|%s|%s|%s|%s' \"$TERM\" \"$COLORTERM\" \"$FORCE_COLOR\" \"$CLICOLOR_FORCE\" \"${NO_COLOR-unset}\"",
            ),
            JournalLimits::new(1024, 16),
            TerminalSize::default(),
        )
        .unwrap();

        assert!(
            output_until(&session, "xterm-256color|truecolor|3|1|unset")
                .contains("xterm-256color|truecolor|3|1|unset")
        );
    }

    #[test]
    fn real_pty_output_is_persisted_at_the_canonical_sequence() {
        let temp = TempDir::new().unwrap();
        let history = Arc::new(
            HistoryStore::open(temp.path().join("history"), HistoryLimits::default()).unwrap(),
        );
        let registry = SessionRegistry::new_with_history(
            JournalLimits::new(1024, 16),
            1,
            [env::temp_dir().canonicalize().unwrap()],
            Some(Arc::clone(&history)),
        )
        .unwrap();
        let session = registry
            .spawn(
                &shell_command("printf 'durable-output'"),
                TerminalSize::default(),
            )
            .unwrap();
        assert!(output_until(&session, "durable-output").contains("durable-output"));

        let records = history.read_session(session.id()).unwrap();
        assert!(!records.is_empty());
        let Resume::Snapshot { snapshot } = session.resume_after(None).unwrap() else {
            panic!("fresh read must return a canonical snapshot");
        };
        assert_eq!(records.last().unwrap().sequence(), snapshot.sequence);
        assert!(
            String::from_utf8_lossy(
                &records
                    .into_iter()
                    .flat_map(|record| match record {
                        HistoryRecord::Output { bytes, .. } => bytes,
                        HistoryRecord::Checkpoint { snapshot, .. } => snapshot.bytes,
                    })
                    .collect::<Vec<_>>()
            )
            .contains("durable-output")
        );
    }

    #[test]
    fn writes_input_and_stops_explicitly() {
        let session = ProcessTerminalSession::spawn(
            WorkerSessionId::new(),
            &shell_command("read value; printf 'received:%s' \"$value\""),
            JournalLimits::new(1024, 16),
            TerminalSize::default(),
        )
        .unwrap();
        session.write_input(b"hello\n").unwrap();
        assert!(output_until(&session, "received:hello").contains("received:hello"));
        session.stop().unwrap();
    }

    #[test]
    fn resize_updates_pty_and_canonical_dimensions() {
        let session = ProcessTerminalSession::spawn(
            WorkerSessionId::new(),
            &shell_command("sleep 5"),
            JournalLimits::new(1024, 16),
            TerminalSize::default(),
        )
        .unwrap();
        let resized = TerminalSize::new(41, 154);

        session.resize(resized).unwrap();

        let Resume::Snapshot { snapshot } = session.resume_after(None).unwrap() else {
            panic!("fresh attachment must produce a canonical snapshot");
        };
        assert_eq!(
            (snapshot.rows, snapshot.columns),
            (resized.rows, resized.columns)
        );
        session.stop().unwrap();
    }

    #[tokio::test]
    async fn wait_wakes_for_output_without_polling() {
        let session = Arc::new(
            ProcessTerminalSession::spawn(
                WorkerSessionId::new(),
                &shell_command("read value; printf 'event:%s' \"$value\""),
                JournalLimits::new(1024, 16),
                TerminalSize::default(),
            )
            .unwrap(),
        );
        let waiting_session = Arc::clone(&session);
        let initial_sequence = match session.resume_after(None).unwrap() {
            Resume::Snapshot { snapshot } => snapshot.sequence,
            Resume::Deltas { .. } => panic!("fresh attachment must produce a canonical snapshot"),
        };
        let waiter =
            tokio::spawn(async move { waiting_session.wait_after(Some(initial_sequence)).await });

        tokio::task::yield_now().await;
        session.write_input(b"ready\n").unwrap();

        let first = tokio::time::timeout(Duration::from_secs(3), waiter)
            .await
            .expect("event-driven wait timed out")
            .unwrap()
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut next = Some(first);
        let mut sequence = initial_sequence;
        let mut output = Vec::new();
        loop {
            let (resume, _) = match next.take() {
                Some(resume) => resume,
                None => tokio::time::timeout_at(deadline, session.wait_after(Some(sequence)))
                    .await
                    .expect("event-driven follow-up timed out")
                    .unwrap(),
            };
            let Resume::Deltas { frames } = resume else {
                panic!("expected retained deltas");
            };
            for frame in frames {
                sequence = frame.sequence;
                output.extend(frame.bytes);
            }
            if String::from_utf8_lossy(&output).contains("event:ready") {
                break;
            }
        }
        session.stop().unwrap();
    }

    #[test]
    fn enforces_workspace_and_session_bounds() {
        let root = env::temp_dir().canonicalize().unwrap();
        let registry = SessionRegistry::new(JournalLimits::new(1024, 16), 1, [root]).unwrap();
        let first = registry
            .spawn(&shell_command("sleep 5"), TerminalSize::default())
            .unwrap();
        assert!(matches!(
            registry.spawn(&shell_command("sleep 5"), TerminalSize::default()),
            Err(SessionRegistryError::SessionLimitReached { limit: 1 })
        ));
        registry.stop(first.id()).unwrap();
        assert!(registry.is_empty().unwrap());
    }

    #[test]
    fn a_provider_exit_is_recorded_by_the_poll_and_only_once() {
        // A child could die and nothing anywhere wrote it down; the only trace
        // was an API warning twenty seconds later that blamed the host. The
        // poll is the thing that notices, so the poll is what must say so.
        let root = env::temp_dir().canonicalize().unwrap();
        let registry = SessionRegistry::new(JournalLimits::new(1024, 16), 1, [root]).unwrap();
        let session = registry
            .spawn(&shell_command("exit 3"), TerminalSize::default())
            .unwrap();

        let deadline = SystemTime::now() + Duration::from_secs(10);
        while session.is_running().unwrap() && SystemTime::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !session.is_running().unwrap(),
            "the child should have exited"
        );

        // `is_running` is the silent query used mid-operation by call sites
        // that are about to handle the exit themselves. It must not spend the
        // one report, or the poll would find nothing left to say.
        assert!(
            !session.exit_reported.load(Ordering::Acquire),
            "the silent query must not consume the report"
        );

        registry.session_resource_states().unwrap();
        assert!(
            session.exit_reported.load(Ordering::Acquire),
            "the poll must record that the provider exited"
        );

        // The poll repeats every few seconds for as long as the host lives. The
        // latch is the whole guard against a dead worker filling the journal.
        registry.session_resource_states().unwrap();
        assert!(
            !session.running_reporting_exit().unwrap(),
            "the session stays exited, with its report already spent"
        );
    }

    #[test]
    fn a_stop_we_asked_for_is_not_reported_as_a_provider_death() {
        // The one line this writes has to mean something. If an ordinary stop
        // logged it too, a worker dying on its own would read exactly like an
        // operator pressing stop, and the log would be back to saying nothing.
        let root = env::temp_dir().canonicalize().unwrap();
        let registry = SessionRegistry::new(JournalLimits::new(1024, 16), 1, [root]).unwrap();
        let session = registry
            .spawn(&shell_command("sleep 30"), TerminalSize::default())
            .unwrap();

        registry.stop(session.id()).unwrap();

        assert!(!session.is_running().unwrap(), "stop terminates the child");
        assert!(
            session.exit_reported.load(Ordering::Acquire),
            "the stop spends the report itself, so no death is announced"
        );
        assert!(
            !session.running_reporting_exit().unwrap(),
            "and a later poll has nothing left to say about it"
        );
    }

    #[test]
    fn recovery_startup_provenance_is_owned_by_the_session_and_cannot_be_replaced() {
        let root = env::temp_dir().canonicalize().unwrap();
        let registry = SessionRegistry::new(JournalLimits::new(1024, 16), 1, [root]).unwrap();
        let session = registry
            .spawn(&shell_command("sleep 5"), TerminalSize::default())
            .unwrap();
        let swarm_engine_types::ConversationRecoveryState::Attempt { attempt } =
            swarm_engine_types::ConversationRecovery::new(None, true).state()
        else {
            panic!("expected attempt");
        };
        assert!(session.record_recovery_attempt(attempt));
        assert!(
            !session.record_recovery_attempt(ConversationRecoveryAttempt {
                number: 3,
                ..attempt
            })
        );
        assert_eq!(session.recovery_attempt(), Some(attempt));
        assert_eq!(session.provider_start().unwrap(), None);
        *session.provider_lifecycle.lock().unwrap() =
            Some(crate::ProviderLifecycleGate::new(session.id(), [173; 32]));
        let observation = crate::ProviderSessionStartObservation {
            conversation: swarm_engine_types::ProviderConversationId::new(),
            kind: swarm_engine_types::ProviderSessionStartKind::Resumed,
        };
        assert_eq!(
            session
                .observe_provider_start(&[173; 32], observation)
                .unwrap(),
            crate::ProviderLifecycleAcceptance::Accepted
        );
        let listed = registry.session_resource_states().unwrap();
        assert_eq!(listed[0].recovery_attempt, Some(attempt));
        assert_eq!(listed[0].provider_start, Some(observation));
        // Reading again (as a replacement API would) neither consumes nor resets it.
        assert_eq!(
            registry.session_resource_states().unwrap()[0].recovery_attempt,
            Some(attempt)
        );
        assert_eq!(
            registry.session_resource_states().unwrap()[0].provider_start,
            Some(observation)
        );
        assert!(
            session
                .observe_resume_end(&[173; 32], observation.conversation)
                .unwrap()
        );
        let switched = crate::ProviderSessionStartObservation {
            conversation: swarm_engine_types::ProviderConversationId::new(),
            ..observation
        };
        assert_eq!(
            session
                .observe_provider_start(&[173; 32], switched)
                .unwrap(),
            crate::ProviderLifecycleAcceptance::ConversationChanged
        );
        let selection = registry.session_resource_states().unwrap()[0]
            .provider_selection
            .unwrap();
        assert_eq!(selection.revision, 2);
        assert_eq!(selection.conversation, switched.conversation);
        registry.stop(session.id()).unwrap();
        assert!(
            !session
                .observe_resume_end(&[173; 32], switched.conversation)
                .unwrap()
        );
        assert_eq!(session.provider_start().unwrap(), Some(observation));
        assert_eq!(
            session
                .observe_provider_start(&[173; 32], observation)
                .unwrap(),
            crate::ProviderLifecycleAcceptance::Denied
        );
    }

    fn continuation_fixture(
        script: &str,
        provider: Option<ProviderKind>,
    ) -> ProcessTerminalSession {
        let session = ProcessTerminalSession::spawn_with_history(
            WorkerSessionId::new(),
            &shell_command(script),
            JournalLimits::new(4096, 64),
            TerminalSize::default(),
            None,
            provider,
        )
        .unwrap();
        let swarm_engine_types::ConversationRecoveryState::Attempt { attempt } =
            swarm_engine_types::ConversationRecovery::new(None, true).state()
        else {
            panic!("attempt");
        };
        assert!(session.record_recovery_attempt(attempt));
        session
    }

    fn wait_for_fixture_exit(session: &ProcessTerminalSession) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.is_running().unwrap() || session.reader_running() {
            assert!(Instant::now() < deadline, "fixture did not finish");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// ⚠️ THIS GATE IS WHAT THE API CHECKS BEFORE IT ASKS THE HOST TO RECOVER AT
    /// ALL, and it used to demand the provider's exact wording and exit code
    /// exactly 1. Relaxing `recover_continuation` in 1.13.1 therefore changed
    /// nothing an operator could see: the relaxed fallback sat behind a gate
    /// that never opened, so a worker printed "No conversation found to
    /// continue" and went back to sleep exactly as before. Reported from the
    /// field on 2026-09-22 against 1.13.2, with the engine confirmed swapped.
    ///
    /// What matters is structural and is asserted below: this was a Continue
    /// attempt, the provider never produced a usable terminal, nobody engaged
    /// with it, and the process died non-zero. The wording is the provider's to
    /// change and was never Swarm's to depend on.
    /// ⚠️ A REFUSAL NOBODY CAN TELL APART IS THE ONE THAT COSTS A DAY. Seven
    /// conditions shared one sentence that named none of them, so a worker
    /// stuck on 2026-09-22 could only be narrowed by reading the source and
    /// guessing — twice wrongly. Adding an eighth reason without a sentence, or
    /// with somebody else's, puts the next person back there.
    #[test]
    fn every_recovery_refusal_says_something_different_and_useful() {
        let reasons = [
            RecoveryRefusal::AttemptMismatch,
            RecoveryRefusal::NoRetainedLaunch,
            RecoveryRefusal::StillRunning,
            RecoveryRefusal::Engaged,
            RecoveryRefusal::StillAlive,
            RecoveryRefusal::NotAFailedStart,
            RecoveryRefusal::LadderExhausted,
            RecoveryRefusal::UnusableLaunch,
        ];
        let mut sentences = reasons
            .iter()
            .map(|reason| {
                let rendered = SessionRegistryError::RecoveryRefused(*reason).to_string();
                assert!(
                    rendered.len() > "continuation recovery was refused: ".len() + 10,
                    "{reason:?} adds nothing to the bare refusal"
                );
                rendered
            })
            .collect::<Vec<_>>();
        sentences.sort();
        let total = sentences.len();
        sentences.dedup();
        assert_eq!(total, sentences.len(), "two refusals read the same");
    }

    #[test]
    fn a_continue_start_that_died_is_recoverable_whatever_the_provider_printed() {
        for (script, expected) in [
            (
                "printf 'No conversation found to continue\\n'; exit 1",
                true,
            ),
            // The message with a prefix, a different exit code, or no message at
            // all. Every one of these is a Continue start that died without
            // producing a terminal, which is the whole of what recovery needs.
            (
                "printf 'Old transcript: No conversation found to continue\\n'; exit 1",
                true,
            ),
            (
                "printf 'No conversation found to continue.\\n'; exit 2",
                true,
            ),
            ("printf 'Error: Invalid MCP configuration\\n'; exit 1", true),
            ("exit 1", true),
            // A process that exited CLEANLY did not fail, and one killed by a
            // signal was stopped by something outside this decision. Neither is
            // evidence the conversation could not be continued.
            (
                "printf 'No conversation found to continue\\n'; exit 0",
                false,
            ),
            (
                "printf 'No conversation found to continue\\n'; kill -TERM $$",
                false,
            ),
        ] {
            let session = continuation_fixture(script, Some(ProviderKind::ClaudeCode));
            wait_for_fixture_exit(&session);
            assert_eq!(
                session.continuation_unavailable().unwrap(),
                expected,
                "{script}"
            );
            assert_eq!(session.continuation_unavailable().unwrap(), expected);
        }
        let shell = continuation_fixture(
            "printf 'No conversation found to continue\\n'; exit 1",
            None,
        );
        wait_for_fixture_exit(&shell);
        assert!(!shell.continuation_unavailable().unwrap());
    }

    #[test]
    fn input_startup_manual_fence_and_stop_disarm_continuation_absence() {
        for action in ["input", "startup", "fence", "stop"] {
            let session = continuation_fixture(
                "printf 'No conversation found to continue\\n'; read value; exit 1",
                Some(ProviderKind::ClaudeCode),
            );
            output_until(&session, "No conversation found to continue");
            assert!(!session.continuation_unavailable().unwrap(), "live child");
            if action == "input" {
                session.write_input(b"\n").unwrap();
            } else {
                if action == "startup" {
                    *session.provider_lifecycle.lock().unwrap() =
                        Some(crate::ProviderLifecycleGate::new(session.id(), [42; 32]));
                    assert_eq!(
                        session
                            .observe_provider_start(
                                &[42; 32],
                                crate::ProviderSessionStartObservation {
                                    conversation: swarm_engine_types::ProviderConversationId::new(),
                                    kind: swarm_engine_types::ProviderSessionStartKind::Resumed,
                                }
                            )
                            .unwrap(),
                        crate::ProviderLifecycleAcceptance::Accepted
                    );
                } else if action == "fence" {
                    assert!(session.fence_provider_selection().unwrap().is_some());
                }
                // Fixture-only write bypasses input observation to isolate the
                // lifecycle/fence/stop guard. Production uses the guarded method.
                session.input.guard.lock().unwrap().write(b"\n").unwrap();
            }
            wait_for_fixture_exit(&session);
            if action == "stop" {
                assert!(session.continuation_unavailable().unwrap());
                session.stop().unwrap();
            }
            assert!(!session.continuation_unavailable().unwrap(), "{action}");
        }
    }

    #[test]
    fn retained_fresh_launch_is_bounded_before_process_creation() {
        let mut command = shell_command("read value");
        command.arguments = vec![String::new(); 20_000];
        assert!(matches!(
            FreshRecoveryLaunch::new(command, TerminalSize::default(), false),
            Err(SessionRegistryError::RecoveryRefused(
                RecoveryRefusal::UnusableLaunch
            ))
        ));
        let mut command = shell_command("read value");
        command.working_directory = PathBuf::from("relative");
        assert!(matches!(
            FreshRecoveryLaunch::new(command, TerminalSize::default(), false),
            Err(SessionRegistryError::RecoveryRefused(
                RecoveryRefusal::UnusableLaunch
            ))
        ));
        assert!(
            FreshRecoveryLaunch::new(shell_command("read value"), TerminalSize::new(0, 0), false)
                .is_err()
        );
    }

    fn recoverable_fixture(
        registry: &SessionRegistry,
        script: &str,
        fresh: ProviderCommand,
    ) -> (Arc<ProcessTerminalSession>, ConversationRecoveryAttempt) {
        let session = registry
            .spawn_provider_session(
                &shell_command(script),
                TerminalSize::default(),
                false,
                Some(ProviderKind::ClaudeCode),
            )
            .unwrap();
        let swarm_engine_types::ConversationRecoveryState::Attempt { attempt } =
            swarm_engine_types::ConversationRecovery::new(None, true).state()
        else {
            panic!("attempt");
        };
        assert!(session.record_recovery_attempt(attempt));
        assert!(session.record_continuation_launch(
            FreshRecoveryLaunch::new(fresh, TerminalSize::default(), false,).unwrap()
        ));
        (session, attempt)
    }

    /// ⚠️ A CONTINUE START THAT DIES MUST NOT STRAND THE WORKER FOREVER.
    ///
    /// Reported 2026-09-22: a Hive's Queen showed "No conversation found to
    /// continue", the session closed, and every restart did it again. That
    /// branch is chosen when Swarm holds NO conversation id but the worker has
    /// run before, and the only way out is this fallback — so a fallback that
    /// declines is a permanent trap, not a missed optimisation.
    ///
    /// The fallback used to require the captured startup bytes to be EXACTLY
    /// the provider's message. Any prefix, any punctuation, any second line and
    /// it refused. This fixture prints a realistic variation of the same
    /// failure.
    ///
    /// ⚠️ NOTHING IS AT RISK IN THIS CASE, which is what makes relaxing it
    /// safe. A continuation launch is only ever retained for a Continue start,
    /// and a Continue start is one where Swarm has no conversation id at all.
    /// There is no known conversation for a fresh relaunch to lose — the
    /// exactness was protecting something that does not exist on this path.
    #[test]
    fn a_continue_start_that_died_recovers_even_when_the_message_is_not_exact() {
        let registry = SessionRegistry::new(
            JournalLimits::new(4096, 64),
            2,
            [env::temp_dir().canonicalize().unwrap()],
        )
        .unwrap();
        let (old, attempt) = recoverable_fixture(
            &registry,
            "printf 'Error: No conversation found to continue.\\n'; exit 1",
            shell_command("read value; printf 'fresh:%s' \"$value\""),
        );
        wait_for_fixture_exit(&old);

        let successor = registry
            .recover_continuation(old.id(), attempt)
            .expect("a dead continuation start must fall back to a fresh one");
        assert_ne!(successor, old.id(), "a new session, not the dead one");
    }

    /// ⚠️ AND A START THAT ACTUALLY WORKED IS NEVER REPLACED. The relaxation
    /// above must not turn any exit into a reason to discard a live session:
    /// the reader running at all means the provider produced a usable terminal.
    #[test]
    fn a_continue_start_that_ran_is_never_replaced_by_a_fresh_one() {
        let registry = SessionRegistry::new(
            JournalLimits::new(4096, 64),
            2,
            [env::temp_dir().canonicalize().unwrap()],
        )
        .unwrap();
        let (old, attempt) = recoverable_fixture(
            &registry,
            "printf 'ready\\n'; exit 0",
            shell_command("read value"),
        );
        wait_for_fixture_exit(&old);
        assert!(
            registry.recover_continuation(old.id(), attempt).is_err(),
            "a start that exited cleanly is not a failed continuation"
        );
    }

    #[test]
    fn concurrent_recovery_owns_one_fresh_successor_and_never_recreates_it() {
        let registry = SessionRegistry::new(
            JournalLimits::new(4096, 64),
            2,
            [env::temp_dir().canonicalize().unwrap()],
        )
        .unwrap();
        let (old, attempt) = recoverable_fixture(
            &registry,
            "printf 'No conversation found to continue\\n'; exit 1",
            shell_command("read value; printf 'fresh:%s' \"$value\""),
        );
        wait_for_fixture_exit(&old);
        let results = thread::scope(|scope| {
            let attempts = (0..8)
                .map(|_| scope.spawn(|| registry.recover_continuation(old.id(), attempt)))
                .collect::<Vec<_>>();
            attempts
                .into_iter()
                .map(|task| task.join().unwrap().unwrap())
                .collect::<Vec<_>>()
        });
        let successor = results[0];
        assert!(results.iter().all(|id| *id == successor));
        assert_ne!(successor, old.id());
        let next = registry.get(successor).unwrap();
        let fresh = next.recovery_attempt().unwrap();
        assert_eq!(fresh.recovery_id, attempt.recovery_id);
        assert_eq!(fresh.number, attempt.number + 1);
        assert_eq!(
            fresh.step,
            swarm_engine_types::ConversationRecoveryStep::Fresh
        );
        assert!(next.is_running().unwrap(), "no task input was replayed");
        assert_eq!(old.recovery_successor(), Some(successor));
        assert_eq!(registry.session_resource_states().unwrap().len(), 2);
        registry.begin_drain().unwrap();
        assert_eq!(
            registry.recover_continuation(old.id(), attempt).unwrap(),
            successor
        );
        registry.stop(successor).unwrap();
        assert!(matches!(
            registry.recover_continuation(old.id(), attempt),
            Err(SessionRegistryError::RecoverySuccessorUnavailable)
        ));
        assert_eq!(registry.session_resource_states().unwrap().len(), 1);
    }

    #[test]
    fn recovery_refuses_live_disarmed_and_wrong_attempts_without_a_successor() {
        for action in ["live", "input", "fence", "stop", "wrong-attempt"] {
            let registry = SessionRegistry::new(
                JournalLimits::new(4096, 64),
                2,
                [env::temp_dir().canonicalize().unwrap()],
            )
            .unwrap();
            let script = if action == "live" {
                "printf 'No conversation found to continue\\n'; read value"
            } else {
                "printf 'No conversation found to continue\\n'; exit 1"
            };
            let (old, mut attempt) =
                recoverable_fixture(&registry, script, shell_command("read value"));
            if action == "live" {
                output_until(&old, "No conversation found");
            } else {
                wait_for_fixture_exit(&old);
            }
            match action {
                "input" => {
                    let _ = old.write_input(b"\n");
                }
                "fence" => {
                    old.fence_provider_selection().unwrap();
                }
                "stop" => {
                    old.stop().unwrap();
                }
                "wrong-attempt" => {
                    attempt.recovery_id = swarm_engine_types::ConversationRecoveryId::new();
                }
                _ => {}
            }
            assert!(
                matches!(
                    registry.recover_continuation(old.id(), attempt),
                    Err(SessionRegistryError::RecoveryRefused(_))
                ),
                "{action}"
            );
            assert_eq!(old.recovery_successor(), None);
            assert_eq!(registry.session_resource_states().unwrap().len(), 1);
        }
    }

    #[test]
    fn recovery_defers_for_capacity_and_drain_but_final_spawn_failure_is_not_retried() {
        let registry = SessionRegistry::new(
            JournalLimits::new(4096, 64),
            2,
            [env::temp_dir().canonicalize().unwrap()],
        )
        .unwrap();
        let root = TempDir::new().unwrap();
        let mut missing = shell_command("unused");
        missing.executable = root.path().join("no-such-provider");
        let (old, attempt) = recoverable_fixture(
            &registry,
            "printf 'No conversation found to continue\\n'; exit 1",
            missing,
        );
        wait_for_fixture_exit(&old);
        let busy = registry
            .spawn(&shell_command("read value"), TerminalSize::default())
            .unwrap();
        assert!(matches!(
            registry.recover_continuation(old.id(), attempt),
            Err(SessionRegistryError::SessionLimitReached { .. })
        ));
        assert!(!old.recovery_launch_failed());
        registry.stop(busy.id()).unwrap();
        registry.begin_drain().unwrap();
        assert!(matches!(
            registry.recover_continuation(old.id(), attempt),
            Err(SessionRegistryError::HostDraining)
        ));
        assert!(!old.recovery_launch_failed());
        registry.cancel_drain().unwrap();
        assert!(matches!(
            registry.recover_continuation(old.id(), attempt),
            Err(SessionRegistryError::Terminal(_))
        ));
        assert!(old.recovery_launch_failed());
        assert!(matches!(
            registry.recover_continuation(old.id(), attempt),
            Err(SessionRegistryError::RecoveryLaunchFailed)
        ));
        assert_eq!(registry.session_resource_states().unwrap().len(), 1);
    }

    #[test]
    fn explicit_root_override_still_requires_a_real_non_root_workspace() {
        let allowed = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let registry = SessionRegistry::new(
            JournalLimits::new(1024, 16),
            1,
            [allowed.path().canonicalize().unwrap()],
        )
        .unwrap();
        let mut command = shell_command("printf outside-root");
        command.working_directory = outside.path().to_path_buf();

        assert!(matches!(
            registry.spawn(&command, TerminalSize::default()),
            Err(SessionRegistryError::WorkspaceNotAllowed(_))
        ));
        let session = registry
            .spawn_with_root_override(&command, TerminalSize::default(), true)
            .unwrap();
        assert!(output_until(&session, "outside-root").contains("outside-root"));
        session.stop().unwrap();
    }

    #[test]
    fn drain_rejects_new_sessions_without_disrupting_existing_worker() {
        let root = env::temp_dir().canonicalize().unwrap();
        let registry = SessionRegistry::new(JournalLimits::new(1024, 16), 2, [root]).unwrap();
        let existing = registry
            .spawn(
                &shell_command("read value; printf 'during-drain:%s' \"$value\""),
                TerminalSize::default(),
            )
            .unwrap();

        assert_eq!(registry.begin_drain().unwrap(), 1);
        assert!(registry.is_draining());
        assert!(matches!(
            registry.spawn(&shell_command("sleep 1"), TerminalSize::default()),
            Err(SessionRegistryError::HostDraining)
        ));
        existing.write_input(b"preserved\n").unwrap();
        assert!(
            output_until(&existing, "during-drain:preserved").contains("during-drain:preserved")
        );

        registry.cancel_drain().unwrap();
        let replacement = registry
            .spawn(&shell_command("sleep 1"), TerminalSize::default())
            .unwrap();
        registry.stop(existing.id()).unwrap();
        registry.stop(replacement.id()).unwrap();
    }

    #[test]
    fn exited_sessions_do_not_block_drain_readiness() {
        let root = env::temp_dir().canonicalize().unwrap();
        let registry = SessionRegistry::new(JournalLimits::new(1024, 16), 1, [root]).unwrap();
        let session = registry
            .spawn(&shell_command("printf finished"), TerminalSize::default())
            .unwrap();
        assert!(output_until(&session, "finished").contains("finished"));
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.is_running().unwrap() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }

        assert_eq!(registry.begin_drain().unwrap(), 0);
        assert_eq!(registry.len().unwrap(), 1);
    }

    #[test]
    fn rejects_terminal_dimensions_outside_memory_bounds_before_spawn() {
        let result = ProcessTerminalSession::spawn(
            WorkerSessionId::new(),
            &shell_command("sleep 1"),
            JournalLimits::new(1024, 16),
            TerminalSize::new(MAX_TERMINAL_ROWS + 1, 80),
        );
        assert!(matches!(result, Err(SessionRegistryError::Terminal(_))));
    }
}
