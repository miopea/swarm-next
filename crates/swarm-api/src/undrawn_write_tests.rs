//! A terminal that stops drawing takes one write, not every write (ADR 0212).
//!
//! Measured on the operator's Hive on 2026-12-07: after each `/compact` Swarm
//! sent Queen, her terminal drew nothing for over a minute while its last
//! frame was an empty resting prompt. Three deliveries went into it unread.
//! When it drew again they sat together in her prompt, no marker matched
//! them, and every later delivery to her held behind them until the operator
//! pressed Enter.
#![cfg(unix)]

use std::sync::{Arc, Mutex};

use swarm_domain::{ProviderKind, WorkerSessionId};
use swarm_persistence::{MessageEnd, TaskMessageResult, TaskStore, UndrawnWrite};
use swarm_terminal::{
    CanonicalTerminalState, HostRequest, HostResponse, JournalLimits, TerminalSize,
};

use crate::{
    HostClient,
    coordination_delivery::{
        BusyPolicy, Cadence, CoordinationMessage, DeferralReason, TerminalSubmission,
        recover_unconfirmed_task_messages, submit_coordination_message,
    },
};

/// The output sequence of the frame the first write went into.
const FROZEN_AT: u64 = 16_822;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Terminal {
    /// Draws nothing, whatever is written: its last frame is a resting prompt.
    Frozen,
    /// Has drawn again, and shows the first write unsent in its prompt.
    ShowsTheFirstWrite,
    /// As `ShowsTheFirstWrite`, but answers the Enter with something other
    /// than an acknowledgement.
    ShowsTheFirstWriteAndFumblesEnter,
    /// Took the Enter and is working.
    Working,
    /// Shows the frozen frame, and answers a write with something other than
    /// an acknowledgement, so nothing says the bytes reached the terminal.
    Unacknowledging,
    /// Shows the frozen frame, and never answers a write. The host goes on to
    /// write it later, as Queen's did after a compaction (ADR 0217).
    Unanswering,
}

fn screen(session_id: WorkerSessionId, text: &str, sequence: u64) -> HostResponse {
    let mut state = CanonicalTerminalState::new(
        JournalLimits::new(64 * 1024, 64),
        TerminalSize::new(24, 100),
    );
    state.push(text.as_bytes().to_vec());
    let mut snapshot = state.snapshot();
    snapshot.sequence = sequence;
    HostResponse::Output {
        session_id,
        running: true,
        resume: swarm_terminal::Resume::Snapshot { snapshot },
        provider_turn: None,
        last_output_at: None,
    }
}

type Writes = Arc<Mutex<Vec<Vec<u8>>>>;

/// A terminal host whose one terminal is in the state the test sets. Once it
/// draws again, its prompt holds `first_write` unsent.
fn serve(
    listener: tokio::net::UnixListener,
    session_id: WorkerSessionId,
    terminal: Arc<Mutex<Terminal>>,
    first_write: String,
) -> (tokio::task::JoinHandle<()>, Writes) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let writes = Writes::default();
    let recorded = writes.clone();
    let server = tokio::spawn(async move {
        // Requests never answered, held open as a host still working on them.
        let mut unanswered = Vec::new();
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let response = match serde_json::from_str::<HostRequest>(&line).unwrap() {
                HostRequest::Read { .. } => Some(match *terminal.lock().unwrap() {
                    Terminal::Frozen | Terminal::Unacknowledging | Terminal::Unanswering => {
                        screen(session_id, "❯ \r\nauto mode on", FROZEN_AT)
                    }
                    Terminal::ShowsTheFirstWrite | Terminal::ShowsTheFirstWriteAndFumblesEnter => {
                        screen(
                            session_id,
                            &format!("● Compacted.\r\n\r\n❯ {first_write}\r\nauto mode on"),
                            FROZEN_AT + 40,
                        )
                    }
                    Terminal::Working => screen(
                        session_id,
                        "✻ Thinking… (esc to interrupt)\r\n❯ ",
                        FROZEN_AT + 60,
                    ),
                }),
                HostRequest::Write { bytes, .. } => {
                    let mut state = terminal.lock().unwrap();
                    if *state == Terminal::ShowsTheFirstWrite && bytes == b"\r" {
                        *state = Terminal::Working;
                    }
                    recorded.lock().unwrap().push(bytes);
                    match *state {
                        Terminal::Unanswering => None,
                        Terminal::Unacknowledging | Terminal::ShowsTheFirstWriteAndFumblesEnter => {
                            Some(HostResponse::Pong {
                                protocol_version: swarm_terminal::PROTOCOL_VERSION,
                            })
                        }
                        _ => Some(HostResponse::Acknowledged),
                    }
                }
                other => panic!("unexpected host request {other:?}"),
            };
            let Some(response) = response else {
                unanswered.push(reader);
                continue;
            };
            let mut bytes = serde_json::to_vec(&response).unwrap();
            bytes.push(b'\n');
            reader.get_mut().write_all(&bytes).await.unwrap();
        }
    });
    (server, writes)
}

fn message(marker: &str, text: &str) -> CoordinationMessage {
    CoordinationMessage {
        bytes: format!("{marker} {text}\r").into_bytes(),
        marker: marker.as_bytes().to_vec(),
        cadence: Cadence::Cooled,
        busy: BusyPolicy::Wait,
    }
}

/// The whole slice: the first write goes unread and is kept, nothing else is
/// written while the terminal draws nothing, and once it draws the write
/// unsent in its prompt, that write is sent and the next message waits for
/// the turn it starts.
#[tokio::test]
async fn a_terminal_that_stops_drawing_takes_one_write_and_it_is_sent_when_it_draws() {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(queen.id, session).unwrap();
    assert_eq!(
        store.provider_for_active_session(session).unwrap(),
        ProviderKind::ClaudeCode
    );
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let terminal = Arc::new(Mutex::new(Terminal::Frozen));
    let (server, writes) = serve(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        session,
        terminal.clone(),
        "[Swarm automation run-7] Review 3 records.".into(),
    );
    let client = HostClient::new(socket);

    // The first write goes into the frozen frame and is never drawn.
    let first = message("[Swarm automation run-7]", "Review 3 records.");
    assert_eq!(
        submit_coordination_message(&store, &client, session, first)
            .await
            .unwrap(),
        TerminalSubmission::Uncertain
    );
    assert_eq!(writes.lock().unwrap().len(), 1);
    assert_eq!(
        store.undrawn_write(session).unwrap(),
        UndrawnWrite::new(b"[Swarm automation run-7]", FROZEN_AT)
    );

    // Nothing else is written while the terminal draws nothing.
    for marker in ["[Swarm delivery outcome-2]", "[Swarm delivery message-3]"] {
        assert_eq!(
            submit_coordination_message(&store, &client, session, message(marker, "Done."))
                .await
                .unwrap(),
            TerminalSubmission::Deferred(DeferralReason::TerminalHasNotDrawnSinceWrite)
        );
    }
    assert_eq!(writes.lock().unwrap().len(), 1, "one write, unread");

    // It draws the first write, unsent. The next message sends that instead
    // of writing itself beside it, and waits for the turn the Enter starts.
    *terminal.lock().unwrap() = Terminal::ShowsTheFirstWrite;
    assert_eq!(
        submit_coordination_message(
            &store,
            &client,
            session,
            message("[Swarm delivery outcome-2]", "Done.")
        )
        .await
        .unwrap(),
        TerminalSubmission::Deferred(DeferralReason::ProviderBusy)
    );
    assert_eq!(writes.lock().unwrap()[1..], [b"\r".to_vec()]);
    assert_eq!(*terminal.lock().unwrap(), Terminal::Working);
    assert_eq!(store.undrawn_write(session).unwrap(), None);
    server.abort();
}

/// A terminal that has drawn since, with nothing of the write in its prompt,
/// lets the write go: the next message is written as any other.
#[tokio::test]
async fn a_write_gone_from_a_drawn_prompt_is_let_go() {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(queen.id, session).unwrap();
    let undrawn = UndrawnWrite::new(b"[Swarm delivery gone]", FROZEN_AT - 100).unwrap();
    assert!(store.record_undrawn_write(session, &undrawn).unwrap());
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    // The frozen frame's sequence is past the write's: it drew since, and its
    // prompt is empty.
    let (server, writes) = serve(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        session,
        Arc::new(Mutex::new(Terminal::Frozen)),
        String::new(),
    );
    let client = HostClient::new(socket);
    let short = CoordinationMessage {
        bytes: b"[Swarm delivery next] Done.".to_vec(),
        marker: b"[Swarm delivery next]".to_vec(),
        cadence: Cadence::Immediate,
        busy: BusyPolicy::Wait,
    };
    assert_eq!(
        submit_coordination_message(&store, &client, session, short)
            .await
            .unwrap(),
        TerminalSubmission::Acknowledged,
        "written without Enter, as any message that carries none"
    );
    assert_eq!(
        *writes.lock().unwrap(),
        [b"[Swarm delivery next] Done.".to_vec()]
    );
    assert_eq!(store.undrawn_write(session).unwrap(), None);
    server.abort();
}

/// A task message's write is also held unconfirmed by ADR 0173. When the
/// Enter here sends it, it is delivered there too, so that recovery does not
/// find the prompt empty and send the message a second time.
#[tokio::test]
async fn a_task_message_drawn_late_and_sent_is_delivered_once() {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(queen.id, session).unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    store
        .bind_worker_session(worker.id, WorkerSessionId::new())
        .unwrap();
    let task = store.create_task("Late report", "/workspace").unwrap();
    let id = store
        .send_task_message(
            task.id,
            MessageEnd::worker(worker.id),
            MessageEnd::queen(),
            "Ready for review.",
            10,
        )
        .unwrap()
        .id;
    // Written into the frozen terminal: never drawn, so unconfirmed, and kept.
    let claim = store.claim_task_messages(11).unwrap().remove(0);
    assert!(
        store
            .finish_task_message(&claim, TaskMessageResult::Uncertain, 12)
            .unwrap()
    );
    let undrawn = UndrawnWrite::new(id.as_bytes(), FROZEN_AT).unwrap();
    assert!(store.record_undrawn_write(session, &undrawn).unwrap());
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let terminal = Arc::new(Mutex::new(Terminal::ShowsTheFirstWrite));
    let (server, writes) = serve(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        session,
        terminal.clone(),
        format!("[Swarm delivery {id}] [Pasted text #1 +40 lines]"),
    );
    let client = HostClient::new(socket);

    assert_eq!(
        submit_coordination_message(
            &store,
            &client,
            session,
            message("[Swarm automation run-8]", "Review.")
        )
        .await
        .unwrap(),
        TerminalSubmission::Deferred(DeferralReason::ProviderBusy)
    );
    assert_eq!(*writes.lock().unwrap(), [b"\r".to_vec()]);
    assert_eq!(
        store.task_messages(task.id).unwrap()[0].delivery_state,
        "delivered"
    );
    assert!(
        store
            .unconfirmed_task_message_writes(crate::unix_timestamp())
            .unwrap()
            .is_empty()
    );

    // At rest again with an empty prompt, ADR 0173 has nothing left to send.
    *terminal.lock().unwrap() = Terminal::Frozen;
    assert!(!recover_unconfirmed_task_messages(&store, &client).await);
    assert_eq!(writes.lock().unwrap().len(), 1, "sent once");
    server.abort();
}

/// The Enter delivers the write, so it waits out a worker's cooldown whatever
/// the cadence of the message that found it. Queen on Claude has none (ADR
/// 0202), so this is a worker's terminal.
#[tokio::test]
async fn an_undrawn_write_found_in_the_prompt_waits_out_the_cooldown() {
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(worker.id, session).unwrap();
    let undrawn = UndrawnWrite::new(b"[Swarm delivery brief-1]", FROZEN_AT).unwrap();
    assert!(store.record_undrawn_write(session, &undrawn).unwrap());
    store
        .record_coordination_delivery(session, crate::unix_timestamp())
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let (server, writes) = serve(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        session,
        Arc::new(Mutex::new(Terminal::ShowsTheFirstWrite)),
        "[Swarm delivery brief-1] Start.".into(),
    );
    let client = HostClient::new(socket);
    let immediate = CoordinationMessage {
        cadence: Cadence::Immediate,
        ..message("[Swarm delivery notice-2]", "Noted.")
    };

    assert_eq!(
        submit_coordination_message(&store, &client, session, immediate)
            .await
            .unwrap(),
        TerminalSubmission::Deferred(DeferralReason::RecentDelivery)
    );
    assert!(writes.lock().unwrap().is_empty());
    assert_eq!(store.undrawn_write(session).unwrap(), Some(undrawn));
    server.abort();
}

/// Only a write the host acknowledged is kept. One it did not may never have
/// reached the terminal, and an idle terminal would never draw past it, so
/// holding for it could hold everything for good.
#[tokio::test]
async fn a_write_the_host_never_acknowledged_is_not_kept() {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(queen.id, session).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let (server, writes) = serve(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        session,
        Arc::new(Mutex::new(Terminal::Unacknowledging)),
        String::new(),
    );
    let client = HostClient::new(socket);

    assert_eq!(
        submit_coordination_message(
            &store,
            &client,
            session,
            message("[Swarm automation run-9]", "Review.")
        )
        .await
        .unwrap(),
        TerminalSubmission::Uncertain
    );
    assert_eq!(writes.lock().unwrap().len(), 1);
    assert_eq!(store.undrawn_write(session).unwrap(), None);
    server.abort();
}

/// A write the host never answers is kept (ADR 0217). Measured 2026-12-07 at
/// 23:24Z: right after Queen's `/compact`, her review's write and a worker's
/// message were each unanswered for ten seconds, one after the other. The
/// host wrote both later, and they sat together in her prompt, unsent, where
/// neither recovery found its own. Here the second write never happens, and
/// when the first lands alone it is sent and its run confirmed.
#[tokio::test]
async fn a_write_the_host_never_answers_is_kept_and_sent_when_it_lands() {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(queen.id, session).unwrap();
    let now = crate::unix_timestamp();
    store.request_queen_automation_run(now - 3).unwrap();
    let run = store.claim_queen_automation(now - 2).unwrap().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let terminal = Arc::new(Mutex::new(Terminal::Unanswering));
    let (server, writes) = serve(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        session,
        terminal.clone(),
        format!("[Swarm delivery {}] [Pasted text #90 +6 lines]", run.run_id),
    );
    let client = HostClient::new(socket);

    // The review's write is not answered, and its delivery goes uncertain.
    // The clock skips only the ten seconds the write waits. Paused any sooner,
    // it can skip the read before the write too, whose answer is on its way.
    let (submission, ()) = tokio::join!(
        submit_coordination_message(&store, &client, session, message(&run.run_id, "Review.")),
        async {
            while writes.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
            tokio::time::pause();
        }
    );
    tokio::time::resume();
    assert_eq!(submission.unwrap(), TerminalSubmission::Uncertain);
    store
        .fail_queen_automation_delivery(
            &run.run_id,
            now - 1,
            swarm_persistence::QueenAutomationFailure::Uncertain,
        )
        .unwrap();
    assert_eq!(
        store.undrawn_write(session).unwrap(),
        UndrawnWrite::new(run.run_id.as_bytes(), FROZEN_AT)
    );

    // The worker's message waits instead of going in behind it.
    assert_eq!(
        submit_coordination_message(
            &store,
            &client,
            session,
            message("[Swarm delivery message-2]", "Ready for review.")
        )
        .await
        .unwrap(),
        TerminalSubmission::Deferred(DeferralReason::TerminalHasNotDrawnSinceWrite)
    );
    assert_eq!(writes.lock().unwrap().len(), 1, "one write, unanswered");

    // The host writes it, alone. The next delivery sends it, and the run that
    // went uncertain is delivered.
    *terminal.lock().unwrap() = Terminal::ShowsTheFirstWrite;
    assert_eq!(
        submit_coordination_message(
            &store,
            &client,
            session,
            message("[Swarm delivery message-2]", "Ready for review.")
        )
        .await
        .unwrap(),
        TerminalSubmission::Deferred(DeferralReason::ProviderBusy)
    );
    assert_eq!(writes.lock().unwrap()[1..], [b"\r".to_vec()]);
    assert_eq!(*terminal.lock().unwrap(), Terminal::Working);
    assert_eq!(store.undrawn_write(session).unwrap(), None);
    assert_eq!(store.uncertain_queen_delivery().unwrap(), None);
    assert_eq!(
        store
            .queen_automation_status(crate::unix_timestamp())
            .unwrap()
            .state,
        swarm_domain::QueenAutomationState::Running
    );
    server.abort();
}

/// An Enter that is not confirmed sends nothing anyone saw, so the write stays
/// kept, and the next delivery reads the prompt again and sends it.
#[tokio::test]
async fn an_unconfirmed_enter_keeps_the_write_for_the_next_delivery() {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(queen.id, session).unwrap();
    let undrawn = UndrawnWrite::new(b"[Swarm automation run-7]", FROZEN_AT).unwrap();
    assert!(store.record_undrawn_write(session, &undrawn).unwrap());
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let terminal = Arc::new(Mutex::new(Terminal::ShowsTheFirstWriteAndFumblesEnter));
    let (server, writes) = serve(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        session,
        terminal.clone(),
        "[Swarm automation run-7] Review 3 records.".into(),
    );
    let client = HostClient::new(socket);
    let next = || message("[Swarm delivery outcome-2]", "Done.");

    assert_eq!(
        submit_coordination_message(&store, &client, session, next())
            .await
            .unwrap(),
        TerminalSubmission::Deferred(DeferralReason::ProviderStateUnknown)
    );
    assert_eq!(*writes.lock().unwrap(), [b"\r".to_vec()]);
    assert_eq!(store.undrawn_write(session).unwrap(), Some(undrawn));

    *terminal.lock().unwrap() = Terminal::ShowsTheFirstWrite;
    assert_eq!(
        submit_coordination_message(&store, &client, session, next())
            .await
            .unwrap(),
        TerminalSubmission::Deferred(DeferralReason::ProviderBusy)
    );
    assert_eq!(*writes.lock().unwrap(), [b"\r".to_vec(), b"\r".to_vec()]);
    assert_eq!(store.undrawn_write(session).unwrap(), None);
    server.abort();
}
