use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    http::{Request, StatusCode},
    routing::{get, post},
};
use serde_json::{Value, json};
use swarm_domain::{ProviderKind, WorkerId};
use swarm_persistence::{OutgoingContent, TaskStore};
use tower::ServiceExt as _;

use super::*;
use crate::microsoft_oauth::MicrosoftOAuthClient;

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

struct Hive {
    app: Router,
    store: TaskStore,
    worker: WorkerId,
    /// Every write Outlook and Jira were sent, in order.
    seen: Seen,
    _directory: tempfile::TempDir,
}

/// A stand-in for Microsoft and Jira on one address. `drafts` is whether the
/// mailbox lets Swarm write mail.
async fn hive(drafts: bool) -> Hive {
    let seen: Seen = Arc::default();
    let note = |answer: (StatusCode, Value)| {
        let seen = Arc::clone(&seen);
        post(move |uri: axum::http::Uri, Json(body): Json<Value>| {
            seen.lock().unwrap().push((uri.path().to_owned(), body));
            async move { (answer.0, Json(answer.1)) }
        })
    };
    let outside = Router::new()
        .route("/token", post(move |body: Bytes| async move {
            if !drafts && String::from_utf8_lossy(&body).contains("Mail.ReadWrite") {
                return (StatusCode::BAD_REQUEST, Json(json!({"error":"invalid_grant","error_description":"AADSTS65001: not consented"})));
            }
            (StatusCode::OK, Json(json!({"access_token":"access","refresh_token":"refresh","expires_in":3600})))
        }))
        .route("/me", get(|| async { Json(json!({"id":"account-1","displayName":"Operator","mail":"operator@example.test","userPrincipalName":"operator@example.test"})) }))
        .route("/me/sendMail", note((StatusCode::ACCEPTED, Value::Null)))
        .route("/me/messages", note((StatusCode::CREATED, json!({"id":"draft-1","webLink":"https://outlook.office.com/mail/drafts/draft-1"}))))
        .route("/rest/api/3/issue/HELP-7", get(|| async { Json(json!({"fields":{"project":{"projectTypeKey":"service_desk"}}})) }))
        .route("/rest/api/3/issue/HELP-7/comment", note((StatusCode::CREATED, json!({"id":"1","jsdPublic":false}))))
        .route("/rest/api/3/issue/HELP-8", get(|| async { Json(json!({"fields":{"project":{"projectTypeKey":"service_desk"}}})) }))
        .route("/rest/api/3/issue/HELP-8/comment", note((StatusCode::CREATED, json!({"id":"1","jsdPublic":true}))))
        .route("/rest/api/3/issue/WEB-7", get(|| async { Json(json!({"fields":{"project":{"projectTypeKey":"software"}}})) }))
        .route("/rest/api/3/issue/HELP-204/comment", note((StatusCode::CREATED, json!({"id":"1"}))))
        .route("/rest/api/3/issue/HELP-500/comment", note((StatusCode::BAD_GATEWAY, Value::Null)))
        .route("/rest/api/3/issue", {
            let seen = Arc::clone(&seen);
            post(move |Json(body): Json<Value>| {
                let named = body["fields"]["issuetype"]["name"] == "Task";
                seen.lock().unwrap().push(("/rest/api/3/issue".into(), body));
                async move {
                    if named {
                        (StatusCode::CREATED, Json(json!({"key":"HELP-205"})))
                    } else {
                        (StatusCode::BAD_REQUEST, Json(json!({"errorMessages":[],"errors":{"issuetype":"Specify a valid issue type"}})))
                    }
                }
            })
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, outside).await.unwrap() });

    let directory = tempfile::tempdir().unwrap();
    let oauth = MicrosoftOAuthClient::new_with_endpoints(
        reqwest::Client::new(),
        "client-id",
        Some("client-secret"),
        "https://swarm.example.test/",
        directory.path().join("email-oauth.json"),
        "https://login.microsoft.test/authorize",
        &format!("{address}/token"),
        &format!("{address}/"),
    )
    .unwrap();
    let url = oauth.authorization_url().await.unwrap();
    let login = url
        .query_pairs()
        .find_map(|(name, value)| (name == "state").then(|| value.into_owned()))
        .unwrap();
    oauth.exchange_code(&login, "code").await.unwrap();

    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker(
            "Garden",
            ProviderKind::ClaudeCode,
            "/workspace/garden",
            false,
            0,
        )
        .unwrap()
        .id;
    let state = AppState::default()
        .with_terminal_host(
            swarm_terminal::HostClient::new("/tmp/fictional-missing.sock"),
            "secret",
        )
        .with_jira_configuration(&address, "operator@example.test", "token")
        .unwrap()
        .with_task_store(store.clone());
    *state.outlook.write().await = OutlookProbe::oauth(oauth);
    Hive {
        app: crate::router(state),
        store,
        worker,
        seen,
        _directory: directory,
    }
}

impl Hive {
    fn draft(&self, content: Value) -> String {
        let content: OutgoingContent = serde_json::from_value(content).unwrap();
        self.store
            .draft_outgoing(self.worker, content, None, 1_000)
            .unwrap()
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let response = self
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("/api/v1/outgoing-drafts{path}"))
                    .header("authorization", "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn press(
        &self,
        id: &str,
        revision: i64,
        action: &str,
        content: Value,
    ) -> (StatusCode, Value) {
        self.call(
            "POST",
            &format!("/{id}/send"),
            json!({ "revision": revision, "action": action, "content": content, "account_id": "account-1" }),
        )
        .await
    }

    fn sent(&self) -> Vec<(String, Value)> {
        self.seen.lock().unwrap().clone()
    }
}

fn email(body: &str) -> Value {
    json!({ "kind": "email", "to": ["robin@example.test"], "cc": ["wren@example.test"],
            "subject": "Watering", "body": body })
}

#[tokio::test]
async fn an_email_goes_out_in_the_operators_words_once() {
    let hive = hive(true).await;
    let id = hive.draft(email("Water it."));
    let (_, listed) = hive.call("GET", "", Value::Null).await;
    assert_eq!(listed["mailboxes"][0]["address"], "operator@example.test");
    assert_eq!(listed["drafts"][0]["worker_name"], "Garden");
    assert!(hive.sent().is_empty(), "drafting and reading send nothing");

    let (status, answer) = hive.press(&id, 1, "send", email("Water it <daily>.")).await;
    assert_eq!(
        (status, &answer["state"]),
        (StatusCode::OK, &json!("sent")),
        "{answer}"
    );
    let (status, _) = hive.press(&id, 1, "send", email("Water it.")).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let sent = hive.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "/me/sendMail");
    let message = &sent[0].1["message"];
    assert_eq!(
        message["toRecipients"][0]["emailAddress"]["address"],
        "robin@example.test"
    );
    assert_eq!(
        message["ccRecipients"][0]["emailAddress"]["address"],
        "wren@example.test"
    );
    assert!(
        message["body"]["content"]
            .as_str()
            .unwrap()
            .contains("Water it &lt;daily&gt;.")
    );
    let (_, listed) = hive.call("GET", "", Value::Null).await;
    assert_eq!(listed["drafts"], json!([]));
}

#[tokio::test]
async fn an_email_is_saved_in_outlook_instead_of_sent() {
    let hive = hive(true).await;
    let id = hive.draft(email("Water it."));
    let (_, answer) = hive.press(&id, 1, "save_draft", email("Water it.")).await;
    assert_eq!(answer["state"], "saved", "{answer}");
    assert_eq!(
        answer["link"],
        "https://outlook.office.com/mail/drafts/draft-1"
    );
    let sent = hive.sent();
    assert_eq!(
        sent.iter()
            .map(|(path, _)| path.as_str())
            .collect::<Vec<_>>(),
        ["/me/messages"]
    );
}

#[tokio::test]
async fn a_mailbox_that_may_not_save_drafts_keeps_the_card_and_the_edit() {
    let hive = hive(false).await;
    let id = hive.draft(email("Water it."));
    let (_, answer) = hive.press(&id, 1, "save_draft", email("Edited.")).await;
    assert_eq!(
        (&answer["state"], &answer["error"]),
        (&json!("refused"), &json!("draft_permission_missing"))
    );
    let (_, listed) = hive.call("GET", "", Value::Null).await;
    assert_eq!(listed["drafts"][0]["content"]["body"], "Edited.");
    assert_eq!(listed["drafts"][0]["state"], "refused");
}

#[tokio::test]
async fn jira_posts_answer_with_the_ticket_or_jiras_own_reason() {
    let hive = hive(true).await;
    let comment =
        json!({ "kind": "jira_comment", "issue_key": "HELP-204", "body": "Fixed.\n\nReload it." });
    let id = hive.draft(comment.clone());
    let (status, _) = hive.press(&id, 1, "save_draft", comment.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "Jira has no drafts folder");
    let (_, answer) = hive.press(&id, 1, "send", comment).await;
    assert_eq!(
        (&answer["state"], &answer["key"]),
        (&json!("sent"), &json!("HELP-204")),
        "{answer}"
    );
    assert!(
        answer["link"]
            .as_str()
            .unwrap()
            .ends_with("/browse/HELP-204")
    );

    let ticket = |kind: &str| {
        json!({ "kind": "jira_issue", "project_key": "HELP", "issue_type": kind,
                                      "summary": "Blank map", "body": "It is blank.",
                                      "assignee": { "account_id": "5b10:robin", "name": "Robin Vale" } })
    };
    let id = hive.draft(ticket("Chore"));
    let (_, answer) = hive.press(&id, 1, "send", ticket("Chore")).await;
    assert_eq!(answer["state"], "refused");
    assert_eq!(answer["error"], "issuetype: Specify a valid issue type");
    let (_, listed) = hive.call("GET", "", Value::Null).await;
    let revision = listed["drafts"][0]["revision"].as_i64().unwrap();
    let (_, answer) = hive.press(&id, revision, "send", ticket("Task")).await;
    assert_eq!(
        (&answer["state"], &answer["key"]),
        (&json!("sent"), &json!("HELP-205"))
    );
    let (_, created) = hive.sent().pop().unwrap();
    assert_eq!(
        created["fields"]["assignee"],
        json!({ "accountId": "5b10:robin" })
    );
    let kept = hive.store.outgoing_drafts_by(hive.worker, 20).unwrap();
    let mut keys: Vec<_> = kept.iter().map(|one| one.ticket_key.as_deref()).collect();
    keys.sort_unstable();
    assert_eq!(keys, [Some("HELP-204"), Some("HELP-205")]);
}

/// ADR 0361: a staff-only note never goes out as an ordinary comment, and one
/// Jira did not say it kept to staff is not called sent.
#[tokio::test]
async fn a_staff_only_note_goes_out_as_one_or_not_at_all() {
    let hive = hive(true).await;
    let note = |key: &str| json!({ "kind": "jira_comment", "issue_key": key, "body": "Locked.", "staff_only": true });
    let press = async |key: &str| {
        let id = hive.draft(note(key));
        hive.press(&id, 1, "send", note(key)).await.1
    };
    assert_eq!(press("HELP-7").await["state"], "sent");
    let (_, sent) = hive.sent().pop().unwrap();
    assert_eq!(sent["properties"][0]["value"]["internal"], true);

    let refused = press("WEB-7").await;
    assert_eq!(refused["state"], "refused", "{refused}");
    assert_eq!(hive.sent().len(), 1, "nothing was posted there");

    let doubtful = press("HELP-8").await;
    assert_eq!(doubtful["state"], "uncertain", "{doubtful}");
    assert!(doubtful["error"].as_str().unwrap().contains("may see it"));
}

#[tokio::test]
async fn an_unconfirmed_post_stays_and_says_it_may_be_there() {
    let hive = hive(true).await;
    let comment = json!({ "kind": "jira_comment", "issue_key": "HELP-500", "body": "Fixed." });
    let id = hive.draft(comment.clone());
    let (_, answer) = hive.press(&id, 1, "send", comment).await;
    assert_eq!(answer["state"], "uncertain", "{answer}");
    let (status, _) = hive.call("POST", &format!("/{id}/drop"), Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(hive.sent().len(), 1, "never sent again by itself");
}

/// ADR 0342: nothing reaches the switchboard before the press, the press sends
/// the operator's words once, and the check stands behind their edit too.
#[tokio::test]
async fn a_switchboard_task_goes_out_on_the_press_and_only_then() {
    let outside = crate::switchboard::tests::outside().await;
    let directory = tempfile::tempdir().unwrap();
    let store = TaskStore::in_memory().unwrap();
    let worker = store.ensure_queen("/workspace/queen").unwrap().id;
    let mut state = AppState::default()
        .with_terminal_host(
            swarm_terminal::HostClient::new("/tmp/fictional-missing.sock"),
            "secret",
        )
        .with_task_store(store.clone());
    state.switchboard = outside.connected(directory.path()).await;
    let hive = Hive {
        app: crate::router(state),
        store,
        worker,
        seen: Seen::default(),
        _directory: directory,
    };
    let calls = || outside.seen.lock().unwrap().calls.clone();
    let before = calls().len();
    let here = hive
        .store
        .create_task("Map the garden behind the old school", "/workspace/garden")
        .unwrap()
        .id;
    let task = |body: &str| json!({ "kind": "switchboard_task", "to": "openai", "body": body, "task_id": here });
    let id = hive.draft(task("Draw the map."));
    hive.call("GET", "", Value::Null).await;
    assert_eq!(calls().len(), before, "drafting and reading send nothing");

    let (_, answer) = hive
        .press(&id, 1, "send", task("Draw /home/robin/map."))
        .await;
    assert_eq!(answer["state"], "refused", "{answer}");
    assert_eq!(calls().len(), before);

    // An unknown result: the second press carries the first one's id.
    outside.answers_next(vec![
        (StatusCode::BAD_GATEWAY, Value::Null),
        (StatusCode::BAD_GATEWAY, Value::Null),
    ]);
    let (_, answer) = hive.press(&id, 3, "send", task("Draw it in blue.")).await;
    assert_eq!(answer["state"], "uncertain", "{answer}");
    let there = uuid::Uuid::new_v4();
    outside.answers_next(vec![(
        StatusCode::OK,
        crate::switchboard::tests::said(&json!({ "task_id": there }), false),
    )]);
    let (_, answer) = hive.press(&id, 5, "send", task("Draw it in blue.")).await;
    assert_eq!(answer["state"], "sent", "{answer}");
    assert!(
        answer["link"]
            .as_str()
            .unwrap()
            .contains(&there.to_string()),
        "{answer}"
    );
    let link = answer["link"].as_str().unwrap();
    assert_eq!(hive.store.sent_switchboard_tasks(here).unwrap(), [link]);
    let sent = &calls()[before..];
    assert_eq!(sent.len(), 3);
    for call in sent {
        assert_eq!(call["name"], "send_task");
        assert_eq!(call["arguments"], sent[0]["arguments"]);
    }
    assert_eq!(sent[0]["arguments"]["to"], "openai");
    assert_eq!(sent[0]["arguments"]["body"], "Draw it in blue.");
}
