use super::*;
use swarm_domain::{TaskPriority, TaskState};
use swarm_persistence::{EmailMessageSnapshot, EmailReplyOutcome};

fn finished_email_task(store: &TaskStore) -> TaskId {
    let id = store
        .import_email_message(
            &EmailMessageSnapshot {
                integration_id: "account-1",
                message_id: "message-1",
                conversation_id: "conversation-1",
                internet_message_id: Some("<one@example.test>"),
                subject: "Contribution dates",
                sender_name: "Reporter",
                sender_address: "reporter@example.test",
                received_at: 1_786_730_000,
                web_url: "https://outlook.office.com/mail/message-1",
                body_text: "Both dates show the payment day.",
                attachments: &[],
            },
            TaskPriority::Normal,
        )
        .unwrap()
        .task
        .id;
    for state in [
        TaskState::Ready,
        TaskState::Active,
        TaskState::Review,
        TaskState::Completed,
    ] {
        store.transition_task(id, state).unwrap();
    }
    id
}

#[tokio::test]
async fn a_missing_reply_is_left_as_a_draft_written_from_the_email() {
    let store = TaskStore::in_memory().unwrap();
    let id = finished_email_task(&store);

    write_missing(
        &store,
        &EmailReplyWriter::default(),
        vec![id],
        |context| async move {
            assert!(context.contains("Both dates show the payment day."));
            Ok("The dates are now separate.".to_owned())
        },
    )
    .await;

    let reply = store.email_reply_for_task(id).unwrap().unwrap();
    assert_eq!(reply.body, "The dates are now separate.");
    // Sending is the operator's.
    assert_eq!(reply.state.to_string(), "draft");
}

/// ABLATION: record the failure on the first try, or never, and this fails.
#[tokio::test]
async fn a_reply_that_cannot_be_written_is_tried_three_times_then_says_why() {
    let store = TaskStore::in_memory().unwrap();
    let id = finished_email_task(&store);
    let writer = EmailReplyWriter::default();
    let reason = || {
        store.completed_email_tasks_awaiting_a_reply().unwrap()[0]
            .no_reply_reason
            .clone()
    };

    for _ in 0..2 {
        write_missing(&store, &writer, vec![id], |_| async {
            Err("no answer".to_owned())
        })
        .await;
        assert_eq!(reason(), None);
    }
    write_missing(&store, &writer, vec![id], |_| async {
        Err("no answer".to_owned())
    })
    .await;

    assert_eq!(
        reason().as_deref(),
        Some("Swarm could not write this email reply: no answer.")
    );
}

/// The operator closed it while the turn ran, so no draft appears behind them.
#[tokio::test]
async fn an_email_closed_while_its_reply_was_being_written_stays_closed() {
    let store = TaskStore::in_memory().unwrap();
    let id = finished_email_task(&store);

    write_missing(&store, &EmailReplyWriter::default(), vec![id], |_| {
        store
            .close_email_reply(id, EmailReplyOutcome::NotSent)
            .unwrap();
        async { Ok("Too late.".to_owned()) }
    })
    .await;

    assert!(store.email_reply_for_task(id).unwrap().is_none());
}

/// ADR 0348: a waiting reply is written again in place, and one that has been
/// queued is not.
#[test]
fn a_waiting_reply_is_changed_in_place_until_it_is_sent() {
    let store = TaskStore::in_memory().unwrap();
    let id = finished_email_task(&store);
    let worker = swarm_domain::WorkerId::new();
    assert!(
        store
            .revise_email_reply(worker, id, "New.")
            .unwrap()
            .is_none()
    );
    let first = store.prepare_email_reply(id, "Old.").unwrap();
    let revised = store
        .revise_email_reply(worker, id, "New.")
        .unwrap()
        .unwrap();
    assert_eq!(
        (revised.id.clone(), revised.body.as_str()),
        (first.id, "New.")
    );
    assert_eq!(revised.targets.len(), 1);
    store
        .record_task_deployment(id, "production", "v1", 2_000)
        .unwrap();
    store.queue_email_reply(&revised.id).unwrap();
    assert!(
        store
            .revise_email_reply(worker, id, "Late.")
            .unwrap()
            .is_none()
    );
}
