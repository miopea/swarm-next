use swarm_domain::{
    DecisionQuestion, DecisionRequestId, DecisionRequestKind, DecisionUrgency, RECORD_ORDER_ACTION,
};

use super::*;
use crate::NewDecisionRequest;

struct Asked<'a> {
    kind: DecisionRequestKind,
    actions: &'a [&'a str],
    questions: &'a [DecisionQuestion],
    command: Option<&'a str>,
}

const PLAIN: Asked<'static> = Asked {
    kind: DecisionRequestKind::Approval,
    actions: &[],
    questions: &[],
    command: None,
};

fn ask(store: &TaskStore, asked: &Asked<'_>) -> DecisionRequestId {
    let queen = store.ensure_queen("/fictional/queen").unwrap();
    let actions: Vec<String> = asked.actions.iter().map(|&one| one.to_owned()).collect();
    let task = asked.command.map(|_| {
        store
            .bind_worker_session(queen.id, swarm_domain::WorkerSessionId::new())
            .unwrap();
        store.create_task("Tidy up", "/fictional/app").unwrap().id
    });
    store
        .create_decision_request(&NewDecisionRequest {
            requesting_worker_id: queen.id,
            task_id: task,
            kind: asked.kind,
            urgency: DecisionUrgency::Normal,
            title: "Which window?",
            summary: "Two are free.",
            reason: "Fixture.",
            risk: "",
            evidence: "secret-evidence",
            suggested_action: "",
            allowed_actions: &actions,
            operator_actions: &[],
            questions: asked.questions,
            deadline: None,
            requested_command: asked.command,
            requested_script: None,
        })
        .unwrap()
        .id
}

fn said(store: &TaskStore, id: DecisionRequestId) -> PushNotice {
    let connection = store.connection().unwrap();
    notice(&connection, "decision", &format!("decision:{id}"), Some(id)).unwrap()
}

fn words(text: &str) -> PushReply {
    PushReply::Words(text.to_owned())
}

fn question(options: &[&str], multi_select: bool) -> DecisionQuestion {
    DecisionQuestion {
        header: "Window".into(),
        question: "Which window suits you?".into(),
        options: options.iter().map(|&one| one.to_owned()).collect(),
        option_descriptions: BTreeMap::from([(options[0].to_owned(), "The early one.".to_owned())]),
        multi_select,
    }
}

#[test]
fn a_card_says_who_asks_and_what_and_takes_only_its_own_choices() {
    let store = TaskStore::in_memory().unwrap();
    let id = ask(
        &store,
        &Asked {
            actions: &["Now", "Tonight", "Never"],
            ..PLAIN
        },
    );
    let notice = said(&store, id);
    assert_eq!(notice.worker.as_deref(), Some("Queen"));
    assert_eq!(notice.headline, "Which window?");
    assert_eq!(notice.detail, "Two are free.");

    let chosen = |reply| store.push_resolution(id, reply).unwrap();
    let tonight = PushResolution::Action("Tonight".into());
    assert_eq!(chosen(PushReply::Choice("Tonight".into())), tonight);
    assert_eq!(chosen(words("2")), tonight);
    assert_eq!(chosen(words(" tonight ")), tonight);
    assert_eq!(chosen(words("4")), in_words("4"));
    assert_eq!(chosen(words("0")), in_words("0"));
    assert!(matches!(
        store.push_resolution(id, PushReply::Choice("Tomorrow".into())),
        Err(TaskStoreError::InvalidDecisionResolution)
    ));
    store
        .resolve_decision_request(id, "Now", "", "test")
        .unwrap();
    assert!(matches!(
        store.push_resolution(id, words("2")),
        Err(TaskStoreError::DecisionAlreadyResolved)
    ));
}

#[test]
fn one_question_is_answered_under_its_own_heading_and_several_are_not() {
    let store = TaskStore::in_memory().unwrap();
    let one = question(&["Morning", "Evening"], false);
    let id = ask(
        &store,
        &Asked {
            questions: std::slice::from_ref(&one),
            ..PLAIN
        },
    );
    let notice = said(&store, id);
    assert_eq!(notice.detail, "Which window suits you?");
    assert_eq!(notice.context, "Two are free.");
    let PushResolution::Answers { answers, questions } = store
        .push_resolution(id, PushReply::Choice("Evening".into()))
        .unwrap()
    else {
        panic!("a question is answered, not ruled on");
    };
    assert_eq!(answers["Window"], ["Evening"]);
    // The store takes it: the options explained themselves on the card.
    store
        .answer_decision_request_from_snapshot(id, &answers, "", "test", Some(&questions))
        .unwrap();

    for several in [
        vec![question(&["Morning", "Evening"], true)],
        vec![
            one.clone(),
            DecisionQuestion {
                header: "Day".into(),
                ..one
            },
        ],
    ] {
        let id = ask(
            &store,
            &Asked {
                questions: &several,
                ..PLAIN
            },
        );
        assert_eq!(said(&store, id).answer, PushAnswer::Open);
        assert!(store.push_resolution(id, words("Evening")).is_err());
    }
}

#[test]
fn a_command_is_allowed_by_its_button_alone_and_is_never_shown() {
    let store = TaskStore::in_memory().unwrap();
    let id = ask(
        &store,
        &Asked {
            command: Some("rm -r build/old"),
            ..PLAIN
        },
    );
    let notice = said(&store, id);
    assert_eq!(notice.answer, PushAnswer::Command);
    let shown = format!("{notice:?}");
    assert!(!shown.contains("rm -r") && !shown.contains("secret-evidence"));
    assert_eq!(
        store
            .push_resolution(id, PushReply::Choice(GRANT_COMMAND_ACTION.into()))
            .unwrap(),
        PushResolution::Action(GRANT_COMMAND_ACTION.into())
    );
    for text in ["1", GRANT_COMMAND_ACTION, "Allow"] {
        assert_eq!(
            store.push_resolution(id, words(text)).unwrap(),
            in_words(text)
        );
    }
}

#[test]
fn an_order_opens_its_card_and_a_credentials_card_takes_no_typed_reply() {
    let store = TaskStore::in_memory().unwrap();
    let card = Card {
        worker: "Queen".into(),
        kind: "approval".into(),
        title: String::new(),
        summary: String::new(),
        actions: vec![RECORD_ORDER_ACTION.into()],
        questions: Vec::new(),
        command: false,
    };
    assert_eq!(card.answer(), PushAnswer::Open);
    assert!(
        card.resolution(PushReply::Choice(RECORD_ORDER_ACTION.into()))
            .is_err()
    );

    let id = ask(
        &store,
        &Asked {
            kind: DecisionRequestKind::Credentials,
            actions: &["It is in 1Password"],
            ..PLAIN
        },
    );
    assert!(store.push_resolution(id, words("hunter2")).is_err());
    assert!(
        store
            .push_resolution(id, PushReply::Choice("It is in 1Password".into()))
            .is_ok()
    );
}

/// Every kind of item Needs you lists has words of its own, so none falls back
/// to a notification that says nothing.
#[test]
fn every_other_item_says_what_it_is() {
    let store = TaskStore::in_memory().unwrap();
    let worker = store.ensure_queen("/fictional/queen").unwrap();
    let task = store.create_task("Fix the gate", "/fictional/app").unwrap();
    let connection = store.connection().unwrap();
    connection
        .execute(
            "UPDATE tasks SET assigned_worker_id = ?1 WHERE id = ?2",
            params![worker.id.to_string(), task.id.to_string()],
        )
        .unwrap();
    for source in [
        "email-reply",
        "jira-resolution",
        "jira-reply",
        "github-review",
        "queen-late",
    ] {
        let said = notice(&connection, "", &format!("{source}:{}:9", task.id), None).unwrap();
        assert_eq!(said.worker.as_deref(), Some("Queen"), "{source}");
        assert_eq!(said.detail, "Fix the gate", "{source}");
        assert_eq!(said.answer, PushAnswer::Open, "{source}");
    }
    connection
        .execute(
            "INSERT INTO permission_prompts (worker_id, tool, opened_at) VALUES (?1, 'Bash', 9)",
            [worker.id.to_string()],
        )
        .unwrap();
    let said = notice(
        &connection,
        "",
        &format!("permission:{}:9", worker.id),
        None,
    )
    .unwrap();
    assert!(said.detail.contains("Bash"), "{said:?}");
    connection
        .execute(
            "INSERT INTO outgoing_drafts (id, kind, content, drafted_by, drafted_at)
             VALUES (?1, 'email', ?2, ?3, 9)",
            params![
                task.id.to_string(),
                r#"{"kind":"email","to":["a@example.org"],"subject":"Hello","body":"Private"}"#,
                worker.id.to_string()
            ],
        )
        .unwrap();
    let said = notice(&connection, "", &format!("outgoing:{}", task.id), None).unwrap();
    assert_eq!(said.detail, "Hello");
    assert!(!format!("{said:?}").contains("Private"));
    for source in ["held-deliveries", "queen-automation:x", "assist:x"] {
        assert_ne!(
            notice(&connection, "", source, None).unwrap().detail,
            "Something is waiting for you.",
            "{source}"
        );
    }
}
