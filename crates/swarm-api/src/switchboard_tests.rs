use std::{os::unix::fs::PermissionsExt as _, sync::Mutex};

use axum::{
    Router,
    body::{Body, Bytes},
    http::Request,
    routing::post,
};
use p256::ecdsa::{VerifyingKey, signature::Verifier};
use tower::ServiceExt as _;

use super::*;

const CLIENT_ID: &str = "sbb_test-client";

/// What the stand-in switchboard saw, and how it answers next.
#[derive(Default)]
pub(crate) struct Seen {
    /// The public key the agent's card was given.
    registered: Option<Value>,
    /// Every tool call, in order.
    pub(crate) calls: Vec<Value>,
    sign_ins: usize,
    /// Answers for the next `/mcp` requests, before the ordinary one.
    next: Vec<(StatusCode, Value)>,
    without: Option<&'static str>,
    /// What the next event streams say. With none, events are refused.
    pub(crate) streams: Vec<String>,
}

impl Seen {
    pub(crate) fn calls_last(&self) -> Value {
        self.calls.last().cloned().unwrap_or_default()
    }
}

/// A stand-in for the switchboard, which checks a sign-in as the real one does.
pub(crate) struct Outside {
    pub(crate) address: String,
    pub(crate) seen: Arc<Mutex<Seen>>,
}

fn decoded(part: &str) -> Vec<u8> {
    Base64UrlUnpadded::decode_vec(part).unwrap()
}

/// Whether `body` is a client-credentials request signed by the registered key.
fn signed_in(seen: &Seen, body: &[u8], endpoint: &str) -> bool {
    let form = Url::parse(&format!(
        "https://form.invalid/?{}",
        String::from_utf8_lossy(body)
    ))
    .unwrap();
    let field = |name: &str| {
        form.query_pairs()
            .find_map(|(key, value)| (key == name).then(|| value.into_owned()))
            .unwrap_or_default()
    };
    let Some(jwk) = &seen.registered else {
        return false;
    };
    let mut point = vec![4_u8];
    point.extend(decoded(jwk["x"].as_str().unwrap()));
    point.extend(decoded(jwk["y"].as_str().unwrap()));
    let key = VerifyingKey::from_sec1_bytes(&point).unwrap();
    let assertion = field("client_assertion");
    let (signed, signature) = assertion.rsplit_once('.').unwrap();
    let claims: Value =
        serde_json::from_slice(&decoded(signed.split_once('.').unwrap().1)).unwrap();
    field("grant_type") == "client_credentials"
        && claims["iss"] == CLIENT_ID
        && claims["sub"] == CLIENT_ID
        && claims["aud"] == endpoint
        && key
            .verify(
                signed.as_bytes(),
                &Signature::from_slice(&decoded(signature)).unwrap(),
            )
            .is_ok()
}

/// The stream, as the real switchboard takes and refuses a request for one. It
/// wants the revision, the method and the event's name in the headers too.
fn events(seen: &mut Seen, headers: &HeaderMap, body: &Value) -> Response {
    let version = &body["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"];
    assert_eq!(headers["mcp-protocol-version"], version.as_str().unwrap());
    assert_eq!(headers["mcp-method"], "events/stream");
    assert_eq!(
        headers["mcp-name"],
        body["params"]["name"].as_str().unwrap()
    );
    if seen.streams.is_empty() {
        let no = json!({ "code": -32024, "message": "Its owner has not turned on MCP Events." });
        return Json(json!({ "jsonrpc": "2.0", "id": 1, "error": no })).into_response();
    }
    let says = seen.streams.remove(0);
    ([(header::CONTENT_TYPE, "text/event-stream")], says).into_response()
}

pub(crate) async fn outside() -> Outside {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let endpoint = format!("{origin}/oauth/token");
    let (tokens, calls) = (Arc::clone(&seen), Arc::clone(&seen));
    let app = Router::new()
        .route(
            "/oauth/token",
            post(move |body: Bytes| async move {
                let mut seen = tokens.lock().unwrap();
                if !signed_in(&seen, &body, &endpoint) {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({ "error": "invalid_client" })),
                    );
                }
                seen.sign_ins += 1;
                (
                    StatusCode::OK,
                    Json(json!({ "access_token": "a-token", "expires_in": 3600 })),
                )
            }),
        )
        .route(
            "/mcp",
            post(
                move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    assert_eq!(headers[header::AUTHORIZATION], "Bearer a-token");
                    let mut seen = calls.lock().unwrap();
                    if body["method"] == "events/stream" {
                        return events(&mut seen, &headers, &body);
                    }
                    if body["method"] == "tools/list" {
                        let tools: Vec<Value> = TOOLS_USED
                            .iter()
                            .filter(|name| seen.without != Some(**name))
                            .map(|name| json!({ "name": name }))
                            .collect();
                        return (
                            StatusCode::OK,
                            Json(
                                json!({ "jsonrpc": "2.0", "id": 1, "result": { "tools": tools } }),
                            ),
                        )
                            .into_response();
                    }
                    seen.calls.push(body["params"].clone());
                    if !seen.next.is_empty() {
                        let (status, answer) = seen.next.remove(0);
                        return (status, Json(answer)).into_response();
                    }
                    (StatusCode::OK, Json(said(&json!({ "seq": 7 }), false))).into_response()
                },
            ),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Outside {
        address: format!("{origin}/mcp"),
        seen,
    }
}

/// A tool's answer, as the switchboard wraps one.
pub(crate) fn said(answer: &Value, is_error: bool) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "result": {
        "content": [{ "type": "text", "text": answer.to_string() }],
        "isError": is_error,
    }})
}

impl Outside {
    /// A Hive whose key is registered here, connected.
    pub(crate) async fn connected(&self, directory: &Path) -> Switchboard {
        let hive = Switchboard::kept_at(directory.join("secrets/switchboard.json")).unwrap();
        hive.make_key().unwrap();
        self.register(&hive);
        hive.connect(&self.address, CLIENT_ID).await.unwrap();
        hive
    }

    fn register(&self, hive: &Switchboard) {
        let shown = hive.status().unwrap().public_key.unwrap();
        self.seen.lock().unwrap().registered = Some(serde_json::from_str(&shown).unwrap());
    }

    pub(crate) fn answers_next(&self, answers: Vec<(StatusCode, Value)>) {
        self.seen.lock().unwrap().next = answers;
    }

    /// A link to a task there, as intake files it.
    pub(crate) fn link(&self, task: Uuid) -> String {
        self.address.replace("/mcp", &format!("/tasks/{task}"))
    }
}

/// The whole way in: a key is made once, only its public half is shown, the
/// sign-in it signs is accepted, and it is all still there after a restart.
#[tokio::test]
async fn a_hive_signs_in_with_its_own_key_and_keeps_it_private() {
    let outside = outside().await;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("secrets/switchboard.json");
    let hive = Switchboard::kept_at(path.clone()).unwrap();
    assert_eq!(hive.status().unwrap().state, "no_key");
    assert!(hive.connect(&outside.address, CLIENT_ID).await.is_err());

    hive.make_key().unwrap();
    let shown = hive.status().unwrap();
    assert_eq!(shown.state, "waiting_for_client_id");
    let jwk: Value = serde_json::from_str(shown.public_key.as_deref().unwrap()).unwrap();
    assert!(jwk.get("d").is_none());
    hive.make_key().unwrap();
    assert_eq!(
        hive.status().unwrap().public_key,
        shown.public_key,
        "a second press must not replace a key the card already trusts"
    );

    let unknown = hive.connect(&outside.address, CLIENT_ID).await.unwrap_err();
    assert!(
        unknown.contains("does not know this Hive's key"),
        "{unknown}"
    );
    assert_eq!(hive.status().unwrap().state, "waiting_for_client_id");

    outside.register(&hive);
    hive.connect(&outside.address, CLIENT_ID).await.unwrap();
    let secret = hive.stored().unwrap().private_key;
    let status = serde_json::to_string(&hive.status().unwrap()).unwrap();
    assert!(status.contains("connected") && !status.contains(&secret));

    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);

    let restarted = Switchboard::kept_at(path.clone()).unwrap();
    assert_eq!(restarted.status().unwrap().state, "connected");
    restarted.call("read_thread", &json!({})).await.unwrap();

    restarted.disconnect().unwrap();
    assert!(!path.exists());
    assert_eq!(restarted.status().unwrap().state, "no_key");
}

/// RFC 7638's members in its order: a card showing another thumbprint would
/// have the operator reject the right key.
#[test]
fn the_thumbprint_is_the_hash_of_the_key_as_shown() {
    let (jwk, thumbprint) = public_jwk(&new_key().unwrap());
    let fields: Value = serde_json::from_str(&jwk).unwrap();
    let required = format!(
        r#"{{"crv":"P-256","kty":"EC","x":{},"y":{}}}"#,
        fields["x"], fields["y"]
    );
    assert_eq!(
        thumbprint,
        Base64UrlUnpadded::encode_string(&Sha256::digest(required.as_bytes()))
    );
}

#[tokio::test]
async fn a_connection_that_may_not_write_is_not_kept() {
    let outside = outside().await;
    outside.seen.lock().unwrap().without = Some("update_task");
    let hive = Switchboard::kept_at(
        tempfile::tempdir()
            .unwrap()
            .path()
            .join("secrets/switchboard.json"),
    )
    .unwrap();
    hive.make_key().unwrap();
    outside.register(&hive);
    let why = hive.connect(&outside.address, CLIENT_ID).await.unwrap_err();
    assert!(why.contains("may not read and write"), "{why}");
    assert_eq!(hive.status().unwrap().state, "waiting_for_client_id");
}

/// The thread is what the link names on the connected switchboard, and no
/// other link reaches one.
#[tokio::test]
async fn only_a_link_on_the_connected_switchboard_names_a_thread() {
    let outside = outside().await;
    let directory = tempfile::tempdir().unwrap();
    let hive = outside.connected(directory.path()).await;
    let (task, other) = (Uuid::now_v7(), Uuid::now_v7());
    let link = outside.link(task);
    assert_eq!(hive.place_named_by(Some(&link)), Some(Place::Task(task)));
    let conversation = format!(
        "{}?message={}",
        hive.link_to_conversation(task).unwrap(),
        Uuid::now_v7()
    );
    assert_eq!(
        hive.place_named_by(Some(&conversation)),
        Some(Place::Conversation(task))
    );
    let elsewhere = format!("https://other.example/conversations/{task}");
    assert_eq!(hive.place_named_by(Some(&elsewhere)), None);
    for wrong in [
        format!("https://elsewhere.example/tasks/{task}"),
        format!("https://elsewhere.example/{link}"),
        link.replace("http://", "http://someone@elsewhere.example/"),
        outside.link(task) + &format!("?and={other}"),
        outside.address.clone(),
        "not a link".to_owned(),
    ] {
        assert_eq!(hive.place_named_by(Some(&wrong)), None, "{wrong}");
    }
    assert_eq!(hive.place_named_by(None), None);
    assert_eq!(Switchboard::default().place_named_by(Some(&link)), None);
}

/// A write whose answer was lost goes again under the same id. One still
/// unknown after that is never called refused, and a refusal is never retried.
#[tokio::test]
async fn a_lost_answer_is_sent_again_once_and_a_refusal_is_not() {
    let outside = outside().await;
    let directory = tempfile::tempdir().unwrap();
    let hive = outside.connected(directory.path()).await;
    let write = json!({ "client_id": "one", "body": "Hello." });
    let lost = || (StatusCode::BAD_GATEWAY, Value::Null);
    let no = || {
        let no = json!({ "error": "invalid", "message": "Not yours." });
        (StatusCode::OK, said(&no, true))
    };
    let sent = || std::mem::take(&mut outside.seen.lock().unwrap().calls);

    outside.answers_next(vec![lost()]);
    assert_eq!(
        hive.call("send_message", &write).await,
        Ok(json!({ "seq": 7 }))
    );
    let calls = sent();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0], calls[1]);

    for answers in [vec![lost(), lost()], vec![lost(), no()]] {
        outside.answers_next(answers);
        assert!(matches!(
            hive.call("send_message", &write).await,
            Err(SwitchboardError::Uncertain(_))
        ));
        assert_eq!(sent().len(), 2);
    }

    outside.answers_next(vec![no()]);
    let refused = hive.call("send_message", &write).await;
    assert!(
        matches!(&refused, Err(SwitchboardError::Refused(why)) if why.contains("Not yours.")),
        "{refused:?}"
    );
    assert_eq!(sent().len(), 1);
}

/// A token ended early is replaced once, and a Hive the switchboard dropped is
/// told so instead of signing in for ever.
#[tokio::test]
async fn a_refused_token_is_replaced_once() {
    let outside = outside().await;
    let directory = tempfile::tempdir().unwrap();
    let hive = outside.connected(directory.path()).await;
    let ended = || (StatusCode::UNAUTHORIZED, Value::Null);
    hive.call("read_thread", &json!({})).await.unwrap();
    hive.call("read_thread", &json!({})).await.unwrap();
    let before = outside.seen.lock().unwrap().sign_ins;
    assert_eq!(before, 2, "one to connect, and one the two calls share");

    outside.answers_next(vec![ended()]);
    hive.call("read_thread", &json!({})).await.unwrap();
    assert_eq!(outside.seen.lock().unwrap().sign_ins, before + 1);

    outside.answers_next(vec![ended(), ended()]);
    let dropped = hive.call("read_thread", &json!({})).await;
    assert!(
        matches!(&dropped, Err(SwitchboardError::Refused(why)) if why.contains("no longer accepts")),
        "{dropped:?}"
    );
}

#[test]
fn an_address_or_client_id_that_cannot_be_right_is_refused() {
    for wrong in [
        "http://switchboard.example/mcp",
        "https://me:secret@switchboard.example/mcp",
        "https://switchboard.example/mcp?key=1",
        "switchboard",
    ] {
        assert!(checked_address(wrong).is_err(), "{wrong}");
    }
    assert!(checked_address(DEFAULT_ADDRESS).is_ok());
    for wrong in ["", "sbb_", "client", "sbb_a b"] {
        assert!(checked_client_id(wrong).is_err(), "{wrong}");
    }
}

/// Settings is the operator's: no route answers without their token.
#[tokio::test]
async fn the_settings_routes_need_the_operator() {
    let app = crate::router(AppState::default().with_terminal_host(
        swarm_terminal::HostClient::new("/tmp/fictional-missing.sock"),
        "secret",
    ));
    for (method, path, body) in [
        ("GET", "", ""),
        ("POST", "/key", ""),
        (
            "PUT",
            "",
            r#"{"address":"https://a.example/mcp","client_id":"sbb_a"}"#,
        ),
        ("DELETE", "", ""),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(format!("/api/v1/integrations/switchboard{path}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
    }
}
