use swarm_domain::{ProviderKind, TaskPriority, WorkerId};

use super::*;
use crate::EmailMessageSnapshot;

fn hive() -> (TaskStore, WorkerId) {
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker(
            "Garden",
            ProviderKind::ClaudeCode,
            "/workspace/garden",
            false,
            0,
        )
        .unwrap();
    (store, worker.id)
}

fn email(to: &[&str], body: &str) -> OutgoingContent {
    OutgoingContent::Email {
        to: to.iter().map(ToString::to_string).collect(),
        cc: Vec::new(),
        subject: "Watering".into(),
        body: body.into(),
    }
}

fn comment(key: &str) -> OutgoingContent {
    OutgoingContent::JiraComment {
        issue_key: key.into(),
        body: "Fixed.".into(),
        staff_only: false,
    }
}

fn needs_you_kinds(store: &TaskStore) -> Vec<&'static str> {
    let mut connection = store.connection().unwrap();
    let transaction = connection.transaction().unwrap();
    crate::attention::needs_you_subjects(&transaction, 2_000)
        .unwrap()
        .into_iter()
        .filter(|subject| subject.subject_key.starts_with("outgoing:"))
        .map(|subject| subject.kind)
        .collect()
}

#[test]
fn a_draft_waits_in_needs_you_until_it_is_sent() {
    let (store, worker) = hive();
    let id = store
        .draft_outgoing(
            worker,
            email(&["robin@example.test"], "Water it."),
            None,
            1_000,
        )
        .unwrap();
    store
        .draft_outgoing(worker, comment("help-204"), None, 1_001)
        .unwrap();
    let waiting = store.outgoing_drafts_awaiting().unwrap();
    assert_eq!(waiting.len(), 2);
    assert_eq!(waiting[0].worker_name.as_deref(), Some("Garden"));
    assert_eq!(waiting[1].content, comment("HELP-204"));
    assert_eq!(needs_you_kinds(&store).len(), 2);

    let pressed = store
        .press_outgoing_draft(
            &id,
            waiting[0].revision,
            email(&["robin@example.test"], "Edited."),
        )
        .unwrap();
    assert_eq!(pressed.content, email(&["robin@example.test"], "Edited."));
    store
        .finish_outgoing_draft(&id, OutgoingOutcome::Sent, 1_010)
        .unwrap();
    assert_eq!(needs_you_kinds(&store), ["jira_resolution"]);
}

#[test]
fn one_press_sends_once() {
    let (store, worker) = hive();
    let id = store
        .draft_outgoing(worker, comment("HELP-1"), None, 1_000)
        .unwrap();
    store
        .press_outgoing_draft(&id, 1, comment("HELP-1"))
        .unwrap();
    let again = |revision| {
        matches!(
            store.press_outgoing_draft(&id, revision, comment("HELP-1")),
            Err(TaskStoreError::OutgoingDraftNotWaiting)
        )
    };
    assert!(again(1), "the same press twice");
    assert!(again(2), "a press while it is going out");
    assert!(!store.drop_outgoing_draft(&id, 1_001).unwrap());
    store
        .finish_outgoing_draft(&id, OutgoingOutcome::Uncertain("no answer"), 1_002)
        .unwrap();
    assert!(again(1), "a card that has not seen the unknown result");
    let shown = store.outgoing_drafts_awaiting().unwrap().remove(0);
    assert_eq!(
        (shown.state.as_str(), shown.error.as_deref()),
        ("uncertain", Some("no answer"))
    );
    store
        .press_outgoing_draft(&id, shown.revision, comment("HELP-1"))
        .unwrap();
}

#[test]
fn a_restart_mid_send_leaves_it_unknown() {
    let (store, worker) = hive();
    let id = store
        .draft_outgoing(worker, comment("HELP-1"), None, 1_000)
        .unwrap();
    store
        .press_outgoing_draft(&id, 1, comment("HELP-1"))
        .unwrap();
    assert_eq!(store.recover_outgoing_drafts().unwrap(), 1);
    assert_eq!(
        store.outgoing_drafts_awaiting().unwrap()[0].state,
        "uncertain"
    );
    assert!(store.drop_outgoing_draft(&id, 1_001).unwrap());
    assert!(store.outgoing_drafts_awaiting().unwrap().is_empty());
}

/// ADR 0348: the operator asks whichever worker they are talking to.
#[test]
fn any_worker_changes_a_waiting_draft_and_nobody_one_being_sent() {
    let (store, worker) = hive();
    let other = store
        .create_worker(
            "Ledger",
            ProviderKind::ClaudeCode,
            "/workspace/ledger",
            false,
            0,
        )
        .unwrap()
        .id;
    let id = store
        .draft_outgoing(worker, comment("HELP-1"), None, 1_000)
        .unwrap();
    // In the same second, and still a later draft to an open card.
    store
        .draft_outgoing(other, comment("HELP-3"), Some(&id), 1_000)
        .unwrap();
    let card = store.outgoing_drafts_awaiting().unwrap().remove(0);
    assert_eq!(
        (card.worker_name.as_deref(), card.drafted_at),
        (Some("Ledger"), 1_001)
    );
    assert!(
        store
            .press_outgoing_draft(&id, 1, comment("HELP-1"))
            .is_err(),
        "the operator pressed a card that had changed"
    );
    assert_eq!(
        store.outgoing_drafts_awaiting().unwrap()[0].content,
        comment("HELP-3")
    );
    store
        .press_outgoing_draft(&id, card.revision, card.content)
        .unwrap();
    assert!(matches!(
        store.draft_outgoing(worker, comment("HELP-4"), Some(&id), 1_002),
        Err(TaskStoreError::OutgoingDraftNotWaiting)
    ));
}

#[test]
fn only_plain_addresses_and_real_keys_are_taken() {
    let (store, worker) = hive();
    let refused = |content| {
        matches!(
            store.draft_outgoing(worker, content, None, 1_000),
            Err(TaskStoreError::InvalidOutgoingDraft(_))
        )
    };
    for to in [
        &[][..],
        &["robin"],
        &["Robin <robin@example.test>"],
        &["robin@example.test,wren@example.test"],
        &["robin@example.test\nBcc: x@example.test"],
        &["robin@localhost"],
    ] {
        assert!(refused(email(to, "Hello")), "{to:?}");
    }
    assert!(refused(email(&["robin@example.test"], "  ")));
    for key in ["HELP", "204", "HELP-", "HELP-2/../3", "../HELP-2"] {
        assert!(refused(comment(key)), "{key}");
    }
    store
        .draft_outgoing(
            worker,
            email(&["robin@example.test", "Robin@example.test"], "Hello"),
            None,
            1_000,
        )
        .unwrap();
    assert_eq!(
        store.outgoing_drafts_awaiting().unwrap()[0].content,
        email(&["robin@example.test"], "Hello")
    );
}

#[test]
fn a_reply_answers_an_unfinished_tasks_newest_email_and_is_on_its_record() {
    let (store, worker) = hive();
    let message = EmailMessageSnapshot {
        integration_id: "operator-outlook",
        message_id: "message-1",
        conversation_id: "conversation-1",
        internet_message_id: Some("<one@example.test>"),
        subject: "The map will not load",
        sender_name: "Robin Vale",
        sender_address: "robin@example.test",
        received_at: 1_786_730_000,
        web_url: "https://outlook.office.com/mail/inbox/id/message-1",
        body_text: "It is blank.",
        attachments: &[],
    };
    let task = store
        .import_email_message(&message, TaskPriority::Normal)
        .unwrap()
        .task;
    let reply = |task_id| OutgoingContent::EmailReply {
        task_id,
        body: "Which phone?".into(),
    };
    let id = store
        .draft_outgoing(worker, reply(task.id), None, 1_000)
        .unwrap();
    let shown = store.outgoing_drafts_awaiting().unwrap().remove(0);
    let thread = shown.thread.unwrap();
    assert_eq!(thread.sender_address, "robin@example.test");
    assert_eq!(thread.message_id, "message-1");
    assert_eq!(needs_you_kinds(&store), ["email_reply"]);

    let plain = store
        .create_task("No email here", "/workspace/garden")
        .unwrap();
    assert!(matches!(
        store.draft_outgoing(worker, reply(plain.id), None, 1_000),
        Err(TaskStoreError::TaskHasNoEmailThread)
    ));
    assert!(
        store.press_outgoing_draft(&id, 1, reply(plain.id)).is_err(),
        "an edit cannot move a reply to another task"
    );
    store.press_outgoing_draft(&id, 1, reply(task.id)).unwrap();
    store
        .finish_outgoing_draft(&id, OutgoingOutcome::SavedAsDraft, 1_010)
        .unwrap();
    let noted: String = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT note FROM task_activity WHERE task_id = ?1 ORDER BY rowid DESC LIMIT 1",
            [task.id.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        noted,
        "The operator saved in Outlook as a draft the email reply Garden drafted when asked."
    );
}

/// A ticket drafted before a ticket could be assigned still reads.
#[test]
fn a_ticket_keeps_who_it_is_for_and_an_older_one_has_nobody() {
    let old = r#"{"kind":"jira_issue","project_key":"HELP","issue_type":"Task","summary":"Map","body":"Blank."}"#;
    let mut content = decode(old).unwrap();
    assert_eq!(encode(&content).unwrap(), old);
    let robin = OutgoingAssignee {
        account_id: "5b10:robin".into(),
        name: "Robin Vale".into(),
    };
    if let OutgoingContent::JiraIssue { assignee, .. } = &mut content {
        *assignee = Some(robin);
    }
    let (store, worker) = hive();
    store
        .draft_outgoing(worker, content.clone(), None, 1_000)
        .unwrap();
    assert_eq!(
        store.outgoing_drafts_awaiting().unwrap()[0].content,
        content
    );
}

#[test]
fn a_worker_reads_what_became_of_its_own_drafts() {
    let (store, worker) = hive();
    let other = store
        .create_worker(
            "Ledger",
            ProviderKind::ClaudeCode,
            "/workspace/ledger",
            false,
            0,
        )
        .unwrap()
        .id;
    store
        .draft_outgoing(other, comment("HELP-9"), None, 1_000)
        .unwrap();
    let outcomes = [
        (
            OutgoingOutcome::Posted("HELP-1"),
            "sent",
            None,
            Some("HELP-1"),
        ),
        (OutgoingOutcome::Sent, "sent", None, None),
        (OutgoingOutcome::SavedAsDraft, "saved", None, None),
        (
            OutgoingOutcome::Refused("no such type"),
            "refused",
            Some("no such type"),
            None,
        ),
        (
            OutgoingOutcome::Uncertain("no answer"),
            "uncertain",
            Some("no answer"),
            None,
        ),
    ];
    for (at, (outcome, ..)) in (1_001..).zip(&outcomes) {
        let id = store
            .draft_outgoing(worker, comment("HELP-1"), None, at)
            .unwrap();
        store
            .press_outgoing_draft(&id, 1, comment("HELP-2"))
            .unwrap();
        store.finish_outgoing_draft(&id, *outcome, at).unwrap();
    }
    let dropped = store
        .draft_outgoing(worker, comment("HELP-1"), None, 1_010)
        .unwrap();
    store.drop_outgoing_draft(&dropped, 1_011).unwrap();

    let records = store.outgoing_drafts_by(worker, 20).unwrap();
    assert_eq!(records.len(), 6, "only its own");
    assert_eq!(
        (records[0].id.as_str(), records[0].state.as_str()),
        (dropped.as_str(), "dropped")
    );
    assert_eq!(records[1].content, comment("HELP-2"), "the operator's edit");
    for (record, (_, state, error, key)) in records[1..].iter().rev().zip(outcomes) {
        assert_eq!(
            (
                record.state.as_str(),
                record.error.as_deref(),
                record.ticket_key.as_deref()
            ),
            (state, error, key)
        );
        assert_eq!(record.finished_at.is_some(), error.is_none(), "{state}");
    }
    assert_eq!(store.outgoing_drafts_by(worker, 2).unwrap().len(), 2);
}

#[test]
fn a_finished_draft_is_forgotten_after_thirty_days() {
    let (store, worker) = hive();
    let id = store
        .draft_outgoing(worker, comment("HELP-1"), None, 1_000)
        .unwrap();
    store.drop_outgoing_draft(&id, 1_000).unwrap();
    let kept = || -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM outgoing_drafts", [], |row| row.get(0))
            .unwrap()
    };
    store
        .draft_outgoing(
            worker,
            comment("HELP-2"),
            None,
            1_000 + KEEP_FINISHED_SECONDS,
        )
        .unwrap();
    assert_eq!(kept(), 2);
    store
        .draft_outgoing(
            worker,
            comment("HELP-3"),
            None,
            1_001 + KEEP_FINISHED_SECONDS,
        )
        .unwrap();
    assert_eq!(kept(), 2);
}

/// ADR 0342. A draft for the switchboard goes to one name, however it is
/// written, and a task cannot be pressed as a message.
#[test]
fn a_switchboard_draft_goes_to_one_name() {
    let (store, worker) = hive();
    let here = store
        .create_task("Map the garden", "/workspace/garden")
        .unwrap()
        .id;
    let task = |to: &str| OutgoingContent::SwitchboardTask {
        to: to.into(),
        body: "Draw the map.".into(),
        task_id: Some(here),
    };
    for wrong in ["", "openai, petal", "open ai", "agent:"] {
        assert!(
            matches!(
                store.draft_outgoing(worker, task(wrong), None, 1_000),
                Err(TaskStoreError::InvalidOutgoingDraft(_))
            ),
            "{wrong:?}"
        );
    }
    let id = store
        .draft_outgoing(worker, task("agent:openai"), None, 1_000)
        .unwrap();
    assert_eq!(
        store.outgoing_drafts_awaiting().unwrap()[0].content,
        task("openai")
    );
    assert_eq!(
        store.outgoing_drafts_awaiting().unwrap()[0]
            .for_task
            .as_deref(),
        Some("Map the garden")
    );
    let for_nothing = OutgoingContent::SwitchboardTask {
        to: "openai".into(),
        body: "Draw the map.".into(),
        task_id: None,
    };
    assert!(matches!(
        store.press_outgoing_draft(&id, 1, for_nothing),
        Err(TaskStoreError::InvalidOutgoingDraft(_))
    ));
    assert_eq!(needs_you_kinds(&store).len(), 1);
    let message = OutgoingContent::SwitchboardMessage {
        to: "openai".into(),
        body: "Draw the map.".into(),
    };
    assert!(matches!(
        store.press_outgoing_draft(&id, 1, message),
        Err(TaskStoreError::InvalidOutgoingDraft(_))
    ));
    store.press_outgoing_draft(&id, 1, task("petal")).unwrap();
}
