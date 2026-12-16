//! Bounded command-hook transport. This does not reconcile durable state.
//!
//! Silent, with one exception: the worker's own after-batch hook prints the
//! text the engine held for it (ADR 0305).
use std::{
    env,
    io::{self, Read, Write},
    os::fd::AsFd,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use swarm_engine_types::WorkerSessionId;
use swarm_terminal::{
    HostClient, HostRequest, HostResponse, MAX_PROVIDER_LIFECYCLE_BYTES,
    ProviderLifecycleCapability, default_terminal_socket_path, read_claude_session_start,
};

const DEADLINE: Duration = Duration::from_secs(3);
const STARTUP_PROTOCOL: u16 = 20;

fn unavailable() -> io::Error {
    io::Error::other("provider startup evidence unavailable")
}

fn identity(
    session: &str,
    secret: &str,
) -> io::Result<(WorkerSessionId, ProviderLifecycleCapability)> {
    let session = session.parse().map_err(|_| unavailable())?;
    if secret.len() != 64 || !secret.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(unavailable());
    }
    let mut capability = [0; 32];
    for (index, byte) in capability.iter_mut().enumerate() {
        *byte =
            u8::from_str_radix(&secret[index * 2..index * 2 + 2], 16).map_err(|_| unavailable())?;
    }
    Ok((session, ProviderLifecycleCapability(capability)))
}

// Do not use Tokio stdin: its blocking read cannot be canceled on timeout and
// can keep runtime shutdown waiting forever when the provider holds stdin open.
// This helper exclusively owns stdin. Poll bounds each read without changing
// shared file-description flags inherited from the provider.
pub(crate) fn read_input(
    input: &mut (impl Read + AsFd),
    deadline: Instant,
    limit: usize,
) -> io::Result<Vec<u8>> {
    let mut result = Vec::new();
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(unavailable)?;
        let timeout = PollTimeout::try_from(remaining).map_err(|_| unavailable())?;
        let mut descriptors = [PollFd::new(input.as_fd(), PollFlags::POLLIN)];
        let ready = poll(&mut descriptors, timeout).map_err(|_| unavailable())?;
        if ready == 0 {
            return Err(unavailable());
        }
        let flags = descriptors[0].revents().ok_or_else(unavailable)?;
        if flags.intersects(PollFlags::POLLERR | PollFlags::POLLNVAL) {
            return Err(unavailable());
        }
        let mut buffer = [0; 4096];
        let room = buffer.len().min(limit + 1 - result.len());
        let count = input.read(&mut buffer[..room]).map_err(|_| unavailable())?;
        if count == 0 {
            return Ok(result);
        }
        result.extend_from_slice(&buffer[..count]);
        if result.len() > limit {
            return Err(unavailable());
        }
    }
}

pub async fn run(resume_end: bool) -> io::Result<()> {
    run_mode(resume_end, false).await
}

pub async fn run_interview() -> io::Result<()> {
    run_mode(false, true).await
}

/// Forwards one turn hook (ADR 0123) as the compact form, never Claude's input.
///
/// Reads up to 8 MiB because a `Stop` carries the whole final answer and a
/// `UserPromptSubmit` the whole prompt. A hook that says nothing about the turn
/// is not an error: there is nothing to deliver. Prints nothing, ever, because
/// what a `UserPromptSubmit` hook prints is added to the prompt.
pub async fn run_turn() -> io::Result<()> {
    let deadline = Instant::now() + DEADLINE;
    let (session_id, capability) = identity(
        &env::var("SWARM_PROVIDER_SESSION").map_err(|_| unavailable())?,
        &env::var("SWARM_PROVIDER_START_CAPABILITY").map_err(|_| unavailable())?,
    )?;
    let descriptor = io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| unavailable())?;
    let input = read_input(
        &mut std::fs::File::from(descriptor),
        deadline,
        swarm_terminal::MAX_PROVIDER_TURN_INPUT_BYTES,
    )?;
    let Some(payload) = swarm_terminal::read_claude_turn_event(&input)
        .as_ref()
        .and_then(swarm_terminal::compact_turn_payload)
    else {
        return Ok(());
    };
    let socket = env::var_os("SWARM_TERMINAL_SOCKET")
        .map_or_else(default_terminal_socket_path, PathBuf::from);
    let request = HostRequest::ProviderInterview {
        session_id,
        capability,
        ticket: None,
        payload: swarm_terminal::NativeInterviewPayload(payload),
    };
    send_until(&HostClient::new(socket), &request, deadline)
        .await
        .map(|_| ())
}

/// Forwards the plan's usage from Claude's status line (ADR 0238).
///
/// Claude runs this after each assistant message. Prints nothing, so the
/// worker's status line stays empty, and forwards only the compact reading:
/// the windows, and the signed-in account's email and plan name. An input
/// with no `rate_limits` yet is not an error; there is nothing to deliver.
pub async fn run_status_line() -> io::Result<()> {
    let deadline = Instant::now() + DEADLINE;
    let (session_id, capability) = identity(
        &env::var("SWARM_PROVIDER_SESSION").map_err(|_| unavailable())?,
        &env::var("SWARM_PROVIDER_START_CAPABILITY").map_err(|_| unavailable())?,
    )?;
    let descriptor = io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| unavailable())?;
    let input = read_input(
        &mut std::fs::File::from(descriptor),
        deadline,
        swarm_terminal::MAX_STATUS_LINE_INPUT_BYTES,
    )?;
    let read_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .ok_or_else(unavailable)?;
    let Some(payload) = swarm_terminal::read_claude_status_line(&input, read_at, claude_account())
        .as_ref()
        .and_then(swarm_terminal::compact_turn_payload)
    else {
        return Ok(());
    };
    let socket = env::var_os("SWARM_TERMINAL_SOCKET")
        .map_or_else(default_terminal_socket_path, PathBuf::from);
    let request = HostRequest::ProviderInterview {
        session_id,
        capability,
        ticket: None,
        payload: swarm_terminal::NativeInterviewPayload(payload),
    };
    send_until(&HostClient::new(socket), &request, deadline)
        .await
        .map(|_| ())
}

/// The account Claude is signed in to, from Claude's own config file where
/// Claude keeps it: in `CLAUDE_CONFIG_DIR` when that is set, else in the home
/// directory. This runs as Claude's child, so it sees the file Claude does.
/// An unreadable or oversized file leaves the account unnamed.
fn claude_account() -> swarm_terminal::ClaudeAccount {
    let path = env::var_os("CLAUDE_CONFIG_DIR")
        .or_else(|| env::var_os("HOME"))
        .map(|directory| PathBuf::from(directory).join(".claude.json"));
    let mut bytes = Vec::new();
    let read = path.map(|path| {
        std::fs::File::open(path).and_then(|file| {
            file.take(swarm_terminal::MAX_CLAUDE_CONFIG_BYTES + 1)
                .read_to_end(&mut bytes)
        })
    });
    if !matches!(read, Some(Ok(_))) || bytes.len() as u64 > swarm_terminal::MAX_CLAUDE_CONFIG_BYTES
    {
        return swarm_terminal::ClaudeAccount::default();
    }
    swarm_terminal::read_claude_account(&bytes)
}

async fn run_mode(resume_end: bool, interview: bool) -> io::Result<()> {
    // SessionEnd has a provider-owned 1.5-second budget. Finish within one
    // second rather than extending that budget or keeping shutdown waiting.
    let deadline = Instant::now()
        + if resume_end {
            Duration::from_secs(1)
        } else {
            DEADLINE
        };
    let (session_id, capability) = identity(
        &env::var("SWARM_PROVIDER_SESSION").map_err(|_| unavailable())?,
        &env::var("SWARM_PROVIDER_START_CAPABILITY").map_err(|_| unavailable())?,
    )?;
    // Read the descriptor directly: StdinLock's internal buffering could consume
    // bytes which a subsequent descriptor poll would no longer see.
    let descriptor = io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| unavailable())?;
    let input = read_input(
        &mut std::fs::File::from(descriptor),
        deadline,
        MAX_PROVIDER_LIFECYCLE_BYTES,
    )?;
    let socket = env::var_os("SWARM_TERMINAL_SOCKET")
        .map_or_else(default_terminal_socket_path, PathBuf::from);
    let client = HostClient::new(socket);
    // Only the worker's own batch takes held text: a subagent's carries
    // `agent_id`, and text handed to it would never reach the worker.
    let taker = (interview && swarm_terminal::is_worker_tool_batch(&input))
        .then(|| (session_id, capability.clone()));
    let request = if interview {
        HostRequest::ProviderInterview {
            session_id,
            capability,
            ticket: None,
            payload: swarm_terminal::NativeInterviewPayload(
                String::from_utf8(input).map_err(|_| unavailable())?,
            ),
        }
    } else if resume_end {
        HostRequest::ProviderResumeEnd {
            session_id,
            capability,
            previous: swarm_terminal::read_claude_resume_end(&input).ok_or_else(unavailable)?,
        }
    } else {
        HostRequest::ProviderSessionStart {
            session_id,
            capability,
            observation: read_claude_session_start(&input).ok_or_else(unavailable)?,
        }
    };
    if let Some(output) = forward_and_take(&client, &request, taker, deadline).await? {
        // Claude reads what a hook prints once it exits 0, and attaches it to
        // the batch's results. The text is taken: failing to print it now is
        // this hook's own failure, so it says so.
        let mut stdout = io::stdout().lock();
        stdout.write_all(output.as_bytes())?;
        stdout.flush()?;
    }
    Ok(())
}

/// Forwards the hook, then, for the worker's own batch on an engine that holds
/// text (protocol 20), takes what is held and returns what to print (ADR
/// 0305).
///
/// Taking comes after a delivered forward, never before: a hook that fails
/// exits non-zero, and Claude ignores what such a hook prints. A take that
/// fails or finds nothing prints nothing, and the forward still succeeded.
async fn forward_and_take(
    client: &HostClient,
    request: &HostRequest,
    taker: Option<(WorkerSessionId, ProviderLifecycleCapability)>,
    deadline: Instant,
) -> io::Result<Option<String>> {
    let protocol = send_until(client, request, deadline).await?;
    let Some((session_id, capability)) =
        taker.filter(|_| swarm_terminal::supports_turn_context(protocol))
    else {
        return Ok(None);
    };
    let take = HostRequest::TakeTurnContext {
        session_id,
        capability,
    };
    Ok(
        match tokio::time::timeout_at(deadline.into(), client.request(&take)).await {
            Ok(Ok(HostResponse::TurnContext { text: Some(text) })) => {
                Some(swarm_terminal::turn_context_hook_output(&text))
            }
            _ => None,
        },
    )
}

/// Delivers `request`, and says which protocol the engine speaks.
async fn send_until(
    client: &HostClient,
    request: &HostRequest,
    deadline: Instant,
) -> io::Result<u16> {
    tokio::time::timeout_at(deadline.into(), send(client, request))
        .await
        .map_err(|_| unavailable())?
}

async fn send(client: &HostClient, request: &HostRequest) -> io::Result<u16> {
    // Unknown newer protocols are not presumed compatible. Never send secrets
    // in a speculative request to an older host during a rolling update.
    let protocol = match client.request(&HostRequest::Ping).await {
        Ok(HostResponse::Pong { protocol_version })
            if supports_request(protocol_version, request) =>
        {
            protocol_version
        }
        _ => return Err(unavailable()),
    };
    // PreToolUse admission requires a round trip before the input window opens.
    // If a timed-out helper never receives its ticket it cannot admit a delayed
    // callback after the provider has already accepted input.
    let admitted;
    let request = if let HostRequest::ProviderInterview {
        session_id,
        capability,
        payload,
        ticket: None,
    } = request
        && swarm_terminal::read_claude_interview(payload.0.as_bytes()).is_some_and(|observation| {
            observation.phase == swarm_terminal::NativeInterviewPhase::Requested
        }) {
        let prepared = HostRequest::PrepareNativeInterview {
            session_id: *session_id,
            capability: capability.clone(),
            payload: payload.clone(),
        };
        let Ok(HostResponse::NativeInterviewPrepared { ticket }) = client.request(&prepared).await
        else {
            return Err(unavailable());
        };
        admitted = HostRequest::ProviderInterview {
            session_id: *session_id,
            capability: capability.clone(),
            payload: payload.clone(),
            ticket: Some(ticket),
        };
        &admitted
    } else {
        request
    };
    // ⚠️ THE HOOK IS A COURIER, NOT A JUDGE, and treating the host's verdict as
    // the hook's failure printed an error into every worker's terminal.
    //
    // PostToolBatch carries no tool matcher — a batch is not one tool — so it
    // fires after EVERY tool call, and almost none of them are interviews. The
    // host declines those, correctly. Returning Err for a decline made Claude
    // print "PostToolBatch hook error / Failed with non-blocking status code"
    // each time: measured in one worker's own scrollback on 2026-09-12, 4303
    // mentions of PostToolBatch and 2364 hook errors, all of them this.
    //
    // The operator reported that error line repeatedly while we were hunting an
    // unrelated bug, and it was noise I had introduced in 0ec42b33.
    //
    // Delivery is the hook's job and it succeeded. Whether the evidence is
    // usable is the host's business, and since 13aa4769 and 8b43e01a the host
    // NAMES its refusal in the journal — so nothing is lost by being quiet here.
    // A genuine failure to deliver still errors, because that is the hook's own.
    // Delivered is the success condition, whatever the host decided about it.
    client
        .request(request)
        .await
        .map(|_| protocol)
        .map_err(|_| unavailable())
}

// Startup/resume evidence already existed in16. A replaced helper must retain
// those callbacks while the independent engine still runs16. Only the new native
// interview handshake requires17; future unknown protocols remain unsupported.
// Protocol 18 changed nothing a helper sends: a 17 engine still takes all of it
// and reads less of a turn report, so the reload that stages 18 leaves the
// running engine's turn reports working until the engine is swapped.
// Protocol 19 changed nothing a helper sends either: a fork was already
// reported as one. What changed is that the engine launches a fork and takes
// that report as its startup (ADR 0160).
// Protocol 20 changed nothing an older engine is sent either. A helper asks for
// held text only after a worker's own batch, and only of an engine that says
// 20 (ADR 0305).
fn supports_request(protocol: u16, request: &HostRequest) -> bool {
    (17..=STARTUP_PROTOCOL).contains(&protocol)
        || (protocol == 16
            && matches!(
                request,
                HostRequest::ProviderSessionStart { .. } | HostRequest::ProviderResumeEnd { .. }
            ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::File,
        io::{Seek, SeekFrom, Write},
    };

    #[test]
    fn previous_engine_keeps_startup_evidence_but_not_the_new_interview_protocol() {
        let session_id = WorkerSessionId::new();
        let capability = ProviderLifecycleCapability([173; 32]);
        let start = HostRequest::ProviderSessionStart {
            session_id,
            capability: capability.clone(),
            observation: swarm_terminal::ProviderSessionStartObservation {
                conversation: swarm_engine_types::ProviderConversationId::new(),
                kind: swarm_engine_types::ProviderSessionStartKind::Resumed,
            },
        };
        let interview = HostRequest::ProviderInterview {
            session_id,
            capability,
            payload: swarm_terminal::NativeInterviewPayload("fictional".into()),
            ticket: None,
        };
        for protocol in 0..=STARTUP_PROTOCOL + 1 {
            assert_eq!(
                supports_request(protocol, &start),
                (16..=STARTUP_PROTOCOL).contains(&protocol)
            );
            assert_eq!(
                supports_request(protocol, &interview),
                (17..=STARTUP_PROTOCOL).contains(&protocol)
            );
        }
    }

    #[test]
    fn identity_rejects_malformed_secrets_without_echoing_them() {
        let session = WorkerSessionId::new().to_string();
        assert!(identity(&session, &"ab".repeat(32)).is_ok());
        for secret in ["private-token".to_owned(), "é".repeat(32), "gg".repeat(32)] {
            let error = identity(&session, &secret).unwrap_err().to_string();
            assert!(!error.contains(&secret));
        }
        assert!(identity("not-a-session", &"ab".repeat(32)).is_err());
    }

    #[test]
    fn input_has_size_and_open_pipe_deadlines() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&vec![b'x'; MAX_PROVIDER_LIFECYCLE_BYTES + 1])
            .unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        let limit = MAX_PROVIDER_LIFECYCLE_BYTES;
        assert!(read_input(&mut file, Instant::now() + DEADLINE, limit).is_err());
        file.set_len(MAX_PROVIDER_LIFECYCLE_BYTES as u64).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        assert_eq!(
            read_input(&mut file, Instant::now() + DEADLINE, limit)
                .unwrap()
                .len(),
            MAX_PROVIDER_LIFECYCLE_BYTES
        );
        // The turn helper's larger limit reads what the lifecycle one refuses.
        file.set_len(MAX_PROVIDER_LIFECYCLE_BYTES as u64 + 1)
            .unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        assert!(read_input(&mut file, Instant::now() + DEADLINE, limit).is_err());
        file.seek(SeekFrom::Start(0)).unwrap();
        assert!(
            read_input(
                &mut file,
                Instant::now() + DEADLINE,
                swarm_terminal::MAX_PROVIDER_TURN_INPUT_BYTES
            )
            .is_ok()
        );

        let (reader, _held_writer) = nix::unistd::pipe().unwrap();
        let mut reader = File::from(reader);
        assert!(
            read_input(
                &mut reader,
                Instant::now() + Duration::from_millis(10),
                limit
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn compatible_engine_receives_observation_and_acknowledges() {
        for protocol in [16, STARTUP_PROTOCOL] {
            assert_compatible_engine(protocol).await;
        }
    }

    async fn assert_compatible_engine(protocol: u16) {
        use tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::UnixListener,
        };
        assert_eq!(STARTUP_PROTOCOL, swarm_terminal::PROTOCOL_VERSION);
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("startup.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let session_id = WorkerSessionId::new();
        let request = HostRequest::ProviderSessionStart {
            session_id,
            capability: ProviderLifecycleCapability([173; 32]),
            observation: swarm_terminal::ProviderSessionStartObservation {
                conversation: swarm_engine_types::ProviderConversationId::new(),
                kind: swarm_engine_types::ProviderSessionStartKind::Resumed,
            },
        };
        let server = async {
            for response in [
                HostResponse::Pong {
                    protocol_version: protocol,
                },
                HostResponse::Acknowledged,
            ] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let received: HostRequest = serde_json::from_str(&line).unwrap();
                match &response {
                    HostResponse::Pong { .. } => assert!(matches!(received, HostRequest::Ping)),
                    _ => assert_eq!(
                        serde_json::to_value(received).unwrap(),
                        serde_json::to_value(&request).unwrap()
                    ),
                }
                let mut bytes = serde_json::to_vec(&response).unwrap();
                bytes.push(b'\n');
                reader.get_mut().write_all(&bytes).await.unwrap();
            }
        };
        let client = HostClient::new(socket);
        let ((), result) = tokio::time::timeout(DEADLINE, async {
            tokio::join!(
                server,
                send_until(&client, &request, Instant::now() + DEADLINE)
            )
        })
        .await
        .unwrap();
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn native_request_admission_uses_the_ticket_returned_by_the_engine() {
        use tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::UnixListener,
        };
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("interview.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let session_id = WorkerSessionId::new();
        let ticket = swarm_engine_types::OperatorSubmissionId::new();
        let payload = swarm_terminal::NativeInterviewPayload(serde_json::json!({
            "hook_event_name":"PreToolUse", "session_id":swarm_engine_types::ProviderConversationId::new(),
            "tool_name":"AskUserQuestion", "tool_use_id":"toolu_fixture",
            "tool_input":{"questions":[{"question":"Which fictional jar?", "header":"Jar",
                "options":[{"label":"Amber"},{"label":"Blue"}]}]}
        }).to_string());
        let request = HostRequest::ProviderInterview {
            session_id,
            capability: ProviderLifecycleCapability([173; 32]),
            payload: payload.clone(),
            ticket: None,
        };
        let server = async {
            for step in 0..3 {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let received: HostRequest = serde_json::from_str(&line).unwrap();
                let response = match (step, received) {
                    (0, HostRequest::Ping) => HostResponse::Pong {
                        protocol_version: STARTUP_PROTOCOL,
                    },
                    (
                        1,
                        HostRequest::PrepareNativeInterview {
                            session_id: got,
                            capability,
                            payload: body,
                        },
                    ) => {
                        assert_eq!(got, session_id);
                        assert_eq!(capability.0, [173; 32]);
                        assert_eq!(body.0, payload.0);
                        HostResponse::NativeInterviewPrepared { ticket }
                    }
                    (
                        2,
                        HostRequest::ProviderInterview {
                            session_id: got,
                            capability,
                            payload: body,
                            ticket: Some(got_ticket),
                        },
                    ) => {
                        assert_eq!(got, session_id);
                        assert_eq!(capability.0, [173; 32]);
                        assert_eq!(body.0, payload.0);
                        assert_eq!(got_ticket, ticket);
                        HostResponse::Acknowledged
                    }
                    _ => panic!("unexpected native handshake request"),
                };
                let mut bytes = serde_json::to_vec(&response).unwrap();
                bytes.push(b'\n');
                reader.get_mut().write_all(&bytes).await.unwrap();
            }
        };
        let client = HostClient::new(socket);
        let ((), result) = tokio::time::timeout(DEADLINE, async {
            tokio::join!(
                server,
                send_until(&client, &request, Instant::now() + DEADLINE)
            )
        })
        .await
        .unwrap();
        assert!(result.is_ok());
    }

    /// A stand-in engine: answers each connection with the next response, and
    /// returns every request it was sent. Accepts nothing past the list.
    async fn engine_answering(
        listener: &tokio::net::UnixListener,
        responses: Vec<HostResponse>,
    ) -> Vec<HostRequest> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let mut received = Vec::new();
        for response in responses {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            received.push(serde_json::from_str(&line).unwrap());
            let mut bytes = serde_json::to_vec(&response).unwrap();
            bytes.push(b'\n');
            reader.get_mut().write_all(&bytes).await.unwrap();
        }
        received
    }

    fn worker_batch(
        session_id: WorkerSessionId,
        capability: &ProviderLifecycleCapability,
    ) -> HostRequest {
        HostRequest::ProviderInterview {
            session_id,
            capability: capability.clone(),
            payload: swarm_terminal::NativeInterviewPayload(
                r#"{"hook_event_name":"PostToolBatch","tool_calls":[]}"#.into(),
            ),
            ticket: None,
        }
    }

    #[tokio::test]
    async fn a_workers_own_batch_takes_held_text_and_prints_it_for_claude() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("engine.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let session_id = WorkerSessionId::new();
        let capability = ProviderLifecycleCapability([173; 32]);
        let request = worker_batch(session_id, &capability);
        let client = HostClient::new(socket);
        let (received, output) = tokio::time::timeout(DEADLINE, async {
            tokio::join!(
                engine_answering(
                    &listener,
                    vec![
                        HostResponse::Pong {
                            protocol_version: 20
                        },
                        HostResponse::Acknowledged,
                        HostResponse::TurnContext {
                            text: Some("Queen: go on #12".into())
                        },
                    ]
                ),
                forward_and_take(
                    &client,
                    &request,
                    Some((session_id, capability.clone())),
                    Instant::now() + DEADLINE
                )
            )
        })
        .await
        .unwrap();
        assert!(
            matches!(&received[2], HostRequest::TakeTurnContext { session_id: taken, capability: proof }
                if *taken == session_id && proof.0 == capability.0),
            "the take names its session and proves it with the hook's capability: {:?}",
            received.get(2).map(serde_json::to_string)
        );
        let printed: serde_json::Value = serde_json::from_str(&output.unwrap().unwrap()).unwrap();
        assert_eq!(
            printed["hookSpecificOutput"]["additionalContext"],
            "Queen: go on #12"
        );
    }

    #[tokio::test]
    async fn an_older_engine_or_another_batch_is_never_asked_for_held_text() {
        for (protocol_version, takes) in [(19, true), (20, false)] {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("engine.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let session_id = WorkerSessionId::new();
            let capability = ProviderLifecycleCapability([173; 32]);
            let request = worker_batch(session_id, &capability);
            let client = HostClient::new(socket);
            let (received, output) = tokio::time::timeout(DEADLINE, async {
                tokio::join!(
                    engine_answering(
                        &listener,
                        vec![
                            HostResponse::Pong { protocol_version },
                            HostResponse::Acknowledged
                        ]
                    ),
                    forward_and_take(
                        &client,
                        &request,
                        takes.then(|| (session_id, capability.clone())),
                        Instant::now() + DEADLINE
                    )
                )
            })
            .await
            .unwrap();
            assert_eq!(received.len(), 2);
            assert_eq!(
                output.unwrap(),
                None,
                "protocol {protocol_version}, taker {takes}"
            );
            assert!(
                tokio::time::timeout(Duration::from_millis(10), listener.accept())
                    .await
                    .is_err(),
                "no take request was sent"
            );
        }
    }

    #[tokio::test]
    async fn incompatible_engine_receives_only_ping() {
        use tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::UnixListener,
        };
        let incompatible = (0..=STARTUP_PROTOCOL + 1)
            .filter(|protocol| !supports_request(*protocol, &HostRequest::Ping))
            .collect::<Vec<_>>();
        assert_eq!(
            incompatible.len(),
            18,
            "every engine before 17, and one newer"
        );
        for protocol_version in incompatible {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("engine.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let server = async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                assert!(matches!(
                    serde_json::from_str::<HostRequest>(&line).unwrap(),
                    HostRequest::Ping
                ));
                let mut pong =
                    serde_json::to_vec(&HostResponse::Pong { protocol_version }).unwrap();
                pong.push(b'\n');
                reader.get_mut().write_all(&pong).await.unwrap();
            };
            // A sentinel request must never be sent after a failed preflight.
            let client = HostClient::new(socket);
            let ((), result) = tokio::time::timeout(DEADLINE, async {
                tokio::join!(
                    server,
                    send_until(&client, &HostRequest::Ping, Instant::now() + DEADLINE)
                )
            })
            .await
            .unwrap();
            assert!(result.is_err());
            assert!(
                tokio::time::timeout(Duration::from_millis(10), listener.accept())
                    .await
                    .is_err()
            );
        }
    }

    #[tokio::test]
    async fn unresponsive_engine_does_not_hold_the_helper() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("silent.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let client = HostClient::new(socket);
        let server = async {
            let (stream, _) = listener.accept().await.unwrap();
            // Retain the accepted stream while the client reaches its deadline.
            stream
        };
        let (_, result) = tokio::time::timeout(DEADLINE, async {
            tokio::join!(
                server,
                send_until(
                    &client,
                    &HostRequest::Ping,
                    Instant::now() + Duration::from_millis(20)
                )
            )
        })
        .await
        .unwrap();
        assert!(result.is_err());
    }
}
