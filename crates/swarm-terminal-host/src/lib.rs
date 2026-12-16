use std::{
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use nix::unistd::Uid;
use swarm_engine_types::{
    ConversationRecovery, ConversationRecoveryAttempt, ConversationRecoveryEvidence,
    ConversationRecoveryState, ConversationRecoveryStep, ProviderConversationId, ProviderKind,
    WorkerSessionId,
};
use swarm_terminal::{
    AlphaProviderAdapter, ClaudeCodeAdapter, ClaudeConversationStart, CodexAdapter, HostRequest,
    HostResponse, HostSessionSummary, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, PROTOCOL_VERSION,
    SessionRegistry, TerminalHostStatus,
};
use thiserror::Error;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::Semaphore,
};
use tracing::{info, warn};
pub mod history_retention;
mod provider_settings;

/// How long Claude gets to answer whether it holds a conversation.
///
/// Measured at ~1s: the answer is decided locally, before any request leaves the
/// machine. The bound exists because this sits in the WORKER START path, and a
/// probe that hangs would wedge every start behind it — which is the shape of the
/// incident that left seventeen workers unstartable.
const CONVERSATION_PROBE_TIMEOUT: Duration = Duration::from_secs(20);

struct ClaudeStartSelection {
    conversation: ClaudeConversationStart,
    recovery_attempt: Option<ConversationRecoveryAttempt>,
}

/// Replaces a guess about Claude's history with Claude's own answer.
///
/// ⚠️ THE ORACLE HAS TO RUN WHERE CLAUDE RUNS, WHICH IS WHY THIS LIVES IN THE
/// HOST. swarm-api used to decide this by looking for the conversation file under
/// its OWN `CLAUDE_CONFIG_DIR`, while Claude is spawned here and inherits this
/// service's. The two can differ, so the check could report a conversation gone
/// that Claude could open perfectly — Swarm then reused the pinned id for a fresh
/// conversation, Claude refused an id it still held, and the worker did not start
/// at all. The arm existed to prevent exactly that failure and could cause it.
///
/// Asking from inside swarm-api would have rebuilt the same class with a new
/// mechanism. Asking here cannot disagree with Claude, because it IS Claude, in
/// the environment Claude will use.
///
/// Only explicit missing-context evidence advances to native continuation.
/// Every other probe outcome retains the exact attempt: an inconclusive
/// preflight is not evidence that the interactive provider cannot restore it.
/// Selecting Continue is an attempt, not proof of restored context.
/// How many stale conversations are offered to Claude before giving up.
///
/// ⚠️ BOUNDED BECAUSE EACH ONE SPAWNS CLAUDE. A workspace with a hundred old
/// transcripts must not turn one failed start into a hundred subprocesses on a
/// machine that is already not starting a worker. Newest first, so the few that
/// are tried are the ones most likely to be wanted.
const MAX_RESUME_CANDIDATES: usize = 3;

/// The conversations Claude holds for this workspace, newest first.
///
/// Candidates only: each still has to be confirmed with Claude, because a
/// transcript on disk is not a promise that Claude will open it.
fn workspace_conversations(workspace: &Path) -> Vec<ProviderConversationId> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let projects = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map_or_else(|| home.join(".claude"), PathBuf::from)
        .join("projects");
    let Some(workspace) = workspace.to_str() else {
        return Vec::new();
    };
    swarm_engine_types::claude_conversations_newest_first(&projects, workspace)
        .into_iter()
        .filter_map(|id| id.parse::<ProviderConversationId>().ok())
        .collect()
}

/// ⚠️ THE CANDIDATE LIST IS A PARAMETER, not something this reads for itself,
/// so the fallback can be tested without a Claude installation or a transcript
/// directory. What matters is WHICH candidate is chosen and how many are asked
/// about, and neither needs a real filesystem to pin down.
fn conversation_claude_can_open(
    conversation: ClaudeConversationStart,
    holds_no_such_conversation: impl Fn(ProviderConversationId) -> bool,
    candidates: impl Fn() -> Vec<ProviderConversationId>,
) -> ClaudeStartSelection {
    let (selected, known_missing) = match conversation {
        ClaudeConversationStart::Resume { session_id } => (Some(session_id), None),
        ClaudeConversationStart::Continue => (None, None),
        ClaudeConversationStart::New { .. } => {
            return ClaudeStartSelection {
                conversation,
                recovery_attempt: None,
            };
        }
        // ⚠️ A FORK NEEDS SOMETHING TO FORK FROM (ADR 0160). Claude is asked
        // about `from` exactly as it is asked about a pin. When it holds it,
        // the fork goes ahead: a new conversation, not a recovery. When it
        // does not, this is a resume of `from` that cannot open, and the
        // ladder below takes it from there, without asking about `from`
        // again. The pin Swarm moved to the fork's id then moves to whatever
        // the ladder opens, and the next start tries the fork again.
        ClaudeConversationStart::Fork { from, .. } => {
            if !holds_no_such_conversation(from) {
                return ClaudeStartSelection {
                    conversation,
                    recovery_attempt: None,
                };
            }
            (Some(from), Some(from))
        }
    };
    let holds_no_such_conversation = |candidate: ProviderConversationId| {
        known_missing == Some(candidate) || holds_no_such_conversation(candidate)
    };
    // ⚠️ THE SECOND TIER (ADR 0109). A pin Claude cannot open used to fall
    // straight to `--continue`, which asks Claude to pick the newest
    // conversation and fails outright when Claude's own view of the directory
    // is empty — leaving the worker with no second idea and nothing to pin even
    // when it worked. Instead, the conversations that DO exist for this
    // workspace are offered, newest first, and the first one Claude confirms it
    // can open is resumed. Existence of a transcript is never taken as
    // evidence: each candidate is confirmed with the same read-only probe used
    // for the pin, because a file on disk is not a promise.
    //
    // ⚠️ EVERY CONVERSATION IS ASKED ABOUT AT MOST ONCE, and that is an
    // invariant with a test of its own. Each probe spawns Claude, so re-asking
    // about the one just chosen doubles the cost of the common case for no
    // answer that was not already in hand.
    let (selected, context_unavailable) = match selected {
        None => (None, false),
        Some(pinned) if !holds_no_such_conversation(pinned) => (Some(pinned), false),
        Some(pinned) => candidates()
            .into_iter()
            .filter(|candidate| *candidate != pinned)
            .take(MAX_RESUME_CANDIDATES)
            .find(|candidate| !holds_no_such_conversation(*candidate))
            .map_or(
                // Nothing openable. The ladder takes it from here, exactly as
                // it did before there was a second tier.
                (Some(pinned), true),
                |recovered| (Some(recovered), false),
            ),
    };
    let conversation = match selected {
        Some(session_id) => ClaudeConversationStart::Resume { session_id },
        None => conversation,
    };
    let mut recovery = ConversationRecovery::new(selected, true);
    if let Some(session_id) = selected
        && context_unavailable
    {
        if let ConversationRecoveryState::Attempt { attempt } = recovery.state() {
            recovery.observe(attempt, ConversationRecoveryEvidence::ContextUnavailable);
        }
        if let ConversationRecoveryState::Attempt { attempt } = recovery.state() {
            warn!(
                %session_id,
                recovery_id = %attempt.recovery_id,
                attempt = attempt.number,
                "Claude cannot restore the saved conversation; attempting native continuation, context not yet verified"
            );
        }
    }
    let ConversationRecoveryState::Attempt { attempt } = recovery.state() else {
        // Construction and one explicit absence observation only produce an
        // attempt. Never manufacture recovery evidence if that contract changes.
        return ClaudeStartSelection {
            conversation,
            recovery_attempt: None,
        };
    };
    ClaudeStartSelection {
        conversation: if attempt.step == ConversationRecoveryStep::Continue {
            ClaudeConversationStart::Continue
        } else {
            conversation
        },
        recovery_attempt: Some(attempt),
    }
}

/// Asks the real Claude, read-only.
///
/// `--resume <id> --print ""` answers and stops: with no such conversation it
/// says so and exits 1; with one it exits 1 complaining about the empty prompt
/// instead. Measured against claude 2.1.259 — both under a second, neither
/// reaching the API, and the transcript's content hash unchanged by the ask.
///
/// The distinguishing text is prose from another program and could be reworded.
/// That is survivable HERE and only here, because of the asymmetry above: if the
/// wording changes this stops recognising an absent conversation and every start
/// becomes a Resume, which is the behaviour Swarm had before the `New` arm
/// existed. It degrades to the old safe answer rather than to the failure.
fn claude_holds_no_such_conversation(session_id: ProviderConversationId, workspace: &Path) -> bool {
    let mut child = match Command::new("claude")
        .arg("--resume")
        .arg(session_id.to_string())
        .arg("--print")
        .arg("")
        .current_dir(workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            warn!(%session_id, %error, "could not ask Claude about this conversation; resuming");
            return false;
        }
    };
    read_conversation_probe(&mut child, CONVERSATION_PROBE_TIMEOUT)
        .is_some_and(|stderr| stderr.contains("No conversation found with session ID"))
}

/// The probe owns one child and one nonblocking pipe. Neither a full pipe nor
/// a descendant retaining stderr can turn the startup deadline into an infinity.
/// Oversize, timeout, and I/O failure remain unknown, never evidence of absence.
fn read_conversation_probe(child: &mut std::process::Child, timeout: Duration) -> Option<String> {
    use nix::fcntl::{FcntlArg, OFlag, fcntl};
    use std::{io::Read as _, os::fd::AsRawFd};

    const MAX_PROBE_STDERR: usize = 64 * 1024;
    let result = (|| {
        let mut pipe = child.stderr.take()?;
        let flags = fcntl(pipe.as_raw_fd(), FcntlArg::F_GETFL).ok()?;
        fcntl(
            pipe.as_raw_fd(),
            FcntlArg::F_SETFL(OFlag::from_bits_truncate(flags) | OFlag::O_NONBLOCK),
        )
        .ok()?;
        let deadline = Instant::now().checked_add(timeout)?;
        let mut captured = Vec::new();
        let mut chunk = [0_u8; 4096];
        let mut exit_status: Option<std::process::ExitStatus> = None;
        loop {
            // Drain while the child runs, up to the owned total byte bound.
            // Reading only after wait can deadlock a child on a full pipe.
            loop {
                if Instant::now() >= deadline {
                    return None;
                }
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(count) => {
                        if captured.len() + count > MAX_PROBE_STDERR {
                            return None;
                        }
                        captured.extend_from_slice(&chunk[..count]);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => return None,
                }
            }
            if let Some(status) = exit_status {
                // Claude's observed missing-conversation result exits 1.
                // Success or a signal must not be mistaken for that result.
                return (status.code() == Some(1))
                    .then(|| String::from_utf8(captured).ok())
                    .flatten();
            }
            exit_status = child.try_wait().ok()?;
            if exit_status.is_none() {
                std::thread::sleep(
                    deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(50)),
                );
            }
        }
    })();
    // Also reap on pipe setup/read/wait errors. Dropping Child does not stop it.
    let _ = child.kill();
    let _ = child.wait();
    result
}

#[derive(Debug, Error)]
pub enum HostServerError {
    #[error("terminal socket must have a parent directory")]
    MissingSocketParent,
    #[error("terminal runtime directory is not a secure owned directory: {0}")]
    InsecureRuntimeDirectory(PathBuf),
    #[error("terminal socket already exists: {0}")]
    SocketAlreadyExists(PathBuf),
    #[error("terminal host I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("terminal host serialization failed: {0}")]
    Protocol(#[from] serde_json::Error),
    #[error("terminal connection limit was closed")]
    ConnectionLimitClosed,
    #[error("terminal request timed out")]
    RequestTimedOut,
}

pub struct HostServer {
    listener: UnixListener,
    socket_path: PathBuf,
    registry: Arc<SessionRegistry>,
    host_version: Arc<str>,
    host_build_id: Arc<str>,
    connection_limit: Arc<Semaphore>,
}

impl std::fmt::Debug for HostServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HostServer")
            .field("socket_path", &self.socket_path)
            .finish_non_exhaustive()
    }
}

impl HostServer {
    /// Binds a same-user Unix socket inside a private runtime directory.
    ///
    /// # Errors
    ///
    /// Returns an error for insecure ownership, an existing socket, permission
    /// failures, or bind failures.
    pub fn bind(
        socket_path: impl Into<PathBuf>,
        registry: Arc<SessionRegistry>,
    ) -> Result<Self, HostServerError> {
        Self::bind_with_identity(
            socket_path,
            registry,
            build_version(),
            worker_engine_build_id(),
        )
    }

    /// Binds a host that reports an explicit release identity.
    ///
    /// This supports package-compatibility acceptance without changing the
    /// process-global build identity used by production hosts.
    ///
    /// # Errors
    ///
    /// Returns the same secure socket and filesystem failures as [`Self::bind`].
    pub fn bind_with_version(
        socket_path: impl Into<PathBuf>,
        registry: Arc<SessionRegistry>,
        host_version: impl Into<Arc<str>>,
    ) -> Result<Self, HostServerError> {
        let host_version = host_version.into();
        Self::bind_with_identity(
            socket_path,
            registry,
            Arc::clone(&host_version),
            host_version,
        )
    }

    /// Binds a host with independently comparable release and engine identities.
    ///
    /// # Errors
    ///
    /// Returns the same secure socket and filesystem failures as [`Self::bind`].
    pub fn bind_with_identity(
        socket_path: impl Into<PathBuf>,
        registry: Arc<SessionRegistry>,
        host_version: impl Into<Arc<str>>,
        host_build_id: impl Into<Arc<str>>,
    ) -> Result<Self, HostServerError> {
        let socket_path = socket_path.into();
        let parent = socket_path
            .parent()
            .ok_or(HostServerError::MissingSocketParent)?;
        secure_runtime_directory(parent)?;
        if fs::symlink_metadata(&socket_path).is_ok() {
            return Err(HostServerError::SocketAlreadyExists(socket_path));
        }
        let listener = UnixListener::bind(&socket_path)?;
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            listener,
            socket_path,
            registry,
            host_version: host_version.into(),
            host_build_id: host_build_id.into(),
            connection_limit: Arc::new(Semaphore::new(64)),
        })
    }

    /// Serves requests until the owning task is cancelled or the listener
    /// fails. Dropping the server removes only its own socket path.
    ///
    /// # Errors
    ///
    /// Returns an error when accepting a connection fails.
    pub async fn run(self) -> Result<(), HostServerError> {
        info!(socket = %self.socket_path.display(), "terminal host listening");
        loop {
            let permit = Arc::clone(&self.connection_limit)
                .acquire_owned()
                .await
                .map_err(|_| HostServerError::ConnectionLimitClosed)?;
            let (stream, _) = self.listener.accept().await?;
            let registry = Arc::clone(&self.registry);
            let host_version = Arc::clone(&self.host_version);
            let host_build_id = Arc::clone(&self.host_build_id);
            tokio::spawn(async move {
                let _permit = permit;
                if let Err(error) =
                    serve_connection(stream, registry, host_version, host_build_id).await
                {
                    warn!(%error, "terminal host rejected connection");
                }
            });
        }
    }
}

impl Drop for HostServer {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.socket_path)
            && metadata.file_type().is_socket()
        {
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

fn secure_runtime_directory(path: &Path) -> Result<(), HostServerError> {
    if let Ok(metadata) = fs::symlink_metadata(path)
        && metadata.file_type().is_symlink()
    {
        return Err(HostServerError::InsecureRuntimeDirectory(
            path.to_path_buf(),
        ));
    }
    fs::create_dir_all(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_dir()
        || metadata.file_type().is_symlink()
        || metadata.uid() != Uid::effective().as_raw()
    {
        return Err(HostServerError::InsecureRuntimeDirectory(
            path.to_path_buf(),
        ));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

async fn serve_connection(
    stream: UnixStream,
    registry: Arc<SessionRegistry>,
    host_version: Arc<str>,
    host_build_id: Arc<str>,
) -> Result<(), HostServerError> {
    let credentials = stream.peer_cred()?;
    if credentials.uid() != Uid::effective().as_raw() {
        return Err(HostServerError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "terminal IPC peer user did not match the host user",
        )));
    }

    let (reader, mut writer) = stream.into_split();
    let mut payload = Vec::new();
    let mut reader = BufReader::new(reader).take(MAX_REQUEST_BYTES + 1);
    tokio::time::timeout(
        Duration::from_secs(5),
        reader.read_until(b'\n', &mut payload),
    )
    .await
    .map_err(|_| HostServerError::RequestTimedOut)??;
    let response = if payload.len() as u64 > MAX_REQUEST_BYTES {
        error_response("request_too_large", "request exceeded the bounded frame")
    } else {
        match serde_json::from_slice::<HostRequest>(&payload) {
            Ok(request) if matches!(&request, HostRequest::Wait { .. }) => {
                tokio::select! {
                    response = dispatch(registry, host_version, host_build_id, request) => response,
                    _ = reader.read_u8() => return Ok(()),
                }
            }
            Ok(request) => dispatch(registry, host_version, host_build_id, request).await,
            Err(error) => error_response("invalid_request", &error.to_string()),
        }
    };

    let mut response = serde_json::to_vec(&response)?;
    if response.len() as u64 > MAX_RESPONSE_BYTES {
        response = serde_json::to_vec(&error_response(
            "response_too_large",
            "response exceeded the bounded frame",
        ))?;
    }
    response.push(b'\n');
    writer.write_all(&response).await?;
    Ok(())
}

async fn dispatch(
    registry: Arc<SessionRegistry>,
    host_version: Arc<str>,
    host_build_id: Arc<str>,
    request: HostRequest,
) -> HostResponse {
    match request {
        HostRequest::Wait {
            session_id,
            after_sequence,
        } => dispatch_wait(&registry, session_id, after_sequence).await,
        HostRequest::WaitControlled {
            session_id,
            after_sequence,
            after_control,
        } => dispatch_wait_controlled(&registry, session_id, after_sequence, after_control).await,
        request => tokio::task::spawn_blocking(move || {
            dispatch_blocking(&registry, &host_version, &host_build_id, request)
        })
        .await
        .unwrap_or_else(|error| error_response("host_task_failed", &error.to_string())),
    }
}

async fn dispatch_wait(
    registry: &SessionRegistry,
    session_id: WorkerSessionId,
    after_sequence: Option<u64>,
) -> HostResponse {
    let session = match registry.get(session_id) {
        Ok(session) => session,
        Err(error) => return error_response("terminal_operation_failed", &error.to_string()),
    };
    let result =
        tokio::time::timeout(Duration::from_secs(30), session.wait_after(after_sequence)).await;
    match result {
        Ok(Ok((resume, running))) => HostResponse::Output {
            session_id,
            resume,
            running,
            provider_turn: None,
            last_output_at: None,
        },
        Ok(Err(error)) => error_response("terminal_operation_failed", &error.to_string()),
        Err(_) => match (session.resume_after(after_sequence), session.is_running()) {
            (Ok(resume), Ok(running)) => HostResponse::Output {
                session_id,
                resume,
                running,
                provider_turn: None,
                last_output_at: None,
            },
            (Err(error), _) | (_, Err(error)) => {
                error_response("terminal_operation_failed", &error.to_string())
            }
        },
    }
}

async fn dispatch_wait_controlled(
    registry: &SessionRegistry,
    session_id: WorkerSessionId,
    after_sequence: Option<u64>,
    after_control: swarm_terminal::TerminalControlCursor,
) -> HostResponse {
    let session = match registry.get(session_id) {
        Ok(session) => session,
        Err(error) => return error_response("terminal_operation_failed", &error.to_string()),
    };
    let result = tokio::time::timeout(
        Duration::from_secs(30),
        session.wait_controlled_after(after_sequence, after_control),
    )
    .await;
    match result {
        Ok(Ok((resume, running, control))) => HostResponse::ControlledOutput {
            session_id,
            resume,
            running,
            control,
        },
        Ok(Err(error)) => error_response("terminal_operation_failed", &error.to_string()),
        Err(_) => match (
            session.resume_after(after_sequence),
            session.is_running(),
            session.control_wire_status(),
        ) {
            (Ok(resume), Ok(running), Ok(control)) => HostResponse::ControlledOutput {
                session_id,
                resume,
                running,
                control,
            },
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                error_response("terminal_operation_failed", &error.to_string())
            }
        },
    }
}

fn provider_interview(
    registry: &SessionRegistry,
    session_id: WorkerSessionId,
    capability: &swarm_terminal::ProviderLifecycleCapability,
    payload: &swarm_terminal::NativeInterviewPayload,
    ticket: Option<swarm_engine_types::OperatorSubmissionId>,
) -> Result<HostResponse, String> {
    (if let Some(ticket) = ticket {
        registry.begin_native_interview(session_id, &capability.0, ticket, payload.0.as_bytes())
    } else {
        registry.observe_native_interview(session_id, &capability.0, payload.0.as_bytes())
    })
    .map_err(|_| "native interview capture unavailable".to_owned())
    .and_then(|accepted| {
        if accepted {
            Ok(HostResponse::Acknowledged)
        } else {
            Err("native interview capture refused".to_owned())
        }
    })
}

#[allow(clippy::too_many_lines)]
fn dispatch_blocking(
    registry: &SessionRegistry,
    host_version: &str,
    host_build_id: &str,
    request: HostRequest,
) -> HostResponse {
    let result = match request {
        HostRequest::PrepareNativeInterview {
            session_id,
            capability,
            payload,
        } => registry
            .prepare_native_interview(session_id, &capability.0, payload.0.as_bytes())
            .map_err(|_| "native interview preparation unavailable".to_owned())
            .and_then(|ticket| {
                ticket
                    .map(|ticket| HostResponse::NativeInterviewPrepared { ticket })
                    .ok_or_else(|| "native interview preparation refused".to_owned())
            }),
        HostRequest::ProviderInterview {
            session_id,
            capability,
            payload,
            ticket,
        } => {
            // ⚠️ ONE REQUEST, TWO READERS (ADR 0123). The wire name predates
            // turn reports and stays, because renaming a request is a protocol
            // change: this carries every Claude hook Swarm installs apart from
            // session start and end. A turn report is applied here; the hooks
            // native interview capture also reads go on to it unchanged.
            let turn = swarm_terminal::read_claude_turn_event(payload.0.as_bytes());
            let accepted = turn.as_ref().map(|observation| {
                registry
                    .get(session_id)
                    .and_then(|session| session.observe_provider_turn(&capability.0, observation))
                    .unwrap_or(false)
            });
            match (turn.as_ref(), accepted) {
                (Some(observation), Some(true)) if !observation.interview => {
                    Ok(HostResponse::Acknowledged)
                }
                (Some(observation), Some(false)) if !observation.interview => {
                    Err("provider turn report refused".to_owned())
                }
                _ => provider_interview(registry, session_id, &capability, &payload, ticket),
            }
        }
        // ADR 0305. Three requests for one hold: the API holds text for a busy
        // session, the worker's own after-batch hook takes it, and the API
        // settles it. The session's lock decides take against withdraw, so a
        // text is never both shown and typed.
        HostRequest::HoldTurnContext {
            session_id,
            hold_id,
            text,
        } => registry
            .get(session_id)
            .and_then(|session| session.hold_turn_context(&hold_id, &text))
            .map_err(|_| "held text unavailable".to_owned())
            .and_then(|held| match held {
                Ok(()) => Ok(HostResponse::Acknowledged),
                Err(swarm_terminal::TurnContextRefusal::Occupied) => {
                    Err("another held text is unsettled".to_owned())
                }
                Err(swarm_terminal::TurnContextRefusal::Size) => {
                    Err("held text is empty or too long".to_owned())
                }
            }),
        HostRequest::TakeTurnContext {
            session_id,
            capability,
        } => registry
            .get(session_id)
            .and_then(|session| session.take_turn_context(&capability.0))
            .map(|text| HostResponse::TurnContext { text })
            .map_err(|_| "held text unavailable".to_owned()),
        HostRequest::SettleTurnContext {
            session_id,
            hold_id,
            withdraw,
        } => Ok(HostResponse::TurnContextSettled {
            // A session the engine no longer has holds nothing: whether its
            // text was taken before it went is unknown, and the API treats it
            // so.
            settlement: registry
                .get(session_id)
                .and_then(|session| session.settle_turn_context(&hold_id, withdraw))
                .unwrap_or(swarm_terminal::TurnContextSettlement::Unknown),
        }),
        HostRequest::ReadNativeInterviews => registry
            .native_interview_evidence()
            .map(|entries| HostResponse::NativeInterviews { entries })
            .map_err(|_| "native interview evidence unavailable".to_owned()),
        HostRequest::AcknowledgeNativeInterview { id } => registry
            .acknowledge_native_interview(id)
            .map(|()| HostResponse::Acknowledged)
            .map_err(|_| "native interview acknowledgement unavailable".to_owned()),
        HostRequest::FenceProviderSelection { session_id } => registry
            .get(session_id)
            .and_then(|session| session.fence_provider_selection())
            .map_err(|_| "provider selection fence unavailable".to_owned())
            .and_then(|revision| {
                revision
                    .map(|revision| HostResponse::ProviderSelectionFenced {
                        session_id,
                        revision,
                    })
                    .ok_or_else(|| "provider selection fence refused".to_owned())
            }),
        HostRequest::ProviderResumeEnd {
            session_id,
            capability,
            previous,
        } => registry
            .get(session_id)
            .and_then(|session| session.observe_resume_end(&capability.0, previous))
            .map_err(|_| "provider resume boundary unavailable".to_owned())
            .and_then(|accepted| {
                if accepted {
                    Ok(HostResponse::Acknowledged)
                } else {
                    Err("provider resume boundary refused".to_owned())
                }
            }),
        HostRequest::ProviderSessionStart {
            session_id,
            capability,
            observation,
        } => registry
            .get(session_id)
            .and_then(|session| session.observe_provider_start(&capability.0, observation))
            .map_err(|_| "provider startup observation unavailable".to_owned())
            .and_then(|outcome| match outcome {
                swarm_terminal::ProviderLifecycleAcceptance::Accepted
                | swarm_terminal::ProviderLifecycleAcceptance::ConversationChanged
                | swarm_terminal::ProviderLifecycleAcceptance::Duplicate
                | swarm_terminal::ProviderLifecycleAcceptance::IgnoredLifecycle => {
                    Ok(HostResponse::Acknowledged)
                }
                swarm_terminal::ProviderLifecycleAcceptance::Denied
                | swarm_terminal::ProviderLifecycleAcceptance::ConflictingStartup => {
                    Err("provider startup observation refused".to_owned())
                }
            }),
        HostRequest::Ping => {
            return HostResponse::Pong {
                protocol_version: PROTOCOL_VERSION,
            };
        }
        HostRequest::HostStatus => terminal_host_status(registry, host_version, host_build_id)
            .map(|status| HostResponse::HostStatus { status })
            .map_err(|error| error.to_string()),
        HostRequest::ProviderCapabilities => {
            // Resolved here rather than in the API because this is the process
            // that spawns providers, so its PATH is the one that decides which
            // release a worker actually gets.
            let search_path = std::env::var("PATH").ok();
            Ok(HostResponse::ProviderCapabilities {
                claude_code: executable_in_path("claude"),
                codex: executable_in_path("codex"),
                experimental: Some(swarm_engine_types::ExperimentalProviderAvailability {
                    gemini: executable_in_path("gemini"),
                    grok: executable_in_path("grok"),
                    opencode: executable_in_path("opencode"),
                }),
                claude_release: swarm_terminal::provider_release(
                    std::path::Path::new("claude"),
                    search_path.as_deref(),
                ),
                codex_release: swarm_terminal::provider_release(
                    std::path::Path::new("codex"),
                    search_path.as_deref(),
                ),
                // Read here for the same reason: Claude inherits this process's
                // environment, so its config is this one's (ADR 0109).
                claude_restart: swarm_terminal::claude_global_config(
                    std::env::var_os("CLAUDE_CONFIG_DIR")
                        .as_deref()
                        .map(std::path::Path::new),
                    std::env::var_os("HOME")
                        .as_deref()
                        .map(std::path::Path::new),
                )
                .and_then(|config| swarm_terminal::claude_restart_enabled(&config)),
            })
        }
        HostRequest::BeginDrain => registry
            .begin_drain()
            .and_then(|_| terminal_host_status(registry, host_version, host_build_id))
            .map(|status| HostResponse::HostStatus { status })
            .map_err(|error| error.to_string()),
        HostRequest::CancelDrain => registry
            .cancel_drain()
            .and_then(|()| terminal_host_status(registry, host_version, host_build_id))
            .map(|status| HostResponse::HostStatus { status })
            .map_err(|error| error.to_string()),
        HostRequest::AdmitMaintenance { sessions } => registry
            .admit_maintenance(&sessions)
            .map(|outcome| HostResponse::Maintenance { outcome })
            .map_err(|error| error.to_string()),
        HostRequest::RecoverContinuation {
            session_id,
            attempt,
        } => registry
            .recover_continuation(session_id, attempt)
            .map(|session_id| HostResponse::SessionStarted { session_id })
            .map_err(|error| error.to_string()),
        HostRequest::StartClaude {
            workspace,
            size,
            conversation,
            mcp_config,
            allow_outside_roots,
        } => start_claude_session(
            registry,
            &workspace,
            size,
            conversation,
            mcp_config.as_deref(),
            allow_outside_roots,
        ),
        HostRequest::StartCodex {
            workspace,
            size,
            conversation,
            mcp_config,
            allow_outside_roots,
        } => CodexAdapter
            .command_for(&workspace, conversation, mcp_config.as_deref())
            .map_err(|error| error.to_string())
            .and_then(|command| {
                registry
                    .spawn_provider_session(
                        &command,
                        size,
                        allow_outside_roots,
                        Some(ProviderKind::Codex),
                    )
                    .map_err(|error| error.to_string())
            })
            .map(|session| HostResponse::SessionStarted {
                session_id: session.id(),
            }),
        HostRequest::StartShell {
            workspace,
            size,
            allow_outside_roots,
        } => swarm_terminal::shell_command(&workspace)
            .map_err(|error| error.to_string())
            .and_then(|command| {
                registry
                    .spawn_with_root_override(&command, size, allow_outside_roots)
                    .map_err(|error| error.to_string())
            })
            .map(|session| HostResponse::SessionStarted {
                session_id: session.id(),
            }),
        HostRequest::StartAlphaProvider {
            provider,
            workspace,
            size,
            allow_outside_roots,
        } => AlphaProviderAdapter
            .command_for(provider, &workspace)
            .map_err(|error| error.to_string())
            .and_then(|command| {
                registry
                    .spawn_provider_session(&command, size, allow_outside_roots, Some(provider))
                    .map_err(|error| error.to_string())
            })
            .map(|session| HostResponse::SessionStarted {
                session_id: session.id(),
            }),
        HostRequest::ListSessions => registry
            .session_resource_states()
            .map(|sessions| HostResponse::Sessions {
                sessions: sessions
                    .into_iter()
                    .map(|state| HostSessionSummary {
                        session_id: state.session_id,
                        running: state.running,
                        stop_pending_release: state.stop_pending_release,
                        resources: state.resources,
                        last_output_at: Some(state.last_output_at),
                        recovery_attempt: state.recovery_attempt,
                        provider_start: state.provider_start,
                        provider_selection: state.provider_selection,
                        continuation_unavailable: state.continuation_unavailable,
                        continuation_recovery: state.continuation_recovery,
                        provider_executable: state.provider_executable,
                        provider_tools_relay: state.provider_tools_relay,
                    })
                    .collect(),
            })
            .map_err(|error| error.to_string()),
        HostRequest::HistoryDiagnostics => registry
            .history_diagnostics()
            .map(|diagnostics| HostResponse::HistoryDiagnostics { diagnostics })
            .map_err(|error| error.to_string()),
        HostRequest::ListHistorySessions => registry
            .history_sessions()
            .map(|sessions| HostResponse::HistorySessions { sessions })
            .map_err(|error| error.to_string()),
        HostRequest::ReadHistory { session_id, cursor } => registry
            .history_page(session_id, cursor)
            .map(|page| HostResponse::HistoryPage { page })
            .map_err(|error| error.to_string()),
        HostRequest::Read {
            session_id,
            after_sequence,
        } => registry
            .get(session_id)
            .and_then(|session| {
                Ok((
                    session.resume_after(after_sequence)?,
                    session.is_running()?,
                    session.provider_turn()?,
                    session.last_output_at(),
                ))
            })
            .map(
                |(resume, running, provider_turn, last_output_at)| HostResponse::Output {
                    session_id,
                    resume,
                    running,
                    provider_turn,
                    last_output_at: Some(last_output_at),
                },
            )
            .map_err(|error| error.to_string()),
        HostRequest::Wait { .. } | HostRequest::WaitControlled { .. } => {
            return error_response(
                "invalid_dispatch",
                "wait requests must use the asynchronous dispatcher",
            );
        }
        HostRequest::Write {
            session_id,
            bytes,
            provenance,
        } => match registry.write_local(session_id, &bytes, provenance) {
            Ok(()) => Ok(HostResponse::Acknowledged),
            Err(swarm_terminal::SessionRegistryError::ControlGenerationRequired)
                if matches!(
                    provenance.actor,
                    swarm_terminal::TerminalWriteActor::SwarmCoordination
                ) =>
            {
                Ok(error_response(
                    "coordination_control_held",
                    "Interactive terminal ownership holds coordination; no input was written",
                ))
            }
            // Its own code, because nothing of it was written: unlike a failed
            // write, sending it again later cannot duplicate it (ADR 0215).
            Err(error @ swarm_terminal::SessionRegistryError::InputPending) => {
                Ok(error_response("terminal_input_pending", &error.to_string()))
            }
            Err(error) => Err(error.to_string()),
        },
        HostRequest::WriteAudit { limit } => registry
            .recent_write_audit(limit)
            .map(|entries| HostResponse::WriteAudit { entries })
            .map_err(|error| error.to_string()),
        HostRequest::InstallTakeover { session_id, lease } => registry
            .install_takeover(session_id, lease)
            .map(|()| HostResponse::Acknowledged)
            .map_err(|error| error.to_string()),
        HostRequest::TakeoverWrite {
            session_id,
            lease_id,
            revision,
            bytes,
        } => registry
            .write_takeover(session_id, lease_id, revision, &bytes)
            .map(|()| HostResponse::Acknowledged)
            .map_err(|error| error.to_string()),
        HostRequest::ReclaimTakeoverAndWrite {
            session_id,
            lease_id,
            revision,
            bytes,
        } => registry
            .reclaim_takeover_and_write(session_id, lease_id, revision, &bytes)
            .map(|()| HostResponse::Acknowledged)
            .map_err(|error| error.to_string()),
        HostRequest::ReleaseTakeover {
            session_id,
            lease_id,
            revision,
        } => registry
            .release_takeover(session_id, lease_id, revision)
            .map(|()| HostResponse::Acknowledged)
            .map_err(|error| error.to_string()),
        HostRequest::Resize { session_id, size } => registry
            .get(session_id)
            .and_then(|session| session.resize(size))
            .map(|()| HostResponse::Acknowledged)
            .map_err(|error| error.to_string()),
        HostRequest::Control {
            session_id,
            command,
        } => {
            return swarm_terminal::dispatch_terminal_control(registry, session_id, command);
        }
        HostRequest::StopRetained { session_id } => registry
            .get(session_id)
            .and_then(|session| session.stop_retained())
            .map(|()| HostResponse::Acknowledged)
            .map_err(|error| error.to_string()),
        HostRequest::Stop { session_id } => registry
            .stop(session_id)
            .map(|()| HostResponse::Acknowledged)
            .map_err(|error| error.to_string()),
    };
    result.unwrap_or_else(|message| error_response("terminal_operation_failed", &message))
}

fn executable_in_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| {
            fs::metadata(directory.join(name)).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
    })
}

fn terminal_host_status(
    registry: &SessionRegistry,
    host_version: &str,
    host_build_id: &str,
) -> Result<TerminalHostStatus, swarm_terminal::SessionRegistryError> {
    let census = registry.activity_census()?;
    Ok(TerminalHostStatus {
        protocol_version: PROTOCOL_VERSION,
        host_version: host_version.into(),
        host_build_id: Some(host_build_id.into()),
        draining: registry.is_draining(),
        running_sessions: registry.running_session_count()?,
        retained_sessions: registry.len()?,
        busy_sessions: Some(census.busy),
        unreadable_sessions: Some(census.unreadable),
        resources: Some(swarm_terminal::sample_current_process()),
        takeover_relay: true,
    })
}

fn build_version() -> &'static str {
    option_env!("SWARM_BUILD_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

fn worker_engine_build_id() -> &'static str {
    option_env!("SWARM_WORKER_ENGINE_BUILD_ID").unwrap_or(build_version())
}

fn start_claude_session(
    registry: &SessionRegistry,
    workspace: &Path,
    size: swarm_terminal::TerminalSize,
    conversation: ClaudeConversationStart,
    mcp_config: Option<&Path>,
    allow_outside_roots: bool,
) -> Result<HostResponse, String> {
    let selection = conversation_claude_can_open(
        conversation,
        |session_id| claude_holds_no_such_conversation(session_id, workspace),
        // ⚠️ READ IN THIS PROCESS'S ENVIRONMENT, WHICH IS CLAUDE'S (ADR 0109).
        // swarm-api has its own CLAUDE_CONFIG_DIR and Claude inherits the
        // terminal host's, so a scan from the API can report a conversation
        // gone that Claude would open — the exact bug the `New` arm exists to
        // prevent. Enumerating here is what makes the answer trustworthy.
        || workspace_conversations(workspace),
    );
    let settings = claude_settings_for(mcp_config);
    let grant_mod = claude_grant_mod_for(mcp_config);
    let skills = mcp_config.and_then(skills_plugin_beside);
    let plugin_dirs: Vec<&Path> = grant_mod
        .iter()
        .chain(skills.iter())
        .map(PathBuf::as_path)
        .collect();
    let model = worker_model_beside(mcp_config);
    let command = ClaudeCodeAdapter
        .command_for_with_configuration(
            workspace,
            selection.conversation,
            mcp_config,
            settings.as_deref(),
            &plugin_dirs,
            model.as_deref(),
        )
        .map_err(|error| error.to_string())?;
    let fallback = if matches!(selection.conversation, ClaudeConversationStart::Continue) {
        let fresh = ClaudeCodeAdapter
            .command_for_with_configuration(
                workspace,
                ClaudeConversationStart::New {
                    session_id: ProviderConversationId::new(),
                },
                mcp_config,
                settings.as_deref(),
                &plugin_dirs,
                // The recovery launch too: a fallback that quietly ran a
                // different model from the session it replaces would make the
                // cost control depend on whether a resume happened to succeed.
                model.as_deref(),
            )
            .map_err(|error| error.to_string())?;
        Some(
            swarm_terminal::FreshRecoveryLaunch::new(fresh, size, allow_outside_roots)
                .map_err(|error| error.to_string())?,
        )
    } else {
        None
    };
    let session = registry
        .spawn_provider_session(
            &command,
            size,
            allow_outside_roots,
            Some(ProviderKind::ClaudeCode),
        )
        .map_err(|error| error.to_string())?;
    if let Some(attempt) = selection.recovery_attempt {
        session.record_recovery_attempt(attempt);
    }
    if let Some(fallback) = fallback
        && !session.record_continuation_launch(fallback)
    {
        warn!(session_id = %session.id(), "continuation fallback plan could not be retained");
    }
    Ok(HostResponse::SessionStarted {
        session_id: session.id(),
    })
}

fn error_response(code: &str, message: &str) -> HostResponse {
    HostResponse::Error {
        code: code.into(),
        message: message.into(),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{env, time::Duration};

    use swarm_terminal::{HostClient, JournalLimits, ProviderCommand, Resume, TerminalSize};
    use tempfile::TempDir;

    /// ⚠️ THE THREE TIERS (ADR 0109), in the operator's words on 2026-09-22:
    /// "If a worker tries to open and there is no conversation found, then it
    /// should fall back to resume with a list built using the built-in
    /// functionality. If that fails, it falls back to creating a new session."
    ///
    /// Before this, a pin Claude could not open fell straight to `--continue`,
    /// which asks Claude to choose and fails outright when Claude's own view of
    /// the directory is empty. That left the worker with no second idea, and
    /// nothing to pin even when it worked.
    #[test]
    fn a_pin_claude_cannot_open_resumes_the_newest_one_it_can() {
        let pinned = ProviderConversationId::new();
        let newest = ProviderConversationId::new();
        let older = ProviderConversationId::new();
        let asked = std::cell::RefCell::new(Vec::new());

        let selection = super::conversation_claude_can_open(
            ClaudeConversationStart::Resume { session_id: pinned },
            |id| {
                asked.borrow_mut().push(id);
                id != newest
            },
            || vec![newest, older],
        );

        assert_eq!(
            selection.conversation,
            ClaudeConversationStart::Resume { session_id: newest },
            "the first candidate Claude confirms is the one resumed"
        );
        // The pin is asked about first, and the search stops at the first
        // candidate that opens rather than probing the rest.
        assert_eq!(*asked.borrow(), vec![pinned, newest]);
    }

    /// A transcript on disk is not a promise. When Claude will open none of
    /// them, the existing ladder is left to reach a fresh conversation.
    #[test]
    fn candidates_claude_also_refuses_do_not_displace_the_pin() {
        let pinned = ProviderConversationId::new();
        let candidates = vec![ProviderConversationId::new(), ProviderConversationId::new()];
        let selection = super::conversation_claude_can_open(
            ClaudeConversationStart::Resume { session_id: pinned },
            |_| true,
            {
                let candidates = candidates.clone();
                move || candidates.clone()
            },
        );
        assert!(
            matches!(
                selection.recovery_attempt.map(|attempt| attempt.step),
                Some(swarm_engine_types::ConversationRecoveryStep::Continue)
            ),
            "with nothing openable it must fall through as it did before"
        );
    }

    /// ⚠️ EACH PROBE SPAWNS CLAUDE. A workspace with a long history must not
    /// turn one failed start into a subprocess per transcript, on a machine
    /// that is already failing to start a worker.
    #[test]
    fn only_a_few_candidates_are_ever_asked_about() {
        let pinned = ProviderConversationId::new();
        let many: Vec<_> = (0..50).map(|_| ProviderConversationId::new()).collect();
        let asked = std::cell::RefCell::new(0_usize);
        let _ = super::conversation_claude_can_open(
            ClaudeConversationStart::Resume { session_id: pinned },
            |_| {
                *asked.borrow_mut() += 1;
                true
            },
            {
                let many = many.clone();
                move || many.clone()
            },
        );
        // The pin, then at most MAX_RESUME_CANDIDATES of them, and the final
        // re-check of the unchanged pin.
        assert!(
            *asked.borrow() <= 2 + super::MAX_RESUME_CANDIDATES,
            "{}",
            asked.borrow()
        );
    }

    /// A start that already knows it is new asks Claude nothing at all — the
    /// success path must not pay for the failure path.
    #[test]
    fn a_new_start_enumerates_nothing_and_probes_nothing() {
        let listed = std::cell::RefCell::new(0_usize);
        let selection = super::conversation_claude_can_open(
            ClaudeConversationStart::New {
                session_id: ProviderConversationId::new(),
            },
            |_| panic!("a new start must not probe Claude"),
            || {
                *listed.borrow_mut() += 1;
                Vec::new()
            },
        );
        assert!(selection.recovery_attempt.is_none());
        assert_eq!(*listed.borrow(), 0);
    }

    #[test]
    fn coordination_control_hold_is_definitive_and_recovers_after_release() {
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry =
            SessionRegistry::new(JournalLimits::new(4096, 64), 1, [workspace.clone()]).unwrap();
        let session = registry
            .spawn(
                &ProviderCommand {
                    executable: PathBuf::from("/bin/sh"),
                    arguments: vec!["-c".into(), "read value".into()],
                    working_directory: workspace,
                },
                TerminalSize::default(),
            )
            .unwrap();
        let identity = swarm_engine_types::TerminalControlIdentity {
            device: swarm_engine_types::PresenceDeviceId::new(),
            view: swarm_engine_types::TerminalViewId::new(),
        };
        let grant = session
            .claim_control(identity, None, TerminalSize::default())
            .unwrap();
        let write = || HostRequest::Write {
            session_id: session.id(),
            bytes: b"safe".to_vec(),
            provenance: swarm_terminal::TerminalWriteProvenance::coordination(),
        };
        assert!(
            matches!(dispatch_blocking(&registry, "test", "test", write()),
            HostResponse::Error { code, .. } if code == "coordination_control_held")
        );
        session.release_control(identity, grant.generation).unwrap();
        assert!(matches!(
            dispatch_blocking(&registry, "test", "test", write()),
            HostResponse::Acknowledged
        ));
        // The coordination exception must never relax legacy operator fencing.
        assert!(
            matches!(dispatch_blocking(&registry, "test", "test", HostRequest::Write {
            session_id: session.id(), bytes: b"operator".to_vec(),
            provenance: swarm_terminal::TerminalWriteProvenance::operator(None, b"operator"),
        }), HostResponse::Error { code, .. } if code != "coordination_control_held")
        );
        session.stop().unwrap();
    }

    /// ⚠️ ONE REQUEST, TWO READERS (ADR 0123). A pure turn report is answered
    /// by the turn gate and never reaches interview capture; a hook capture
    /// also reads goes on to it. Swapping the two would either feed every Stop
    /// to capture, which declines it, or starve capture of the batches it
    /// finalises from.
    #[test]
    fn turn_reports_and_interview_hooks_reach_their_own_readers() {
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry =
            SessionRegistry::new(JournalLimits::new(4096, 64), 1, [workspace.clone()]).unwrap();
        let command = ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec!["-c".into(), "read value".into()],
            working_directory: workspace,
        };
        let session = registry.spawn(&command, TerminalSize::default()).unwrap();
        let request = |payload: serde_json::Value| HostRequest::ProviderInterview {
            session_id: session.id(),
            capability: swarm_terminal::ProviderLifecycleCapability([9; 32]),
            payload: swarm_terminal::NativeInterviewPayload(payload.to_string()),
            ticket: None,
        };
        let conversation = swarm_engine_types::ProviderConversationId::new().to_string();
        let message = |response: HostResponse| match response {
            HostResponse::Error { message, .. } => message,
            other => panic!("a shell has no provider gate, so this must refuse: {other:?}"),
        };
        assert_eq!(
            message(dispatch_blocking(
                &registry,
                "test",
                "test",
                request(serde_json::json!({"hook_event_name": "Stop", "session_id": conversation}))
            )),
            "provider turn report refused"
        );
        assert_eq!(
            message(dispatch_blocking(
                &registry,
                "test",
                "test",
                request(
                    serde_json::json!({"hook_event_name": "PostToolBatch", "session_id": conversation})
                )
            )),
            "native interview capture refused"
        );

        // A read carries the terminal's last output time, and no turn yet.
        let HostResponse::Output {
            provider_turn,
            last_output_at,
            ..
        } = dispatch_blocking(
            &registry,
            "test",
            "test",
            HostRequest::Read {
                session_id: session.id(),
                after_sequence: None,
            },
        )
        else {
            panic!("expected output");
        };
        assert_eq!(provider_turn, None);
        assert!(last_output_at.is_some());
        session.stop().unwrap();
    }

    #[test]
    fn retained_stop_keeps_bounded_evidence_and_refuses_input_until_cleanup() {
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry =
            SessionRegistry::new(JournalLimits::new(4096, 64), 1, [workspace.clone()]).unwrap();
        let command = ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec!["-c".into(), "read value".into()],
            working_directory: workspace,
        };
        let session = registry.spawn(&command, TerminalSize::default()).unwrap();
        let recovery = ConversationRecovery::new(None, true);
        let ConversationRecoveryState::Attempt { attempt } = recovery.state() else {
            panic!("expected native continuation");
        };
        session.record_recovery_attempt(attempt);
        for _ in 0..2 {
            assert!(matches!(
                dispatch_blocking(
                    &registry,
                    "test",
                    "test",
                    HostRequest::StopRetained {
                        session_id: session.id()
                    }
                ),
                HostResponse::Acknowledged
            ));
        }
        assert!(session.write_input(b"must not be sent\n").is_err());
        let HostResponse::Sessions { sessions } =
            dispatch_blocking(&registry, "test", "test", HostRequest::ListSessions)
        else {
            panic!("expected retained evidence");
        };
        assert_eq!(sessions.len(), 1);
        assert!(sessions[0].stop_pending_release);
        assert_eq!(sessions[0].recovery_attempt, Some(attempt));
        assert!(matches!(
            registry.spawn(&command, TerminalSize::default()),
            Err(swarm_terminal::SessionRegistryError::SessionLimitReached { limit: 1 })
        ));
        assert!(matches!(
            dispatch_blocking(
                &registry,
                "test",
                "test",
                HostRequest::Stop {
                    session_id: session.id()
                }
            ),
            HostResponse::Acknowledged
        ));
        assert!(registry.is_empty().unwrap());
    }

    use super::*;

    async fn assert_single_content_free_write_audit(
        client: &HostClient,
        session_id: WorkerSessionId,
    ) {
        let HostResponse::WriteAudit { entries } = client
            .request(&HostRequest::WriteAudit { limit: 10 })
            .await
            .unwrap()
        else {
            panic!("expected terminal write audit");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].session_id, session_id);
        assert_eq!(entries[0].byte_count, 14);
        assert_eq!(
            entries[0].result,
            swarm_terminal::TerminalWriteResult::Acknowledged
        );
        assert!(
            !serde_json::to_string(&entries)
                .unwrap()
                .contains("restart-proof")
        );
    }

    /// A `StartShell` request produces a REAL, usable shell, and nothing about it
    /// is a worker session.
    ///
    /// Spawned through the host's own request path rather than by calling
    /// `shell_command` directly, because the thing worth proving is that the
    /// protocol arm works end to end: a request arrives, a pty starts in the
    /// right directory, and the operator can type into it.
    ///
    /// The session is returned by `ListSessions` like any other, which is correct
    /// and is exactly why the API must not bind it to a worker. The host has no
    /// concept of a worker; detachment is the API's job, not the host's.
    #[tokio::test]
    async fn a_shell_request_starts_a_usable_shell_in_the_workspace() {
        let runtime = TempDir::new().unwrap();
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(4096, 64), 2, [workspace.clone()]).unwrap(),
        );
        let socket = runtime.path().join("terminal.sock");
        let server = HostServer::bind(&socket, Arc::clone(&registry)).unwrap();
        let server_task = tokio::spawn(server.run());
        let client = HostClient::new(&socket);

        let started = client
            .request(&HostRequest::StartShell {
                workspace: workspace.clone(),
                size: TerminalSize::default(),
                allow_outside_roots: false,
            })
            .await
            .unwrap();
        let HostResponse::SessionStarted { session_id } = started else {
            panic!("a shell request must start a session, got {started:?}");
        };

        // It is a live pty, not merely a registry entry: ask the shell to print
        // its working directory and read it back off the screen.
        let typed = b"printf 'cwd:%s\\n' \"$PWD\"\n".to_vec();
        client
            .request(&HostRequest::Write {
                session_id,
                provenance: swarm_terminal::TerminalWriteProvenance::operator(None, &typed),
                bytes: typed,
            })
            .await
            .unwrap();

        let mut seen = String::new();
        for _ in 0..60 {
            if let HostResponse::Output { resume, .. } = client
                .request(&HostRequest::Read {
                    session_id,
                    after_sequence: None,
                })
                .await
                .unwrap()
                && let swarm_terminal::Resume::Snapshot { snapshot } = resume
            {
                seen = String::from_utf8_lossy(&snapshot.bytes).into_owned();
                if seen.contains("cwd:") {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(
            seen.contains("cwd:"),
            "the shell should answer as a live terminal; saw {seen:?}"
        );

        server_task.abort();
    }

    #[tokio::test]
    async fn client_reconnect_preserves_a_real_terminal_session() {
        let runtime = TempDir::new().unwrap();
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(4096, 64), 2, [workspace.clone()]).unwrap(),
        );
        let command = ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec![
                "-lc".into(),
                "printf before; read value; printf 'after:%s' \"$value\"".into(),
            ],
            working_directory: workspace,
        };
        let session = registry.spawn(&command, TerminalSize::default()).unwrap();
        let socket = runtime.path().join("terminal.sock");
        let server = HostServer::bind(&socket, Arc::clone(&registry)).unwrap();
        let server_task = tokio::spawn(server.run());

        let first_client = HostClient::new(&socket);
        assert!(matches!(
            first_client.request(&HostRequest::Ping).await.unwrap(),
            HostResponse::Pong {
                protocol_version: PROTOCOL_VERSION
            }
        ));
        drop(first_client);

        let replacement_client = HostClient::new(&socket);
        let sessions = replacement_client
            .request(&HostRequest::ListSessions)
            .await
            .unwrap();
        let HostResponse::Sessions { sessions } = sessions else {
            panic!("expected session list");
        };
        assert_eq!(sessions[0].session_id, session.id());

        replacement_client
            .request(&HostRequest::Write {
                session_id: session.id(),
                bytes: b"restart-proof\n".to_vec(),
                provenance: swarm_terminal::TerminalWriteProvenance::operator(
                    None,
                    b"restart-proof\n",
                ),
            })
            .await
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let response = replacement_client
                .request(&HostRequest::Read {
                    session_id: session.id(),
                    after_sequence: Some(0),
                })
                .await
                .unwrap();
            let HostResponse::Output {
                resume: Resume::Deltas { frames },
                ..
            } = response
            else {
                panic!("expected retained deltas");
            };
            let output = frames
                .into_iter()
                .flat_map(|frame| frame.bytes)
                .collect::<Vec<_>>();
            if String::from_utf8_lossy(&output).contains("after:restart-proof") {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for output"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        assert_single_content_free_write_audit(&replacement_client, session.id()).await;

        replacement_client
            .request(&HostRequest::Stop {
                session_id: session.id(),
            })
            .await
            .unwrap();
        server_task.abort();
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn continuation_failure_survives_ipc_reconnect_without_output_or_respawn() {
        let runtime = TempDir::new().unwrap();
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(4096, 64), 1, [workspace.clone()]).unwrap(),
        );
        let command = ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec![
                "-c".into(),
                "printf 'No conversation found to continue\\n'; exit 1".into(),
            ],
            working_directory: workspace,
        };
        let session = registry
            .spawn_provider_session(
                &command,
                TerminalSize::default(),
                false,
                Some(ProviderKind::ClaudeCode),
            )
            .unwrap();
        let ConversationRecoveryState::Attempt { attempt } =
            ConversationRecovery::new(None, true).state()
        else {
            panic!("expected Continue");
        };
        assert!(session.record_recovery_attempt(attempt));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while session.is_running().unwrap() || session.reader_running() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "fixture did not exit"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let socket = runtime.path().join("terminal.sock");
        let server = HostServer::bind(&socket, Arc::clone(&registry)).unwrap();
        let server_task = tokio::spawn(server.run());
        for _ in 0..2 {
            let client = HostClient::new(&socket);
            let response = client.request(&HostRequest::ListSessions).await.unwrap();
            let wire = serde_json::to_string(&response).unwrap();
            assert!(!wire.contains("No conversation found"));
            let HostResponse::Sessions { sessions } = response else {
                panic!("sessions");
            };
            assert_eq!(sessions.len(), 1);
            assert_eq!(sessions[0].session_id, session.id());
            assert_eq!(sessions[0].recovery_attempt, Some(attempt));
            assert!(!sessions[0].running);
            assert!(sessions[0].continuation_unavailable);
        }
        server_task.abort();
        let _ = server_task.await;
    }

    async fn wait_for_terminal_exit(session: &swarm_terminal::ProcessTerminalSession) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while session.is_running().unwrap() || session.reader_running() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "fixture did not exit"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn lost_recovery_acknowledgement_reuses_the_same_engine_successor() {
        let runtime = TempDir::new().unwrap();
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(4096, 64), 2, [workspace.clone()]).unwrap(),
        );
        let command = ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec![
                "-c".into(),
                "printf 'No conversation found to continue\\n'; exit 1".into(),
            ],
            working_directory: workspace,
        };
        let old = registry
            .spawn_provider_session(
                &command,
                TerminalSize::default(),
                false,
                Some(ProviderKind::ClaudeCode),
            )
            .unwrap();
        let ConversationRecoveryState::Attempt { attempt } =
            ConversationRecovery::new(None, true).state()
        else {
            panic!("attempt");
        };
        old.record_recovery_attempt(attempt);
        let fresh = ProviderCommand {
            arguments: vec!["-c".into(), "read value".into()],
            ..command
        };
        assert!(
            old.record_continuation_launch(
                swarm_terminal::FreshRecoveryLaunch::new(fresh, TerminalSize::default(), false)
                    .unwrap()
            )
        );
        wait_for_terminal_exit(&old).await;
        let socket = runtime.path().join("terminal.sock");
        let server = HostServer::bind(&socket, Arc::clone(&registry)).unwrap();
        let server_task = tokio::spawn(server.run());
        let request = HostRequest::RecoverContinuation {
            session_id: old.id(),
            attempt,
        };
        // Deliver the request but close before reading its acknowledgement.
        let mut lost = UnixStream::connect(&socket).await.unwrap();
        let mut payload = serde_json::to_vec(&request).unwrap();
        payload.push(b'\n');
        lost.write_all(&payload).await.unwrap();
        drop(lost);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while old.recovery_successor().is_none() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "request was not processed"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let successor = old.recovery_successor().unwrap();
        let replacement = HostClient::new(&socket);
        let HostResponse::SessionStarted { session_id } =
            replacement.request(&request).await.unwrap()
        else {
            panic!("successor");
        };
        assert_eq!(session_id, successor);
        let HostResponse::Sessions { sessions } = replacement
            .request(&HostRequest::ListSessions)
            .await
            .unwrap()
        else {
            panic!("sessions");
        };
        assert_eq!(sessions.len(), 2);
        let previous = sessions
            .iter()
            .find(|session| session.session_id == old.id())
            .unwrap();
        assert_eq!(
            previous.continuation_recovery,
            Some(
                swarm_terminal::ContinuationRecoveryOutcome::SessionCreated {
                    session_id: successor
                }
            )
        );
        let next = sessions
            .iter()
            .find(|session| session.session_id == successor)
            .unwrap();
        assert!(next.running);
        assert_eq!(
            next.recovery_attempt.unwrap().step,
            ConversationRecoveryStep::Fresh
        );
        assert!(registry.recent_write_audit(10).unwrap().is_empty());
        registry.stop(successor).unwrap();
        server_task.abort();
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn ipc_drain_status_is_atomic_with_session_creation() {
        let runtime = TempDir::new().unwrap();
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(4096, 64), 2, [workspace.clone()]).unwrap(),
        );
        let command = ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec!["-lc".into(), "sleep 5".into()],
            working_directory: workspace,
        };
        let session = registry.spawn(&command, TerminalSize::default()).unwrap();
        let socket = runtime.path().join("terminal.sock");
        let server = HostServer::bind(&socket, Arc::clone(&registry)).unwrap();
        let server_task = tokio::spawn(server.run());
        let client = HostClient::new(&socket);

        let HostResponse::HostStatus { status } =
            client.request(&HostRequest::BeginDrain).await.unwrap()
        else {
            panic!("begin drain must return host status");
        };
        assert!(status.draining);
        assert_eq!(status.running_sessions, 1);
        assert_eq!(status.retained_sessions, 1);
        assert_eq!(status.protocol_version, PROTOCOL_VERSION);
        assert_eq!(
            status.host_build_id.as_deref(),
            Some(worker_engine_build_id())
        );
        assert!(matches!(
            registry.spawn(&command, TerminalSize::default()),
            Err(swarm_terminal::SessionRegistryError::HostDraining)
        ));

        let HostResponse::HostStatus { status } =
            client.request(&HostRequest::CancelDrain).await.unwrap()
        else {
            panic!("cancel drain must return host status");
        };
        assert!(!status.draining);
        session.stop().unwrap();
        server_task.abort();
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn socket_directory_and_socket_are_private() {
        let runtime = TempDir::new().unwrap();
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry =
            Arc::new(SessionRegistry::new(JournalLimits::default(), 1, [workspace]).unwrap());
        let socket = runtime.path().join("private").join("terminal.sock");
        let server = HostServer::bind(&socket, registry).unwrap();

        assert_eq!(
            fs::metadata(socket.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&socket).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(server);
        assert!(!socket.exists());
    }

    #[tokio::test]
    async fn disconnected_wait_releases_its_connection_immediately() {
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(4096, 64), 1, [workspace.clone()]).unwrap(),
        );
        let command = ProviderCommand {
            executable: PathBuf::from("/bin/sh"),
            arguments: vec!["-lc".into(), "sleep 5".into()],
            working_directory: workspace,
        };
        let session = registry.spawn(&command, TerminalSize::default()).unwrap();
        let (mut client, server) = UnixStream::pair().unwrap();
        let connection = tokio::spawn(serve_connection(
            server,
            Arc::clone(&registry),
            Arc::from(build_version()),
            Arc::from(worker_engine_build_id()),
        ));
        let mut request = serde_json::to_vec(&HostRequest::Wait {
            session_id: session.id(),
            after_sequence: Some(0),
        })
        .unwrap();
        request.push(b'\n');
        client.write_all(&request).await.unwrap();
        drop(client);

        tokio::time::timeout(Duration::from_secs(1), connection)
            .await
            .expect("disconnected wait retained the host connection")
            .unwrap()
            .unwrap();
        session.stop().unwrap();
    }

    #[tokio::test]
    async fn symlink_runtime_directory_is_rejected_without_chmod() {
        let runtime = TempDir::new().unwrap();
        let target = runtime.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        let alias = runtime.path().join("alias");
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        let workspace = env::temp_dir().canonicalize().unwrap();
        let registry =
            Arc::new(SessionRegistry::new(JournalLimits::default(), 1, [workspace]).unwrap());

        assert!(matches!(
            HostServer::bind(alias.join("terminal.sock"), registry),
            Err(HostServerError::InsecureRuntimeDirectory(_))
        ));
        assert_eq!(
            fs::metadata(target).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

/// The settings file a Claude worker starts with.
///
/// THE PER-WORKER FILE IS DERIVED, NOT SENT. Swarm writes the allow rules of
/// the worker's system access level to `<worker>.settings.json`, beside the `<worker>.json`
/// MCP config this request already carries. Deriving it means no new field on
/// `StartClaude`, and therefore no protocol bump -- which matters because
/// `swarm-package` refuses to install a protocol change outright, so a new
/// field would have made this unshippable rather than merely awkward.
///
/// MERGED, NOT SUBSTITUTED. The generated file holds only those rules; the
/// operator's own settings must still apply, or a worker with one extra rule
/// would lose every permission it normally has. Claude reads one `--settings`
/// path, so the merge happens here. Approved commands are not among the rules:
/// the grant mod spends each one as it runs (ADR 0129).
///
/// Every failure falls back to the operator's global settings alone. A rule
/// that cannot be applied leaves the worker denied exactly as it is today,
/// which is the safe direction; refusing to start the worker would not be.
fn claude_settings_for(mcp_config: Option<&Path>) -> Option<PathBuf> {
    let global = std::env::var_os("SWARM_CLAUDE_SETTINGS_PATH")
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    let base = match mcp_config.and_then(worker_settings_beside) {
        Some(grants) => match merged_settings(global.as_deref(), &grants) {
            Ok(merged) => Some(merged),
            Err(error) => {
                eprintln!("swarm-terminal-host: could not apply the worker's allow rules: {error}");
                global
            }
        },
        None => global,
    };
    let Some(mcp_config) = mcp_config else {
        // ⚠️ SAYS SO, BECAUSE THE SILENCE HERE IS INDISTINGUISHABLE FROM THE BUG
        // IT CAUSES. This is the function whose job is installing the interview
        // capture hooks, and returning base skips them: the worker then runs
        // with no path from an operator answering in its terminal back to
        // Swarm. That exact failure cost three operator attempts on 2026-09-12
        // before anyone thought to ask what fed the capture, and nothing in the
        // run said why. The branch three lines below already prints when it
        // falls back; this one did not.
        //
        // Unreached on the real path today — every worker is launched with
        // --mcp-config, checked against all 15 live provider processes — so this
        // buys nothing now and everything on the day it fires.
        eprintln!(
            "swarm-terminal-host: no MCP configuration for this worker, so provider startup hooks \
             were not installed; preserving base settings and capturing no terminal interviews"
        );
        return base;
    };
    let remote_control = worker_remote_control_beside(Some(mcp_config));
    let authority = provider_settings::OperatorAuthority {
        queen_releases: operator_choice_beside(
            mcp_config,
            swarm_terminal::QUEEN_RELEASES_SETTING_KEY,
        ),
        task_reads: operator_choice_beside(mcp_config, swarm_terminal::TASK_READS_SETTING_KEY),
    };
    let result = std::env::current_exe()
        .map_err(|_| "helper executable unavailable".to_owned())
        .and_then(|executable| {
            provider_settings::startup_settings(
                base.as_deref(),
                mcp_config,
                &executable,
                remote_control,
                authority,
            )
        });
    if let Ok(path) = result {
        Some(path)
    } else {
        eprintln!(
            "swarm-terminal-host: provider startup hook unavailable; preserving base settings"
        );
        base
    }
}

/// Swarm's grant mod for this worker, which lets it run a command the operator
/// granted in the session that asked (ADR 0129).
///
/// A worker that cannot have it still starts: its commands then go through
/// its permission checks exactly as they would with no grant, which is the
/// safe direction, and the failure is said rather than left silent.
fn claude_grant_mod_for(mcp_config: Option<&Path>) -> Option<PathBuf> {
    let mcp_config = mcp_config?;
    let written = std::env::current_exe()
        .map_err(|_| "helper executable unavailable".to_owned())
        .and_then(|executable| provider_settings::grant_mod(mcp_config, &executable));
    match written {
        Ok(folder) => Some(folder),
        Err(error) => {
            eprintln!(
                "swarm-terminal-host: grant mod unavailable ({error}); this worker's approved commands will not be granted"
            );
            None
        }
    }
}

/// The model this worker was assigned, if any, from the file the API writes.
///
/// ⚠️ THE HOST DOES NOT KNOW A QUEEN FROM A REPOSITORY WORKER, and should not
/// have to. It is a separate process started with a workspace and a config
/// path; roles live in the API's store. So the API decides WHO gets a model and
/// writes it beside the worker's config, and this only relays it to the launch
/// argument. No protocol change, which matters because `swarm-package` refuses
/// a protocol bump outright and one here would have made this unshippable.
///
/// Read from the same file the allow rules come from, but read SEPARATELY: the
/// merge refuses a file that lists no rules, and a file carrying only a model
/// lists none. Folding this into that path would have inherited the exact
/// discard that made the first attempt fail silently.
fn worker_model_beside(mcp_config: Option<&Path>) -> Option<String> {
    let settings = mcp_config.and_then(worker_settings_beside)?;
    let document = provider_settings::read_settings(&settings).ok()?;
    let model = document.get("model")?.as_str()?.trim();
    (!model.is_empty()).then(|| model.to_owned())
}

/// Whether this worker connects to Remote Control, from the file the API writes
/// (ADR 0122).
///
/// Read separately for the reason `worker_model_beside` is: the merge refuses
/// a file that lists no rules, and most workers list none. Absent
/// when an older API wrote no choice, which leaves Claude's own default alone.
fn worker_remote_control_beside(mcp_config: Option<&Path>) -> Option<bool> {
    let settings = mcp_config.and_then(worker_settings_beside)?;
    let document = provider_settings::read_settings(&settings).ok()?;
    document.get("remoteControlAtStartup")?.as_bool()
}

/// Whether the operator turned on one authority setting, "Queen releases
/// reviewed work" (ADR 0131) or "Workers read production for their task" (ADR
/// 0146), from the file the API writes. Anything but an explicit `true` is
/// off, so an older API that wrote nothing leaves the worker as it was.
fn operator_choice_beside(mcp_config: &Path, key: &str) -> bool {
    worker_settings_beside(mcp_config)
        .and_then(|settings| provider_settings::read_settings(&settings).ok())
        .and_then(|document| document.get(key)?.as_bool())
        .unwrap_or(false)
}

/// `<worker>.json` -> `<worker>.settings.json`, when that file exists.
fn worker_settings_beside(mcp_config: &Path) -> Option<PathBuf> {
    let stem = mcp_config.file_stem()?.to_str()?;
    let candidate = mcp_config.with_file_name(format!("{stem}.settings.json"));
    candidate.is_file().then_some(candidate)
}

/// `<worker>.json` -> `<worker>.skills`, Swarm's own plugin for this worker
/// (ADR 0191), when that folder holds one.
///
/// The API writes it before each start, manifest last, so a folder without
/// a manifest is one it is still writing or never finished: the worker
/// starts without it rather than with a half-written plugin.
fn skills_plugin_beside(mcp_config: &Path) -> Option<PathBuf> {
    let candidate = mcp_config.with_extension(swarm_terminal::SKILLS_PLUGIN_EXTENSION);
    candidate
        .join(".claude-plugin/plugin.json")
        .is_file()
        .then_some(candidate)
}

/// Writes one file holding the operator's settings with the worker's allow
/// rules folded in.
fn merged_settings(global: Option<&Path>, grants: &Path) -> Result<PathBuf, String> {
    let mut document = match global {
        Some(path) => provider_settings::read_settings(path)?,
        None => serde_json::json!({}),
    };
    let granted = provider_settings::read_settings(grants)?;
    let extra = granted
        .get("permissions")
        .and_then(|permissions| permissions.get("allow"))
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    if extra.is_empty() {
        return Err("the worker's settings list no allow rules".into());
    }
    // APPENDED TO allow, and nothing else is touched. A deny rule the operator
    // wrote still denies: this widens one list by the rules of the level they
    // chose and leaves every other decision they made alone.
    let permissions = document
        .as_object_mut()
        .ok_or("settings are not an object")?
        .entry("permissions")
        .or_insert_with(|| serde_json::json!({}));
    let allow = permissions
        .as_object_mut()
        .ok_or("permissions are not an object")?
        .entry("allow")
        .or_insert_with(|| serde_json::json!([]));
    let allow = allow.as_array_mut().ok_or("allow is not an array")?;
    for rule in extra {
        if !allow.contains(&rule) {
            allow.push(rule);
        }
    }
    let target = grants.with_extension("merged.json");
    let payload = serde_json::to_vec_pretty(&document).map_err(|error| error.to_string())?;
    fs::write(&target, payload).map_err(|error| error.to_string())?;
    fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| error.to_string())?;
    Ok(target)
}

#[cfg(test)]
mod grant_settings_tests {
    use super::{merged_settings, skills_plugin_beside, worker_settings_beside};

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("swarm-grant-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// The grant is found beside the MCP config, which is how it travels
    /// without a protocol field.
    #[test]
    fn the_grant_file_is_derived_from_the_mcp_config_path() {
        let root = scratch("derive");
        let mcp = root.join("worker-7.json");
        std::fs::write(&mcp, "{}").unwrap();
        assert_eq!(worker_settings_beside(&mcp), None, "absent means no grants");
        let grants = root.join("worker-7.settings.json");
        std::fs::write(&grants, "{}").unwrap();
        assert_eq!(worker_settings_beside(&mcp), Some(grants));
    }

    /// ADR 0191: Swarm's skills are found beside the MCP config, the same way,
    /// and only once the folder holds a plugin's manifest.
    #[test]
    fn the_skills_plugin_is_derived_from_the_mcp_config_path_once_it_has_a_manifest() {
        let root = scratch("skills");
        let mcp = root.join("worker-7.json");
        std::fs::write(&mcp, "{}").unwrap();
        assert_eq!(skills_plugin_beside(&mcp), None, "absent means no skills");
        let folder = root.join("worker-7.skills");
        std::fs::create_dir_all(folder.join("skills/task")).unwrap();
        std::fs::write(
            folder.join("skills/task/SKILL.md"),
            "---\nname: task\n---\n",
        )
        .unwrap();
        assert_eq!(
            skills_plugin_beside(&mcp),
            None,
            "a folder with no manifest is not a plugin Claude can load"
        );
        std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
        std::fs::write(folder.join(".claude-plugin/plugin.json"), "{}").unwrap();
        assert_eq!(skills_plugin_beside(&mcp), Some(folder));
    }

    /// THE OPERATOR'S OWN SETTINGS SURVIVE. A worker with one approved command
    /// must not lose every permission it normally has, and a deny rule they
    /// wrote must still deny.
    #[test]
    fn merging_adds_the_grant_and_keeps_everything_else() {
        let root = scratch("merge");
        let global = root.join("global.json");
        std::fs::write(
            &global,
            r#"{"permissions":{"allow":["Edit"],"deny":["Bash(rm:*)"]}}"#,
        )
        .unwrap();
        let grants = root.join("w.settings.json");
        std::fs::write(&grants, r#"{"permissions":{"allow":["Bash(echo one)"]}}"#).unwrap();

        let merged = merged_settings(Some(&global), &grants).unwrap();
        let document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(merged).unwrap()).unwrap();
        let allow = document["permissions"]["allow"].as_array().unwrap();
        assert!(
            allow.iter().any(|rule| rule == "Edit"),
            "kept the operator's own rule"
        );
        assert!(
            allow.iter().any(|rule| rule == "Bash(echo one)"),
            "added the grant"
        );
        assert_eq!(
            document["permissions"]["deny"].as_array().unwrap().len(),
            1,
            "a deny rule the operator wrote still denies"
        );
    }

    /// An empty grant file is an error, not an empty allow list that silently
    /// replaces the operator's settings with nothing.
    #[test]
    fn a_grant_file_listing_nothing_is_refused_rather_than_applied() {
        let root = scratch("empty");
        let grants = root.join("w.settings.json");
        std::fs::write(&grants, r#"{"permissions":{"allow":[]}}"#).unwrap();
        assert!(merged_settings(None, &grants).is_err());
    }
}

#[cfg(test)]
mod worker_model_tests {
    use super::*;

    /// ⚠️ THE WHOLE CHAIN, BECAUSE EVERY LAYER PASSED ITS OWN TEST LAST TIME.
    ///
    /// The first attempt had a green test for the API writing the file and no
    /// test that anything read it. Each half was correct and the feature did
    /// nothing. This joins them: a model written beside a worker config comes
    /// out the other end as a launch argument on the real constructed command.
    #[test]
    fn a_model_beside_the_config_ends_up_on_the_launched_command() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("worker.json");
        std::fs::write(&config, "{}").unwrap();
        std::fs::write(
            directory.path().join("worker.settings.json"),
            r#"{"model":"sonnet"}"#,
        )
        .unwrap();

        let model = worker_model_beside(Some(&config));
        let command = swarm_terminal::ClaudeCodeAdapter
            .command_for_with_configuration(
                Path::new("/workspace"),
                ClaudeConversationStart::Continue,
                Some(&config),
                None,
                &[],
                model.as_deref(),
            )
            .unwrap();

        let position = command
            .arguments
            .iter()
            .position(|argument| argument == "--model")
            .expect("the model must survive the whole chain to the command");
        assert_eq!(command.arguments[position + 1], "sonnet");
    }

    /// ⚠️ THE LAYER THE FIRST ATTEMPT'S VALUE DIED IN.
    ///
    /// That version wrote `model` into this very file and it never reached the
    /// provider, for two separate reasons in one function: `merged_settings`
    /// copies only `permissions.allow` out of it, and it REFUSES the file
    /// outright when no commands are listed -- which a file carrying only a
    /// model does not list. So this reads the model on its own path, and the
    /// test asserts the read rather than trusting the merge.
    #[test]
    fn a_model_written_beside_a_worker_config_is_found_even_with_no_grants() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("worker.json");
        std::fs::write(&config, "{}").unwrap();
        // Only a model. No permissions block at all -- exactly the shape the
        // grant merge rejects.
        std::fs::write(
            directory.path().join("worker.settings.json"),
            r#"{"model":"sonnet"}"#,
        )
        .unwrap();

        assert_eq!(
            worker_model_beside(Some(&config)).as_deref(),
            Some("sonnet"),
        );
    }

    #[test]
    fn a_worker_with_no_settings_file_or_no_model_reports_none() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("worker.json");
        std::fs::write(&config, "{}").unwrap();

        // No settings file beside it at all.
        assert_eq!(worker_model_beside(Some(&config)), None);

        // A settings file that carries grants but names no model must not
        // invent one, or every worker with an approved command would be
        // silently moved onto a model nobody chose.
        std::fs::write(
            directory.path().join("worker.settings.json"),
            r#"{"permissions":{"allow":["Bash(ls:*)"]}}"#,
        )
        .unwrap();
        assert_eq!(worker_model_beside(Some(&config)), None);

        // And a blank one is absent, not an empty model the provider rejects.
        std::fs::write(
            directory.path().join("worker.settings.json"),
            r#"{"model":"  "}"#,
        )
        .unwrap();
        assert_eq!(worker_model_beside(Some(&config)), None);
    }

    #[test]
    fn the_remote_control_choice_is_read_only_when_the_api_wrote_one() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("worker.json");
        std::fs::write(&config, "{}").unwrap();
        assert_eq!(worker_remote_control_beside(Some(&config)), None);

        let settings = directory.path().join("worker.settings.json");
        std::fs::write(&settings, r#"{"model":"sonnet"}"#).unwrap();
        assert_eq!(worker_remote_control_beside(Some(&config)), None);

        std::fs::write(&settings, r#"{"remoteControlAtStartup":false}"#).unwrap();
        assert_eq!(worker_remote_control_beside(Some(&config)), Some(false));
        std::fs::write(&settings, r#"{"remoteControlAtStartup":true}"#).unwrap();
        assert_eq!(worker_remote_control_beside(Some(&config)), Some(true));
    }

    /// ADR 0131 and ADR 0146: only an explicit yes from the API turns a rule
    /// on, and each setting is read under its own key.
    #[test]
    fn queen_releases_only_when_the_api_wrote_yes() {
        for (key, other) in [
            (
                swarm_terminal::QUEEN_RELEASES_SETTING_KEY,
                swarm_terminal::TASK_READS_SETTING_KEY,
            ),
            (
                swarm_terminal::TASK_READS_SETTING_KEY,
                swarm_terminal::QUEEN_RELEASES_SETTING_KEY,
            ),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let config = directory.path().join("worker.json");
            std::fs::write(&config, "{}").unwrap();
            assert!(!operator_choice_beside(&config, key));

            let settings = directory.path().join("worker.settings.json");
            for (written, expected) in [
                (serde_json::json!({"model": "sonnet"}), false),
                (serde_json::json!({ key: "true" }), false),
                (serde_json::json!({ key: false }), false),
                (serde_json::json!({ other: true }), false),
                (serde_json::json!({ key: true }), true),
            ] {
                std::fs::write(&settings, written.to_string()).unwrap();
                assert_eq!(
                    operator_choice_beside(&config, key),
                    expected,
                    "{key}: {written}"
                );
            }
        }
    }
}

#[cfg(test)]
mod conversation_oracle_tests {
    /// No transcripts to fall back to, which is what these tests are about:
    /// the choice made from the pin alone.
    fn no_candidates() -> Vec<ProviderConversationId> {
        Vec::new()
    }

    use super::*;
    use swarm_engine_types::ProviderConversationId;

    fn pinned() -> ProviderConversationId {
        ProviderConversationId::new()
    }

    fn probe_child(script: &str) -> std::process::Child {
        Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    #[test]
    fn bounded_probe_reads_small_failure_and_reaps_the_child() {
        let mut child = probe_child("printf 'No conversation found with session ID' >&2; exit 1");
        assert_eq!(
            read_conversation_probe(&mut child, Duration::from_secs(2)).as_deref(),
            Some("No conversation found with session ID")
        );
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn success_is_not_evidence_of_a_missing_conversation() {
        let mut child = probe_child("printf 'No conversation found with session ID' >&2; exit 0");
        assert!(read_conversation_probe(&mut child, Duration::from_secs(2)).is_none());
    }

    #[test]
    fn unbounded_probe_output_is_unknown_and_the_child_is_stopped() {
        let mut child = probe_child(
            "while :; do printf '0123456789012345678901234567890123456789012345678901234567890123456789' >&2; done",
        );
        assert!(read_conversation_probe(&mut child, Duration::from_secs(2)).is_none());
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn silent_probe_times_out_and_is_reaped() {
        let mut child = probe_child("exec sleep 60");
        assert!(read_conversation_probe(&mut child, Duration::from_millis(20)).is_none());
        assert!(child.try_wait().unwrap().is_some());
    }

    /// The whole point: Claude's answer decides, not a file Swarm looked for.
    #[test]
    fn missing_exact_conversation_attempts_native_continue_before_fresh() {
        let session_id = pinned();
        assert_eq!(
            conversation_claude_can_open(
                ClaudeConversationStart::Resume { session_id },
                |_| true,
                no_candidates,
            )
            .conversation,
            ClaudeConversationStart::Continue,
            "missing exact context must not skip native continuation or reuse the pin for fresh context"
        );
    }

    #[test]
    fn missing_context_fallback_keeps_provider_configuration_and_probes_once() {
        let calls = std::cell::Cell::new(0);
        let session_id = pinned();
        let start = conversation_claude_can_open(
            ClaudeConversationStart::Resume { session_id },
            |requested| {
                assert_eq!(requested, session_id);
                calls.set(calls.get() + 1);
                true
            },
            no_candidates,
        );
        let attempt = start
            .recovery_attempt
            .expect("fallback carries its attempt");
        assert_eq!(attempt.number, 2);
        assert_eq!(attempt.step, ConversationRecoveryStep::Continue);
        let command = ClaudeCodeAdapter
            .command_for_with_configuration(
                Path::new("/workspace"),
                start.conversation,
                Some(Path::new("/state/worker.json")),
                Some(Path::new("/state/settings.json")),
                &[],
                None,
            )
            .unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(
            command.arguments,
            [
                "--continue",
                "--mcp-config",
                "/state/worker.json",
                "--strict-mcp-config",
                "--settings",
                "/state/settings.json",
            ]
        );
    }

    /// ⚠️ THE ASYMMETRY, AND IT IS THE SAFETY PROPERTY. Anything other than an
    /// explicit "no such conversation" resumes: the binary missing, a timeout, an
    /// error nobody has seen before. Reusing a pinned id Claude still holds is
    /// the failure being removed, so silence must never be read as permission.
    #[test]
    fn anything_short_of_an_explicit_no_still_resumes() {
        let session_id = pinned();
        assert_eq!(
            conversation_claude_can_open(
                ClaudeConversationStart::Resume { session_id },
                |_| false,
                no_candidates,
            )
            .conversation,
            ClaudeConversationStart::Resume { session_id },
            "an unanswered question is not an answer"
        );
    }

    #[test]
    fn ordinary_resume_and_continue_carry_verifiable_attempt_identity() {
        let conversation = pinned();
        for (start, expected_step, via_continue) in [
            (
                ClaudeConversationStart::Resume {
                    session_id: conversation,
                },
                ConversationRecoveryStep::Exact { conversation },
                false,
            ),
            (
                ClaudeConversationStart::Continue,
                ConversationRecoveryStep::Continue,
                true,
            ),
        ] {
            let selection = conversation_claude_can_open(start, |_| false, no_candidates);
            assert_eq!(selection.conversation, start);
            let attempt = selection
                .recovery_attempt
                .expect("every recovery start has provenance");
            assert_eq!(attempt.number, 1);
            assert_eq!(attempt.step, expected_step);
            let mut recovery = ConversationRecovery::from_attempt(attempt).unwrap();
            let session = WorkerSessionId::new();
            assert!(recovery.observe_provider_start(
                session,
                session,
                attempt,
                swarm_engine_types::ProviderSessionStartKind::Resumed,
                conversation,
            ));
            assert_eq!(
                recovery.state(),
                ConversationRecoveryState::Restored {
                    conversation,
                    via_continue
                }
            );
        }
    }

    /// The weekly rotation (ADR 0160): Claude holds the conversation being
    /// forked, so the fork is launched as asked, and it is not a recovery.
    #[test]
    fn a_fork_from_a_conversation_claude_holds_goes_ahead() {
        let from = pinned();
        let session_id = pinned();
        let asked = std::cell::RefCell::new(Vec::new());
        let selection = conversation_claude_can_open(
            ClaudeConversationStart::Fork { from, session_id },
            |id| {
                asked.borrow_mut().push(id);
                false
            },
            || panic!("a fork from a conversation Claude holds lists nothing"),
        );
        assert_eq!(
            selection.conversation,
            ClaudeConversationStart::Fork { from, session_id }
        );
        assert!(selection.recovery_attempt.is_none());
        assert_eq!(*asked.borrow(), vec![from]);
    }

    /// Queen's condition: a fork that cannot happen resumes instead, through
    /// the same ladder as a pin Claude cannot open, and `from` is asked about
    /// once, not twice.
    #[test]
    fn a_fork_from_a_conversation_claude_cannot_open_resumes_what_it_can() {
        let from = pinned();
        let newest = pinned();
        let asked = std::cell::RefCell::new(Vec::new());
        let selection = conversation_claude_can_open(
            ClaudeConversationStart::Fork {
                from,
                session_id: pinned(),
            },
            |id| {
                asked.borrow_mut().push(id);
                id != newest
            },
            || vec![from, newest],
        );
        assert_eq!(
            selection.conversation,
            ClaudeConversationStart::Resume { session_id: newest }
        );
        assert!(
            selection.recovery_attempt.is_some(),
            "the resume is a recovery, so its outcome moves the pin"
        );
        assert_eq!(*asked.borrow(), vec![from, newest]);
    }

    #[test]
    fn deliberate_new_context_is_not_labeled_as_recovery() {
        let selection = conversation_claude_can_open(
            ClaudeConversationStart::New {
                session_id: pinned(),
            },
            |_| panic!("new context must not be probed"),
            no_candidates,
        );
        assert!(selection.recovery_attempt.is_none());
    }

    /// The oracle is asked about a resume and nothing else. A worker starting a
    /// genuinely new conversation must not pay a second of startup to be told
    /// what the caller already knows.
    #[test]
    fn a_new_conversation_and_a_continue_are_never_put_to_claude() {
        let session_id = pinned();
        let asked = std::cell::Cell::new(false);
        let spy = |_| {
            asked.set(true);
            true
        };
        assert_eq!(
            conversation_claude_can_open(
                ClaudeConversationStart::New { session_id },
                spy,
                no_candidates,
            )
            .conversation,
            ClaudeConversationStart::New { session_id }
        );
        assert_eq!(
            conversation_claude_can_open(ClaudeConversationStart::Continue, spy, no_candidates)
                .conversation,
            ClaudeConversationStart::Continue
        );
        assert!(
            !asked.get(),
            "neither case has a pinned conversation to ask about"
        );
    }
}
