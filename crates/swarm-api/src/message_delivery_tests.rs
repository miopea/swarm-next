use super::{AppState, HostClient, TaskStore};
use futures_util::FutureExt;
use swarm_domain::{ProviderKind, WorkerSessionId};
use swarm_persistence::MessageEnd;
#[cfg(unix)]
use swarm_terminal::{
    CanonicalTerminalState, HostRequest, HostResponse, JournalLimits, TerminalSize,
};

#[tokio::test]
async fn next_exclusive_delivery_pass_recovers_an_abandoned_claim_without_replaying() {
    let runtime = tempfile::TempDir::new().unwrap();
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    store
        .bind_worker_session(worker.id, WorkerSessionId::new())
        .unwrap();
    let task = store
        .create_task("Interrupted delivery", "/workspace")
        .unwrap();
    store
        .send_task_message(
            task.id,
            MessageEnd::queen(),
            MessageEnd::worker(worker.id),
            "Which SHA?",
            10,
        )
        .unwrap();
    let claim = store.claim_task_messages(11).unwrap().remove(0);
    let state = AppState::default()
        .with_task_store(store.clone())
        .with_terminal_host(
            HostClient::new(runtime.path().join("absent.sock")),
            "test-only",
        );
    let owner = state.coordination_delivery.lock().await;
    let next_pass = state.deliver_coordination();
    tokio::pin!(next_pass);
    assert!(next_pass.as_mut().now_or_never().is_none());
    assert_eq!(
        store.task_messages(task.id).unwrap()[0].delivery_state,
        "dispatching",
        "a live owner cannot have its claim recovered by another pass"
    );
    drop(owner);
    next_pass.await;
    let attention = store.task_message_attention(i64::MAX, i64::MAX).unwrap();
    assert_eq!(attention.total, 1);
    assert_eq!(
        attention.items[0].claim_id.as_deref(),
        Some(claim.claim_id.as_str())
    );
    assert_eq!(attention.items[0].state, "uncertain");
    assert!(
        store.task_messages(task.id).unwrap()[0]
            .delivered_at
            .is_none()
    );
}

#[tokio::test]
async fn failed_transport_is_visible_and_only_explicit_reconciliation_retries() {
    let runtime = tempfile::TempDir::new().unwrap();
    let client = HostClient::new(runtime.path().join("absent.sock"));
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    store
        .bind_worker_session(worker.id, WorkerSessionId::new())
        .unwrap();
    let task = store.create_task("Delivery check", "/workspace").unwrap();
    let message = store
        .send_task_message(
            task.id,
            MessageEnd::queen(),
            MessageEnd::worker(worker.id),
            "Which SHA?",
            10,
        )
        .unwrap();
    let state = AppState::default();
    let changed = state.control_room_notify.notified();
    tokio::pin!(changed);
    changed.as_mut().enable();
    state.deliver_task_messages(&store, &client).await;
    assert!(
        changed.now_or_never().is_some(),
        "persisted uncertainty wakes existing feed waiters"
    );
    let first = store.task_message_attention(i64::MAX, i64::MAX).unwrap();
    assert_eq!(first.total, 1);
    assert_eq!(first.items[0].state, "uncertain");
    let first_claim = first.items[0]
        .claim_id
        .clone()
        .expect("an uncertain row was claimed before it became uncertain");
    let unchanged = state.control_room_notify.notified();
    tokio::pin!(unchanged);
    unchanged.as_mut().enable();
    state.deliver_task_messages(&store, &client).await;
    assert!(
        unchanged.now_or_never().is_none(),
        "an unchanged queue causes no feed wakeup"
    );
    assert_eq!(
        store
            .task_message_attention(i64::MAX, i64::MAX)
            .unwrap()
            .items[0]
            .claim_id
            .as_deref(),
        Some(first_claim.as_str())
    );
    assert!(
        store
            .reconcile_task_message(
                &message.id,
                Some(&first_claim),
                true,
                "Explicit safe retry check",
                20
            )
            .unwrap()
    );
    state.deliver_task_messages(&store, &client).await;
    let retry = store.task_message_attention(i64::MAX, i64::MAX).unwrap();
    assert_ne!(
        retry.items[0].claim_id.as_deref(),
        Some(first_claim.as_str())
    );
    assert!(
        store.task_messages(task.id).unwrap()[0]
            .delivered_at
            .is_none()
    );
}

/// Worker→Queen messages whose write delivery gave up on, with Queen's live
/// terminal. Returns the store, Queen's session, the task and message ids.
#[cfg(unix)]
fn unconfirmed_messages_to_queen(
    count: usize,
) -> (
    TaskStore,
    WorkerSessionId,
    swarm_domain::TaskId,
    Vec<String>,
) {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    let queen_session = WorkerSessionId::new();
    store.bind_worker_session(queen.id, queen_session).unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    store
        .bind_worker_session(worker.id, WorkerSessionId::new())
        .unwrap();
    let task = store.create_task("Stalled report", "/workspace").unwrap();
    let ids = (0..count)
        .map(|_| {
            store
                .send_task_message(
                    task.id,
                    MessageEnd::worker(worker.id),
                    MessageEnd::queen(),
                    "Ready for review.",
                    10,
                )
                .unwrap()
                .id
        })
        .collect();
    give_up_on_every_claim(&store);
    (store, queen_session, task.id, ids)
}

/// Messages from Queen to a worker that were written and never confirmed, for
/// the paths a worker's gap governs (Queen on Claude has none; ADR 0202).
#[cfg(unix)]
fn unconfirmed_messages_to_a_worker(
    count: usize,
) -> (
    TaskStore,
    WorkerSessionId,
    swarm_domain::TaskId,
    Vec<String>,
) {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/workspace/queen").unwrap();
    store
        .bind_worker_session(queen.id, WorkerSessionId::new())
        .unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    let worker_session = WorkerSessionId::new();
    store
        .bind_worker_session(worker.id, worker_session)
        .unwrap();
    let task = store.create_task("Stalled answer", "/workspace").unwrap();
    store.assign_task_to_worker(task.id, worker.id).unwrap();
    let ids = (0..count)
        .map(|_| {
            store
                .send_task_message(
                    task.id,
                    MessageEnd::queen(),
                    MessageEnd::worker(worker.id),
                    "Go ahead.",
                    10,
                )
                .unwrap()
                .id
        })
        .collect();
    give_up_on_every_claim(&store);
    (store, worker_session, task.id, ids)
}

#[cfg(unix)]
fn give_up_on_every_claim(store: &TaskStore) {
    for claim in store.claim_task_messages(20).unwrap() {
        assert!(
            store
                .finish_task_message(&claim, swarm_persistence::TaskMessageResult::Uncertain, 21)
                .unwrap()
        );
    }
}

#[cfg(unix)]
fn screen(session_id: WorkerSessionId, text: &str, last_output_at: Option<i64>) -> HostResponse {
    let mut state = CanonicalTerminalState::new(
        JournalLimits::new(64 * 1024, 64),
        TerminalSize::new(24, 100),
    );
    state.push(text.as_bytes().to_vec());
    HostResponse::Output {
        session_id,
        running: true,
        resume: swarm_terminal::Resume::Snapshot {
            snapshot: state.snapshot(),
        },
        provider_turn: None,
        last_output_at,
    }
}

/// Every write a fake terminal host received, in order.
#[cfg(unix)]
type RecordedWrites = std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>;

/// A terminal host that shows `before` until something is written, then
/// `after`, acknowledging and recording every write.
#[cfg(unix)]
fn serve_terminal(
    listener: tokio::net::UnixListener,
    before: HostResponse,
    after: HostResponse,
) -> (tokio::task::JoinHandle<()>, RecordedWrites) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let writes = RecordedWrites::default();
    let recorded = writes.clone();
    let server = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let response = match serde_json::from_str::<HostRequest>(&line).unwrap() {
                HostRequest::Read { .. } if recorded.lock().unwrap().is_empty() => before.clone(),
                HostRequest::Read { .. } => after.clone(),
                HostRequest::Write { bytes, .. } => {
                    recorded.lock().unwrap().push(bytes);
                    HostResponse::Acknowledged
                }
                // A whole delivery pass asks whether the engine is draining.
                HostRequest::HostStatus => HostResponse::HostStatus {
                    status: swarm_terminal::TerminalHostStatus {
                        protocol_version: swarm_terminal::PROTOCOL_VERSION,
                        host_version: "fixture".into(),
                        host_build_id: None,
                        draining: false,
                        running_sessions: 1,
                        retained_sessions: 1,
                        busy_sessions: None,
                        unreadable_sessions: None,
                        resources: None,
                        takeover_relay: false,
                    },
                },
                // A busy worker's messages are held for its next batch, and
                // nobody here takes them (ADR 0305).
                HostRequest::HoldTurnContext { .. } => HostResponse::Acknowledged,
                HostRequest::SettleTurnContext { .. } => HostResponse::TurnContextSettled {
                    settlement: swarm_terminal::TurnContextSettlement::Withdrawn,
                },
                other => panic!("unexpected host request {other:?}"),
            };
            let mut bytes = serde_json::to_vec(&response).unwrap();
            bytes.push(b'\n');
            reader.get_mut().write_all(&bytes).await.unwrap();
        }
    });
    (server, writes)
}

/// ⚠️ THE STALL. A framed paste reached Queen's prompt after delivery had
/// stopped watching, sat there unsent, and held every delivery behind it for
/// hours. Swarm now finds its own marker in the prompt and presses Enter, once,
/// and the messages it carried are delivered (ADR 0173).
#[cfg(unix)]
#[tokio::test]
async fn a_write_left_unsent_in_the_prompt_is_sent_and_delivered() {
    let (store, session, task, ids) = unconfirmed_messages_to_queen(2);
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let (server, writes) = serve_terminal(
        listener,
        screen(
            session,
            &format!(
                "● Done.\r\n\r\n❯ [Swarm delivery {}] [Pasted text #1 +40 lines]\r\n  auto mode on",
                ids[0]
            ),
            None,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );
    let client = HostClient::new(socket);

    assert!(crate::coordination_delivery::recover_unconfirmed_task_messages(&store, &client).await);
    assert_eq!(
        *writes.lock().unwrap(),
        [vec![b'\r']],
        "one Enter, nothing else"
    );
    let messages = store.task_messages(task).unwrap();
    assert_eq!(messages.len(), ids.len());
    for message in messages {
        assert_eq!(message.delivery_state, "delivered");
        assert_eq!(message.delivered_session_id, Some(session));
    }
    assert!(
        !store
            .coordination_is_cooling_down(session, crate::unix_timestamp())
            .unwrap(),
        "Queen on Claude is paced by the turns Claude reports, not a gap (ADR 0202)"
    );
    assert!(
        store
            .unconfirmed_task_message_writes(crate::unix_timestamp())
            .unwrap()
            .is_empty()
    );
    assert!(
        !crate::coordination_delivery::recover_unconfirmed_task_messages(&store, &client).await
    );
    assert_eq!(writes.lock().unwrap().len(), 1);
    server.abort();
}

/// A write that is not in an empty prompt the terminal has drawn since is
/// queued once more, marked as a possible repeat. Its second loss, and any
/// prompt holding somebody else's text, write nothing and wait for Queen.
#[cfg(unix)]
#[tokio::test]
async fn a_lost_write_is_queued_again_once_and_a_draft_is_left_alone() {
    let (store, session, _, ids) = unconfirmed_messages_to_queen(1);
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let drawn_since = Some(crate::unix_timestamp());
    let (server, writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        screen(
            session,
            "● Done.\r\n\r\n❯ \r\n  ? for shortcuts",
            drawn_since,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );
    let client = HostClient::new(socket.clone());

    assert!(crate::coordination_delivery::recover_unconfirmed_task_messages(&store, &client).await);
    let again = store.claim_task_messages(30).unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].message.message_id, ids[0]);
    assert!(again[0].message.repeats_write.is_some());
    store
        .finish_task_message(
            &again[0],
            swarm_persistence::TaskMessageResult::Uncertain,
            31,
        )
        .unwrap();
    assert!(
        !crate::coordination_delivery::recover_unconfirmed_task_messages(&store, &client).await,
        "a second unconfirmed attempt is Queen's to reconcile"
    );
    assert_eq!(
        store
            .task_message_attention(i64::MAX, i64::MAX)
            .unwrap()
            .total,
        1
    );
    server.abort();

    let (store, session, _, _) = unconfirmed_messages_to_queen(1);
    std::fs::remove_file(&socket).unwrap();
    let (server, draft_writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        screen(
            session,
            "● Done.\r\n\r\n❯ operator draft\r\n  auto mode on",
            drawn_since,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );
    assert!(
        !crate::coordination_delivery::recover_unconfirmed_task_messages(&store, &client).await
    );
    assert_eq!(
        store
            .task_message_attention(i64::MAX, i64::MAX)
            .unwrap()
            .items[0]
            .state,
        "uncertain"
    );
    assert!(writes.lock().unwrap().is_empty());
    assert!(draft_writes.lock().unwrap().is_empty());
    server.abort();
}

/// ⚠️ A HELD MESSAGE WAS LISTED NOWHERE. A message to a prompt holding
/// somebody's draft waited in silence while outcomes held the same way were
/// listed. It now records a hold for that terminal, writes nothing into the
/// draft, and stays queued for the next pass (ADR 0173).
#[cfg(unix)]
#[tokio::test]
async fn a_message_held_at_a_draft_is_listed_and_not_written() {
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
    let task = store.create_task("Held report", "/workspace").unwrap();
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
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let (server, writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        screen(
            session,
            "● Done.\r\n\r\n❯ operator draft\r\n  auto mode on",
            None,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );
    let client = HostClient::new(socket);
    let state = AppState::default()
        .with_task_store(store.clone())
        .with_terminal_host(client.clone(), "test-only");

    state.deliver_task_messages(&store, &client).await;

    assert!(
        writes.lock().unwrap().is_empty(),
        "nothing typed into a draft"
    );
    let message = store
        .task_messages(task.id)
        .unwrap()
        .into_iter()
        .find(|message| message.id == id)
        .unwrap();
    assert_eq!(message.delivery_state, "queued");
    let holds = store
        .standing_coordinator_refusals(crate::unix_timestamp(), 0)
        .unwrap();
    let subject = format!("message-delivery:{session}");
    let hold = holds
        .iter()
        .find(|refusal| refusal.subject == subject)
        .unwrap_or_else(|| panic!("no hold for {subject}: {holds:?}"));
    assert_eq!(
        hold.kind,
        swarm_persistence::REFUSAL_DELIVERY_HELD_UNSENT_TEXT
    );
    assert_eq!(hold.worker_id, Some(queen.id));
    assert!(!hold.reason.contains("clear the line"), "{}", hold.reason);
    server.abort();
}

/// The Enter that sends a stranded write is a delivery to that terminal, so
/// it waits out the cooldown like any other. The write stays in the prompt
/// meanwhile, and a pass after the cooldown sends it. A worker's terminal,
/// because Queen on Claude has no gap (ADR 0202).
#[cfg(unix)]
#[tokio::test]
async fn a_stranded_write_waits_out_the_cooldown() {
    let (store, session, task, ids) = unconfirmed_messages_to_a_worker(1);
    store
        .record_coordination_delivery(session, crate::unix_timestamp())
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let (server, writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        screen(
            session,
            &format!(
                "● Done.\r\n\r\n❯ [Swarm delivery {}] [Pasted text #1 +40 lines]\r\n  auto mode on",
                ids[0]
            ),
            None,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );
    let client = HostClient::new(socket);

    assert!(
        !crate::coordination_delivery::recover_unconfirmed_task_messages(&store, &client).await
    );
    assert!(writes.lock().unwrap().is_empty());
    assert_eq!(
        store.task_messages(task).unwrap()[0].delivery_state,
        "uncertain"
    );
    assert_eq!(
        store
            .unconfirmed_task_message_writes(crate::unix_timestamp())
            .unwrap()
            .len(),
        1
    );
    server.abort();
}

/// Queen on Claude has no gap (ADR 0202), so a stranded write to her is sent
/// even right after another delivery: Claude reports the turn it opens.
#[cfg(unix)]
#[tokio::test]
async fn a_stranded_write_to_queen_is_sent_right_after_a_delivery() {
    let (store, session, task, ids) = unconfirmed_messages_to_queen(1);
    store
        .record_coordination_delivery(session, crate::unix_timestamp())
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let (server, writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        screen(
            session,
            &format!(
                "● Done.\r\n\r\n❯ [Swarm delivery {}] [Pasted text #1 +40 lines]\r\n  auto mode on",
                ids[0]
            ),
            None,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );
    let client = HostClient::new(socket);

    assert!(crate::coordination_delivery::recover_unconfirmed_task_messages(&store, &client).await);
    assert_eq!(*writes.lock().unwrap(), [vec![b'\r']]);
    assert_eq!(
        store.task_messages(task).unwrap()[0].delivery_state,
        "delivered"
    );
    server.abort();
}

/// The hold a stranded write raised describes text the Enter has just sent,
/// so sending it releases the hold, even while newer messages still wait
/// out the cooldown it starts.
#[cfg(unix)]
#[tokio::test]
async fn sending_a_stranded_write_releases_its_hold() {
    use std::str::FromStr;
    let (store, session, task, ids) = unconfirmed_messages_to_queen(1);
    let sender = store.task_messages(task).unwrap()[0]
        .sender_worker_id
        .clone()
        .unwrap();
    store
        .send_task_message(
            task,
            MessageEnd::worker(swarm_domain::WorkerId::from_str(&sender).unwrap()),
            MessageEnd::queen(),
            "And the tag?",
            30,
        )
        .unwrap();
    // A pass found it held at the prompt and raised the hold.
    for claim in store.claim_task_messages(31).unwrap() {
        assert!(
            store
                .finish_task_message(&claim, swarm_persistence::TaskMessageResult::Deferred, 32)
                .unwrap()
        );
    }
    let subject = crate::message_delivery_hold_subject(session);
    store
        .record_coordinator_refusal(
            swarm_persistence::REFUSAL_DELIVERY_HELD_UNSENT_TEXT,
            &subject,
            None,
            Some(session),
            "held",
            crate::unix_timestamp(),
        )
        .unwrap();
    let holds = |store: &TaskStore| {
        store
            .standing_coordinator_refusals(crate::unix_timestamp(), 0)
            .unwrap()
            .into_iter()
            .filter(|refusal| refusal.subject == subject)
            .count()
    };
    assert_eq!(holds(&store), 1);
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let (server, writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        screen(
            session,
            &format!(
                "● Done.\r\n\r\n❯ [Swarm delivery {}] [Pasted text #1 +40 lines]\r\n  auto mode on",
                ids[0]
            ),
            None,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );

    assert!(
        crate::coordination_delivery::recover_unconfirmed_task_messages(
            &store,
            &HostClient::new(socket)
        )
        .await
    );
    assert_eq!(writes.lock().unwrap().len(), 1);
    assert_eq!(holds(&store), 0, "the prompt no longer holds that text");
    server.abort();
}

/// What a test's tracing subscriber wrote.
#[cfg(unix)]
#[derive(Clone, Default)]
struct CapturedLog(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

#[cfg(unix)]
impl std::io::Write for CapturedLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// ADR 0204 over real passes. An answer held behind a busy worker is still
/// tried on every pass, but its hold is logged once for its reason and no
/// page is told anything until it goes.
#[cfg(unix)]
#[tokio::test]
async fn a_held_answer_is_logged_once_and_published_to_no_page() {
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(worker.id, session).unwrap();
    let actions = vec!["Continue".to_owned()];
    let decision = store
        .create_decision_request(&swarm_persistence::NewDecisionRequest {
            requesting_worker_id: worker.id,
            task_id: None,
            kind: swarm_domain::DecisionRequestKind::Input,
            urgency: swarm_domain::DecisionUrgency::Normal,
            title: "Which way",
            summary: "Pick one.",
            reason: "Two ways remain.",
            risk: "",
            evidence: "",
            suggested_action: "",
            allowed_actions: &actions,
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        })
        .unwrap();
    store
        .resolve_decision_request(decision.id, "Continue", "", "test")
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let busy = screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None);
    let (server, writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        busy.clone(),
        busy,
    );
    let state = AppState::default()
        .with_task_store(store.clone())
        .with_terminal_host(HostClient::new(socket), "test-only");
    let published = |store: &TaskStore| {
        store
            .list_control_room_events(0)
            .unwrap()
            .events
            .iter()
            .filter(|event| event.kind == swarm_domain::ControlRoomEventKind::DecisionsChanged)
            .count()
    };
    let before = published(&store);

    let log = CapturedLog::default();
    // tracing-core caches, per process, whether a line is wanted; a second
    // live dispatcher makes it ask this test's subscriber too.
    let _every_dispatcher_is_asked = tracing::Dispatch::new(tracing_subscriber::registry());
    let subscriber = tracing_subscriber::fmt()
        .with_writer({
            let log = log.clone();
            move || log.clone()
        })
        .with_ansi(false)
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);
    for _ in 0..3 {
        state.deliver_coordination().await;
    }

    assert!(
        writes.lock().unwrap().is_empty(),
        "nothing was typed at a busy worker"
    );
    let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert_eq!(
        logged
            .matches("decision delivery is held at this worker's prompt")
            .count(),
        1,
        "three held passes, one line: {logged}"
    );
    assert_eq!(published(&store), before, "and no page was told anything");
    assert_eq!(
        store
            .get_decision_request(decision.id)
            .unwrap()
            .delivery_state,
        Some(swarm_domain::DecisionDeliveryState::Queued),
        "it is still waiting to go"
    );
    server.abort();
}

/// A card answered for a worker whose delivery wrote it and never saw it sent:
/// what the operator's view taking the terminal between paste and Enter leaves
/// behind (ADR 0290).
#[cfg(unix)]
fn unconfirmed_card_to_a_worker() -> (TaskStore, WorkerSessionId, swarm_domain::DecisionRequestId) {
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    let session = WorkerSessionId::new();
    store.bind_worker_session(worker.id, session).unwrap();
    let task = store.create_task("Write the rows", "/workspace").unwrap();
    store.assign_task_to_worker(task.id, worker.id).unwrap();
    let card = store
        .create_decision_request(&swarm_persistence::NewDecisionRequest {
            requesting_worker_id: worker.id,
            task_id: Some(task.id),
            kind: swarm_domain::DecisionRequestKind::Approval,
            urgency: swarm_domain::DecisionUrgency::Normal,
            title: "Write the rows once",
            summary: "One guarded write.",
            reason: "Needed for the task.",
            risk: "",
            evidence: "",
            suggested_action: "",
            allowed_actions: &["Go".to_owned()],
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        })
        .unwrap();
    store
        .resolve_decision_request(card.id, "Go", "", "inbox")
        .unwrap();
    let claimed = store
        .claim_decision_deliveries(crate::unix_timestamp())
        .unwrap();
    assert_eq!(claimed.len(), 1, "the answer is claimed for delivery");
    assert!(
        store
            .fail_decision_delivery(
                card.id,
                crate::unix_timestamp(),
                swarm_persistence::DecisionDeliveryFailure::Uncertain,
            )
            .unwrap()
    );
    (store, session, card.id)
}

/// ⚠️ THE STRANDED CARD. Twice on 2026-12-13 the operator's view took a
/// worker's terminal in the second between a card's paste and its Enter; the
/// engine refused the Enter, the delivery ended uncertain, and the answer sat
/// typed in the prompt until the operator pressed Enter. Swarm now finds its
/// own marked text there and presses Enter once, as it does for a task message
/// (ADR 0290).
#[cfg(unix)]
#[tokio::test]
async fn a_card_left_unsent_in_the_prompt_is_sent_and_delivered() {
    let (store, session, card) = unconfirmed_card_to_a_worker();
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("host.sock");
    let (server, writes) = serve_terminal(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        screen(
            session,
            &format!(
                "● Done.\r\n\r\n❯ [Swarm delivery {card}] [Pasted text #1 +3 lines]\r\n  auto mode on"
            ),
            None,
        ),
        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
    );
    let client = HostClient::new(socket);

    assert!(
        crate::coordination_delivery::recover_unconfirmed_decision_deliveries(&store, &client)
            .await
    );
    assert_eq!(
        *writes.lock().unwrap(),
        [vec![b'\r']],
        "one Enter, and the card is never written again"
    );
    assert_eq!(
        store.get_decision_request(card).unwrap().delivery_state,
        Some(swarm_domain::DecisionDeliveryState::Delivered)
    );
    assert!(
        store
            .unconfirmed_decision_writes(crate::unix_timestamp())
            .unwrap()
            .is_empty()
    );
    assert!(
        !crate::coordination_delivery::recover_unconfirmed_decision_deliveries(&store, &client)
            .await
    );
    assert_eq!(writes.lock().unwrap().len(), 1);
    server.abort();
}

/// Only the card's own text, whole, is sent. Somebody's words typed after it,
/// an empty prompt, or a terminal the operator is using leave the card
/// uncertain, with nothing written (ADR 0290).
#[cfg(unix)]
#[tokio::test]
async fn a_card_is_not_sent_past_text_typed_after_it_or_while_the_operator_is_there() {
    let (store, session, card) = unconfirmed_card_to_a_worker();
    let directory = tempfile::tempdir().unwrap();
    let mut held = Vec::new();
    for (name, prompt) in [
        (
            "typed.sock",
            format!(
                "● Done.\r\n\r\n❯ [Swarm delivery {card}] [Pasted text #1 +3 lines] and also\r\n"
            ),
        ),
        (
            "empty.sock",
            "● Done.\r\n\r\n❯ \r\n  ? for shortcuts".to_owned(),
        ),
    ] {
        let socket = directory.path().join(name);
        let (server, writes) = serve_terminal(
            tokio::net::UnixListener::bind(&socket).unwrap(),
            screen(session, &prompt, Some(crate::unix_timestamp())),
            screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", None),
        );
        let client = HostClient::new(socket);
        assert!(
            !crate::coordination_delivery::recover_unconfirmed_decision_deliveries(&store, &client)
                .await,
            "{name}"
        );
        assert!(writes.lock().unwrap().is_empty(), "{name}: nothing written");
        held.push(server);
    }
    assert_eq!(
        store
            .unconfirmed_decision_writes(crate::unix_timestamp())
            .unwrap()
            .len(),
        1,
        "the card stays uncertain"
    );

    store
        .renew_worker_engagement(session, None, crate::unix_timestamp(), 90)
        .unwrap();
    assert!(
        store
            .unconfirmed_decision_writes(crate::unix_timestamp())
            .unwrap()
            .is_empty(),
        "a terminal the operator is using is not read at all"
    );
    for server in held {
        server.abort();
    }
}

/// ADR 0302. Work its worker blocked while Active came back Ready because the
/// worker was busy. Queen's answer on it reaching that worker, free by then,
/// starts it: before, the worker went on with it while the board said Ready.
#[test]
fn a_message_on_returned_work_starts_it_for_its_free_worker() {
    use swarm_domain::TaskState;
    use swarm_persistence::TaskMessageResult;
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap();
    store
        .bind_worker_session(worker.id, WorkerSessionId::new())
        .unwrap();
    let task = store.create_task("Run card A", "/workspace").unwrap();
    store.transition_task(task.id, TaskState::Ready).unwrap();
    store.assign_task_to_worker(task.id, worker.id).unwrap();
    store.transition_task(task.id, TaskState::Active).unwrap();
    let recheck = crate::unix_timestamp() + 3_600;
    let wait = |until: i64| {
        format!(
            "Waiting on: the card\nNeeds: its command run\nRecheck: {}",
            swarm_domain::format_rfc3339_seconds(until)
        )
    };
    store
        .transition_task_with_note(task.id, TaskState::Blocked, &wait(recheck))
        .unwrap();
    let other = store.create_task("Run card B", "/workspace").unwrap();
    store.transition_task(other.id, TaskState::Ready).unwrap();
    store.assign_task_to_worker(other.id, worker.id).unwrap();
    store.transition_task(other.id, TaskState::Active).unwrap();
    store.resume_cleared_waits(recheck).unwrap();
    assert_eq!(
        store.get_task(task.id).unwrap().state,
        TaskState::Ready,
        "back to a busy worker"
    );
    store
        .transition_task_with_note(other.id, TaskState::Blocked, &wait(recheck + 3_600))
        .unwrap();
    let now = crate::unix_timestamp();
    let send = |body: &str| {
        store
            .send_task_message(
                task.id,
                MessageEnd::queen(),
                MessageEnd::worker(worker.id),
                body,
                now,
            )
            .unwrap();
        store.claim_task_messages(now).unwrap().remove(0)
    };

    let held = send("Granted. Run it once.");
    assert!(!super::settle_task_message(
        &store,
        &held,
        TaskMessageResult::Deferred,
        now
    ));
    assert_eq!(
        store.get_task(task.id).unwrap().state,
        TaskState::Ready,
        "a message held at the prompt has told nobody anything"
    );
    let delivered = store.claim_task_messages(now).unwrap().remove(0);
    assert!(super::settle_task_message(
        &store,
        &delivered,
        TaskMessageResult::Delivered,
        now
    ));
    assert_eq!(
        store.get_task(task.id).unwrap().state,
        TaskState::Active,
        "the answer it waited on starts it"
    );
}

/// A fake engine on protocol 20 for held text (ADR 0305). It shows a busy or a
/// resting worker as the test says, a write starting a turn, records every
/// write and every hold, and
/// settles a hold as taken once the test says the worker's hook took it.
#[cfg(unix)]
#[derive(Clone, Default)]
struct HoldingEngine {
    resting: std::sync::Arc<std::sync::atomic::AtomicBool>,
    taken: std::sync::Arc<std::sync::atomic::AtomicBool>,
    writes: RecordedWrites,
    holds: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

#[cfg(unix)]
impl HoldingEngine {
    fn serve(&self, listener: tokio::net::UnixListener, session: WorkerSessionId) {
        use std::sync::atomic::Ordering;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let engine = self.clone();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let response = match serde_json::from_str::<HostRequest>(&line).unwrap() {
                    // Resting until something is typed, which starts a turn.
                    HostRequest::Read { .. }
                        if engine.resting.load(Ordering::SeqCst)
                            && engine.writes.lock().unwrap().is_empty() =>
                    {
                        screen(
                            session,
                            "● Done.\r\n\r\n❯ \r\n  ? for shortcuts",
                            Some(crate::unix_timestamp()),
                        )
                    }
                    // A write draws: the turn it started is a new frame.
                    HostRequest::Read { .. } if !engine.writes.lock().unwrap().is_empty() => {
                        let mut state = CanonicalTerminalState::new(
                            JournalLimits::new(64 * 1024, 64),
                            TerminalSize::new(24, 100),
                        );
                        state.push(b"\x1b[2J".to_vec());
                        state.push(b"\xe2\x9c\xbb Thinking\xe2\x80\xa6 (esc to interrupt)\r\n\xe2\x9d\xaf ".to_vec());
                        HostResponse::Output {
                            session_id: session,
                            running: true,
                            resume: swarm_terminal::Resume::Snapshot {
                                snapshot: state.snapshot(),
                            },
                            provider_turn: None,
                            last_output_at: Some(crate::unix_timestamp()),
                        }
                    }
                    HostRequest::Read { .. } => {
                        screen(session, "✻ Thinking… (esc to interrupt)\r\n❯ ", Some(1))
                    }
                    HostRequest::Write { bytes, .. } => {
                        engine.writes.lock().unwrap().push(bytes);
                        HostResponse::Acknowledged
                    }
                    HostRequest::HoldTurnContext { text, .. } => {
                        engine.holds.lock().unwrap().push(text);
                        HostResponse::Acknowledged
                    }
                    HostRequest::SettleTurnContext { .. } => HostResponse::TurnContextSettled {
                        settlement: if engine.taken.swap(false, Ordering::SeqCst) {
                            swarm_terminal::TurnContextSettlement::Taken { at: 77 }
                        } else {
                            swarm_terminal::TurnContextSettlement::Withdrawn
                        },
                    },
                    HostRequest::HostStatus => HostResponse::HostStatus {
                        status: swarm_terminal::TerminalHostStatus {
                            protocol_version: swarm_terminal::PROTOCOL_VERSION,
                            host_version: "fixture".into(),
                            host_build_id: None,
                            draining: false,
                            running_sessions: 1,
                            retained_sessions: 1,
                            busy_sessions: None,
                            unreadable_sessions: None,
                            resources: None,
                            takeover_relay: false,
                        },
                    },
                    other => panic!("unexpected host request {other:?}"),
                };
                let mut bytes = serde_json::to_vec(&response).unwrap();
                bytes.push(b'\n');
                reader.get_mut().write_all(&bytes).await.unwrap();
            }
        });
    }
}

/// A worker with one task Active and one waiting, a message from Queen on
/// each, and a pass against `engine`. Returns the store, the state, the two
/// messages and the tasks they are on.
#[cfg(unix)]
fn busy_worker_with_two_messages(
    engine: &HoldingEngine,
    socket: &std::path::Path,
) -> (TaskStore, AppState, [(swarm_domain::TaskId, String); 2]) {
    use swarm_domain::TaskState;
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Petal", ProviderKind::ClaudeCode, "/workspace", false, 1)
        .unwrap()
        .id;
    let session = WorkerSessionId::new();
    store.bind_worker_session(worker, session).unwrap();
    let message = |title: &str| {
        let task = store.create_task(title, "/workspace").unwrap().id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task, worker).unwrap();
        let id = store
            .send_task_message(
                task,
                MessageEnd::queen(),
                MessageEnd::worker(worker),
                &format!("Ruling on {title}"),
                10,
            )
            .unwrap()
            .id;
        (task, id)
    };
    let (now, later) = (message("Build"), message("Later"));
    store.transition_task(now.0, TaskState::Active).unwrap();
    engine.serve(tokio::net::UnixListener::bind(socket).unwrap(), session);
    let state = AppState::default()
        .with_task_store(store.clone())
        .with_terminal_host(HostClient::new(socket.to_path_buf()), "test-only");
    (store, state, [now, later])
}

/// ⚠️ THE WAIT THIS ENDS (ADR 0305). A message about a worker's Active task
/// waited 4.4 minutes on average for the worker to rest, and up to 22. Now the
/// engine holds it, the worker's hook takes it after its next batch of tool
/// calls, and it is delivered then, never typed. The message held behind the
/// Active task is named in one line and still waits to be typed.
#[cfg(unix)]
#[tokio::test]
async fn a_busy_worker_takes_its_message_after_its_next_batch() {
    use std::sync::atomic::Ordering;
    let directory = tempfile::tempdir().unwrap();
    let engine = HoldingEngine::default();
    let (store, state, [(active, now), (waiting, later)]) =
        busy_worker_with_two_messages(&engine, &directory.path().join("host.sock"));

    state.deliver_coordination().await;
    let holds = engine.holds.lock().unwrap().clone();
    assert_eq!(holds.len(), 1, "one hold for the busy worker: {holds:?}");
    assert!(holds[0].starts_with(crate::turn_context_delivery::TURN_CONTEXT_INSTRUCTION));
    assert!(holds[0].contains("Ruling on Build"));
    assert!(
        !holds[0].contains("Ruling on Later"),
        "held behind: named, not sent"
    );
    assert!(holds[0].contains(&format!("(message {later})")));
    assert!(engine.writes.lock().unwrap().is_empty(), "nothing typed");
    assert_eq!(
        store.task_messages(active).unwrap()[0].delivery_state,
        "dispatching"
    );

    engine.taken.store(true, Ordering::SeqCst);
    state.deliver_coordination().await;
    let delivered = &store.task_messages(active).unwrap()[0];
    assert_eq!(delivered.id, now);
    assert_eq!(
        (delivered.delivery_state.as_str(), delivered.delivered_at),
        ("delivered", Some(77))
    );
    let waiting_message = &store.task_messages(waiting).unwrap()[0];
    assert_eq!(waiting_message.delivery_state, "queued");
    assert_eq!(
        engine.holds.lock().unwrap().len(),
        1,
        "the held message was named once, and nothing new was held"
    );
    assert!(engine.writes.lock().unwrap().is_empty());
}

/// Exactly once. A held message the worker did not take is withdrawn before
/// it is typed at rest, and typed once.
#[cfg(unix)]
#[tokio::test]
async fn a_message_nobody_took_is_withdrawn_and_typed_at_rest() {
    use std::sync::atomic::Ordering;
    let directory = tempfile::tempdir().unwrap();
    let engine = HoldingEngine::default();
    let socket = directory.path().join("host.sock");
    let (store, state, [(active, _), _]) = busy_worker_with_two_messages(&engine, &socket);

    state.deliver_coordination().await;
    assert_eq!(engine.holds.lock().unwrap().len(), 1);
    engine.resting.store(true, Ordering::SeqCst);
    // The message pass alone: a whole pass would brief the Active task first.
    state
        .deliver_task_messages(&store, &HostClient::new(socket))
        .await;
    let writes = engine.writes.lock().unwrap().clone();
    assert_eq!(
        writes
            .iter()
            .filter(|bytes| String::from_utf8_lossy(bytes).contains("Ruling on Build"))
            .count(),
        1,
        "typed once at rest"
    );
    let holds = engine.holds.lock().unwrap().clone();
    assert!(
        holds[1..]
            .iter()
            .all(|text| !text.contains("Ruling on Build")),
        "and not held again: {holds:?}"
    );
    // Written, so no longer waiting; this fake never draws the text itself,
    // so its arrival stays unconfirmed (ADR 0173).
    let typed = store.task_messages(active).unwrap()[0]
        .delivery_state
        .clone();
    assert!(
        !["queued", "dispatching"].contains(&typed.as_str()),
        "{typed}"
    );
}
