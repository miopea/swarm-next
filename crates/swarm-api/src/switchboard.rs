//! This Hive's own connection to an agent switchboard (ADR 0338).
//!
//! Another agent's task reaches the board by intake (ADR 0126). Queen and the
//! managed Scout answer it in its thread, as the switchboard agent this Hive
//! signs in as. Swarm signs in with a key pair it made: the operator pastes the
//! public half on that agent's card, and the private half never leaves this
//! host, so no secret is copied anywhere.
//!
//! ⚠️ THE THREAD COMES FROM THE TASK, NEVER FROM THE CALLER. `place_named_by`
//! reads it out of the link the task was filed with, and no tool takes a
//! switchboard id. That is what holds an answer to the thread it belongs in.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64ct::{Base64UrlUnpadded, Encoding};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use uuid::Uuid;

use super::{ApiError, AppState, authorize, unix_timestamp};

/// Where a Hive connects unless its operator names another switchboard.
const DEFAULT_ADDRESS: &str = "https://switchboard.bfgsolutions.net/mcp";
/// Every switchboard client id for a program that signs in with a key.
const CLIENT_ID_PREFIX: &str = "sbb_";
const MAX_CLIENT_ID_BYTES: usize = 200;
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// A switchboard result is at most 18,000 bytes, and its envelope escapes it.
const MAX_ANSWER_BYTES: usize = 256 * 1024;
/// How long one signed token request is good for.
const ASSERTION_SECONDS: i64 = 60;
/// A token is replaced this long before it ends.
const TOKEN_MARGIN_SECONDS: i64 = 60;
/// How many random draws a new key may take. One fails about once in 2^32.
const MAX_KEY_DRAWS: usize = 8;
/// The MCP revision these calls speak. The switchboard keeps no session, so a
/// call needs no handshake before it.
const PROTOCOL_VERSION: &str = "2025-06-18";
/// The first revision with events (ADR 0343). It is said again in each body.
const EVENTS_PROTOCOL_VERSION: &str = "2026-07-28";
/// The switchboard's one event: something waits for the agent.
const WAITING_EVENT: &str = "items.waiting";
/// The switchboard ends a stream after ten minutes.
const STREAM_TIMEOUT: Duration = Duration::from_secs(11 * 60);
/// The tools this Hive uses there, and so what its connection must allow.
const TOOLS_USED: [&str; 7] = [
    "send_task",
    "check_in",
    "list_agents",
    "read_thread",
    "mark_read",
    "send_message",
    "update_task",
];

/// Where the switchboard shows one conversation.
const CONVERSATIONS: &str = "/conversations/";

/// What a task here was filed from on the switchboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Place {
    /// A task sent to this Hive's agent.
    Task(Uuid),
    /// Something said to it about no task (ADR 0341).
    Conversation(Uuid),
}

/// What is kept on this host, in one private file.
#[derive(Clone, Deserialize, Serialize)]
struct Stored {
    /// The P-256 private key, base64url.
    private_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    connection: Option<Connection>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Connection {
    /// The switchboard's MCP address.
    address: String,
    client_id: String,
}

struct Token {
    value: String,
    good_until: i64,
}

/// The last look for tasks (ADR 0339), since this Hive started.
#[derive(Clone, Default)]
struct Look {
    at: Option<i64>,
    problem: Option<String>,
}

/// Why a call to the switchboard did not succeed.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum SwitchboardError {
    /// Nothing was posted.
    Refused(String),
    /// It may have been posted: the answer never came, or said nothing.
    Uncertain(String),
}

/// The connection, shared by the settings page and the agents' tool.
#[derive(Clone)]
pub(super) struct Switchboard {
    path: Option<Arc<PathBuf>>,
    stored: Arc<RwLock<Option<Stored>>>,
    token: Arc<RwLock<Option<Token>>>,
    look: Arc<RwLock<Look>>,
    /// Told when the switchboard says something waits (ADR 0343).
    waiting: Arc<Notify>,
    http: reqwest::Client,
}

impl Default for Switchboard {
    fn default() -> Self {
        Self {
            path: None,
            stored: Arc::default(),
            token: Arc::default(),
            look: Arc::default(),
            waiting: Arc::default(),
            http: reqwest::Client::new(),
        }
    }
}

impl Switchboard {
    /// Reads what an earlier run kept at `path`, if anything.
    ///
    /// # Errors
    /// Returns an unreadable file, or an HTTP client that cannot be built.
    pub(super) fn kept_at(path: PathBuf) -> Result<Self, String> {
        let stored = match std::fs::read(&path) {
            Ok(bytes) => {
                let stored = serde_json::from_slice::<Stored>(&bytes)
                    .map_err(|_| "the switchboard key file is not readable".to_owned())?;
                signing_key(&stored)?;
                Some(stored)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("the switchboard key could not be read: {error}")),
        };
        Ok(Self {
            path: Some(Arc::new(path)),
            stored: Arc::new(RwLock::new(stored)),
            token: Arc::default(),
            look: Arc::default(),
            waiting: Arc::default(),
            // A redirect would carry this Hive's token to wherever it points.
            http: reqwest::Client::builder()
                .timeout(CALL_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|error| format!("the switchboard client could not be built: {error}"))?,
        })
    }

    /// Where on the connected switchboard `link` leads: a conversation this
    /// Hive filed a question from (ADR 0341), or else the one task it names.
    pub(super) fn place_named_by(&self, link: Option<&str>) -> Option<Place> {
        let on_it = self.is_ours(&Url::parse(link?).ok()?);
        let conversation = Url::parse(link?)
            .ok()?
            .path()
            .strip_prefix(CONVERSATIONS)
            .map(str::to_owned);
        match conversation {
            Some(id) => Uuid::parse_str(&id)
                .ok()
                .filter(|_| on_it)
                .map(Place::Conversation),
            None => self.task_named_by(link).map(Place::Task),
        }
    }

    fn is_ours(&self, link: &Url) -> bool {
        self.stored()
            .and_then(|stored| Url::parse(&stored.connection?.address).ok())
            .is_some_and(|address| address.origin() == link.origin())
    }

    /// The link to a conversation there, which `place_named_by` reads back.
    pub(super) fn link_to_conversation(&self, conversation: Uuid) -> Option<String> {
        let address = Url::parse(&self.stored()?.connection?.address).ok()?;
        Some(
            address
                .join(&format!("{CONVERSATIONS}{conversation}"))
                .ok()?
                .into(),
        )
    }

    /// The switchboard task `link` names, when it is on the connected
    /// switchboard. Nothing else is one: not another site's link, not a link
    /// naming no task or several.
    fn task_named_by(&self, link: Option<&str>) -> Option<Uuid> {
        let link = Url::parse(link?).ok()?;
        if !self.is_ours(&link) {
            return None;
        }
        let mut named = link
            .as_str()
            .split(|c: char| !c.is_ascii_hexdigit() && c != '-')
            .filter(|part| part.len() == 36)
            .filter_map(|part| Uuid::parse_str(part).ok());
        let task = named.next()?;
        named.all(|other| other == task).then_some(task)
    }

    /// The link a task there is filed with, which `place_named_by` reads back.
    pub(super) fn link_to(&self, task: Uuid) -> Option<String> {
        let address = Url::parse(&self.stored()?.connection?.address).ok()?;
        Some(address.join(&format!("/tasks/{task}")).ok()?.into())
    }

    pub(super) fn is_connected(&self) -> bool {
        self.connection().is_some()
    }

    pub(super) fn connection(&self) -> Option<Connection> {
        self.stored()?.connection
    }

    pub(super) fn waiting(&self) -> &Arc<Notify> {
        &self.waiting
    }

    /// Keeps how the last look for tasks went, for Settings. Returns a problem
    /// only when the look before it had none, so a log says it once.
    pub(super) fn looked(&self, at: i64, problem: Option<String>) -> Option<String> {
        let mut look = self.look.write().unwrap_or_else(PoisonError::into_inner);
        let new = look.problem.is_none().then(|| problem.clone()).flatten();
        *look = Look {
            at: Some(at),
            problem,
        };
        new
    }

    fn stored(&self) -> Option<Stored> {
        self.stored
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_token(&self, token: Option<Token>) {
        *self.token.write().unwrap_or_else(PoisonError::into_inner) = token;
    }

    /// The kept token, while it is good.
    fn kept_token(&self, now: i64) -> Option<String> {
        self.token
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|token| token.good_until > now)
            .map(|token| token.value.clone())
    }

    /// Calls one switchboard tool and returns what it answered.
    ///
    /// A write goes again once when its answer never came. `client_id` in
    /// `arguments` makes that safe: the switchboard stores one write per id.
    pub(super) async fn call(
        &self,
        tool: &str,
        arguments: &Value,
    ) -> Result<Value, SwitchboardError> {
        match self.call_once(tool, arguments).await {
            Err(SwitchboardError::Uncertain(first)) => {
                self.call_once(tool, arguments).await.map_err(|again| {
                    // The first may have been stored, so a refusal of the
                    // second does not make the write one that never happened.
                    SwitchboardError::Uncertain(match again {
                        SwitchboardError::Refused(_) => first,
                        SwitchboardError::Uncertain(why) => why,
                    })
                })
            }
            answered => answered,
        }
    }

    async fn call_once(&self, tool: &str, arguments: &Value) -> Result<Value, SwitchboardError> {
        let result = self
            .request(
                "tools/call",
                &json!({ "name": tool, "arguments": arguments }),
            )
            .await?;
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        let answer: Value = serde_json::from_str(text).map_err(|_| {
            SwitchboardError::Uncertain("the switchboard's answer could not be read".into())
        })?;
        if result["isError"] == true {
            let said = answer["message"].as_str().unwrap_or("it gave no reason");
            // Its own fault can come after the write; a refusal comes before.
            return Err(if answer["error"] == "fault" {
                SwitchboardError::Uncertain(said.to_owned())
            } else {
                SwitchboardError::Refused(format!("The switchboard refused this: {said}"))
            });
        }
        Ok(answer)
    }

    /// One JSON-RPC request, signed in as this Hive's agent.
    async fn request(&self, method: &str, params: &Value) -> Result<Value, SwitchboardError> {
        let stored = self.stored();
        let (Some(stored), Some(connection)) = (
            stored.as_ref(),
            stored.as_ref().and_then(|s| s.connection.as_ref()),
        ) else {
            return Err(SwitchboardError::Refused(
                "This Hive is not connected to a switchboard. The operator connects it in \
                 Settings, Integrations, Agent switchboard."
                    .into(),
            ));
        };
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        // A token can be ended early on the agent's card, so a refused one is
        // replaced once before the refusal is believed.
        for fresh in [false, true] {
            let token = self
                .token(stored, connection, fresh)
                .await
                .map_err(SwitchboardError::Refused)?;
            let response = self
                .http
                .post(&connection.address)
                .bearer_auth(token)
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header("MCP-Protocol-Version", PROTOCOL_VERSION)
                .json(&body)
                .send()
                .await
                .map_err(|error| {
                    if error.is_connect() {
                        SwitchboardError::Refused("The switchboard could not be reached.".into())
                    } else {
                        SwitchboardError::Uncertain("the switchboard did not answer".into())
                    }
                })?;
            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                continue;
            }
            if status.is_server_error() {
                return Err(SwitchboardError::Uncertain(format!(
                    "the switchboard answered {status}"
                )));
            }
            if !status.is_success() {
                return Err(SwitchboardError::Refused(format!(
                    "The switchboard answered {status}."
                )));
            }
            let answer = bounded_json(response)
                .await
                .map_err(SwitchboardError::Uncertain)?;
            if let Some(error) = answer.get("error") {
                return Err(SwitchboardError::Refused(format!(
                    "The switchboard refused this: {}",
                    error["message"].as_str().unwrap_or("it gave no reason")
                )));
            }
            return Ok(answer["result"].clone());
        }
        Err(SwitchboardError::Refused(
            "The switchboard no longer accepts this Hive. The operator can check the agent's card \
             there, and connect again in Settings, Integrations, Agent switchboard."
                .into(),
        ))
    }

    /// Opens the stream on which the switchboard says that something waits for
    /// this Hive's agent (ADR 0343). The caller reads it to its end.
    pub(super) async fn open_events(&self) -> Result<reqwest::Response, String> {
        let stored = self.stored().ok_or("no switchboard is connected")?;
        let connection = stored
            .connection
            .as_ref()
            .ok_or("no switchboard is connected")?;
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "events/stream",
            "params": { "name": WAITING_EVENT, "arguments": {}, "_meta": {
                "io.modelcontextprotocol/protocolVersion": EVENTS_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientInfo": {
                    "name": "swarm", "version": env!("CARGO_PKG_VERSION"),
                },
                "io.modelcontextprotocol/clientCapabilities": {},
            }},
        });
        for fresh in [false, true] {
            let token = self.token(&stored, connection, fresh).await?;
            let asked = self
                .http
                .post(&connection.address)
                .timeout(STREAM_TIMEOUT)
                .bearer_auth(token)
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header("MCP-Protocol-Version", EVENTS_PROTOCOL_VERSION)
                .header("Mcp-Method", "events/stream")
                .header("Mcp-Name", WAITING_EVENT)
                .json(&body)
                .send();
            let response = tokio::time::timeout(CALL_TIMEOUT, asked)
                .await
                .ok()
                .and_then(Result::ok)
                .ok_or("the switchboard did not answer")?;
            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                continue;
            }
            let streams = response
                .headers()
                .get(header::CONTENT_TYPE)
                .is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"));
            if status.is_success() && streams {
                return Ok(response);
            }
            let why = tokio::time::timeout(CALL_TIMEOUT, bounded_json(response))
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|answer| answer["error"]["message"].as_str().map(str::to_owned));
            return Err(match why {
                Some(why) => format!("the switchboard refused its events: {why}"),
                None => format!("the switchboard answered {status} to a request for events"),
            });
        }
        Err("the switchboard no longer accepts this Hive".to_owned())
    }

    /// The access token, asked for again when it is about to end or `fresh`.
    async fn token(
        &self,
        stored: &Stored,
        connection: &Connection,
        fresh: bool,
    ) -> Result<String, String> {
        let now = unix_timestamp();
        if !fresh && let Some(token) = self.kept_token(now) {
            return Ok(token);
        }
        let address = Url::parse(&connection.address)
            .map_err(|_| "The switchboard's address is not a web address.".to_owned())?;
        let endpoint = address
            .join("/oauth/token")
            .map_err(|_| "The switchboard's address is not a web address.".to_owned())?;
        let assertion = assertion(
            &signing_key(stored)?,
            &connection.client_id,
            endpoint.as_str(),
            now,
        );
        let form = Url::parse_with_params(
            "https://form.invalid/",
            [
                ("grant_type", "client_credentials"),
                (
                    "client_assertion_type",
                    "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
                ),
                ("client_assertion", assertion.as_str()),
                ("resource", connection.address.as_str()),
            ],
        )
        .map_err(|_| "The sign-in request could not be prepared.".to_owned())?;
        let response = self
            .http
            .post(endpoint)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(form.query().unwrap_or_default().to_owned())
            .send()
            .await
            .map_err(|_| "The switchboard could not be reached.".to_owned())?;
        let status = response.status();
        let answer = bounded_json(response).await;
        if !status.is_success() {
            let code = answer
                .ok()
                .and_then(|answer| answer["error"].as_str().map(str::to_owned));
            return Err(match code.as_deref() {
                Some("invalid_client") => {
                    "The switchboard does not know this Hive's key. Check that the public key on \
                     the agent's card is this one, that the client id was copied whole, and that \
                     the connection was not revoked."
                        .to_owned()
                }
                Some(code) => format!("The switchboard refused the sign-in: {code}."),
                None => format!("The switchboard answered {status} to the sign-in."),
            });
        }
        let answer = answer.map_err(|why| format!("The sign-in failed: {why}."))?;
        let value = answer["access_token"]
            .as_str()
            .ok_or("The switchboard's sign-in answer had no token.")?
            .to_owned();
        let lasts = answer["expires_in"].as_i64().unwrap_or(0);
        self.set_token(Some(Token {
            value: value.clone(),
            good_until: now.saturating_add(lasts) - TOKEN_MARGIN_SECONDS,
        }));
        Ok(value)
    }

    fn status(&self) -> Result<SwitchboardStatus, String> {
        let Some(stored) = self.stored() else {
            return Ok(SwitchboardStatus {
                state: "no_key",
                address: DEFAULT_ADDRESS.to_owned(),
                client_id: None,
                public_key: None,
                thumbprint: None,
                looked_at: None,
                problem: None,
            });
        };
        let (public_key, thumbprint) = public_jwk(&signing_key(&stored)?);
        let connection = stored.connection;
        let look = self
            .look
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Ok(SwitchboardStatus {
            state: if connection.is_some() {
                "connected"
            } else {
                "waiting_for_client_id"
            },
            address: connection
                .as_ref()
                .map_or_else(|| DEFAULT_ADDRESS.to_owned(), |c| c.address.clone()),
            client_id: connection.map(|c| c.client_id),
            public_key: Some(public_key),
            thumbprint: Some(thumbprint),
            looked_at: look.at,
            problem: look.problem,
        })
    }

    /// Makes this Hive's key, unless it has one. A key is never replaced: the
    /// agent's card would keep trusting the old one while this Hive signs with
    /// the new. Disconnecting is what drops it.
    fn make_key(&self) -> Result<(), String> {
        let mut stored = self.stored.write().unwrap_or_else(PoisonError::into_inner);
        if stored.is_none() {
            let made = Stored {
                private_key: Base64UrlUnpadded::encode_string(&new_key()?.to_bytes()),
                connection: None,
            };
            self.keep(Some(&made))?;
            *stored = Some(made);
        }
        Ok(())
    }

    /// Signs in with what the operator typed, and keeps it only if that worked
    /// and the connection can do what this Hive needs.
    async fn connect(&self, address: &str, client_id: &str) -> Result<(), String> {
        let connection = Connection {
            address: checked_address(address)?,
            client_id: checked_client_id(client_id)?,
        };
        let Some(mut stored) = self.stored() else {
            return Err("Make this Hive's key first.".into());
        };
        stored.connection = Some(connection);
        let candidate = Self {
            path: None,
            stored: Arc::new(RwLock::new(Some(stored.clone()))),
            token: Arc::default(),
            look: Arc::default(),
            waiting: Arc::default(),
            http: self.http.clone(),
        };
        let listed =
            candidate
                .request("tools/list", &json!({}))
                .await
                .map_err(|error| match error {
                    SwitchboardError::Refused(why) => why,
                    SwitchboardError::Uncertain(why) => format!("Not connected: {why}."),
                })?;
        let served: Vec<&str> = listed["tools"]
            .as_array()
            .map(|tools| tools.iter().filter_map(|t| t["name"].as_str()).collect())
            .unwrap_or_default();
        if TOOLS_USED.iter().any(|needed| !served.contains(needed)) {
            return Err(
                "The switchboard accepted the key, but this connection may not read and write \
                 messages. Register it again on the agent's card with both allowed."
                    .into(),
            );
        }
        self.keep(Some(&stored))?;
        *self.stored.write().unwrap_or_else(PoisonError::into_inner) = Some(stored);
        self.set_token(None);
        *self.look.write().unwrap_or_else(PoisonError::into_inner) = Look::default();
        Ok(())
    }

    /// Forgets the key and the connection.
    fn disconnect(&self) -> Result<(), String> {
        let mut stored = self.stored.write().unwrap_or_else(PoisonError::into_inner);
        self.keep(None)?;
        *stored = None;
        self.set_token(None);
        *self.look.write().unwrap_or_else(PoisonError::into_inner) = Look::default();
        Ok(())
    }

    fn keep(&self, stored: Option<&Stored>) -> Result<(), String> {
        let path = self
            .path
            .as_deref()
            .ok_or("This Swarm host has nowhere to keep a switchboard key.")?;
        write_stored(path, stored)
            .map_err(|error| format!("The switchboard key could not be saved: {error}"))
    }
}

/// Reads an answer whole, up to a bound no real one reaches.
async fn bounded_json(mut response: reqwest::Response) -> Result<Value, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "the switchboard's answer was cut off".to_owned())?
    {
        if bytes.len() + chunk.len() > MAX_ANSWER_BYTES {
            return Err("the switchboard's answer was too long".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "the switchboard's answer could not be read".to_owned())
}

/// An https address, or this machine's own for a switchboard under test.
fn checked_address(address: &str) -> Result<String, String> {
    let url = Url::parse(address.trim())
        .map_err(|_| "The switchboard's address is not a web address.".to_owned())?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err("The switchboard's address must start with https://.".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return Err("Use the switchboard's plain address, with nothing added to it.".into());
    }
    Ok(url.to_string())
}

fn checked_client_id(client_id: &str) -> Result<String, String> {
    let client_id = client_id.trim();
    let rest = client_id.strip_prefix(CLIENT_ID_PREFIX).unwrap_or_default();
    if rest.is_empty()
        || client_id.len() > MAX_CLIENT_ID_BYTES
        || !rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "The client id is on the agent's card once the key is registered. It starts with \
             {CLIENT_ID_PREFIX}."
        ));
    }
    Ok(client_id.to_owned())
}

fn new_key() -> Result<SigningKey, String> {
    for _ in 0..MAX_KEY_DRAWS {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|error| format!("The system's random source failed: {error}"))?;
        if let Ok(key) = SigningKey::from_slice(&bytes) {
            return Ok(key);
        }
    }
    Err("A switchboard key could not be made.".into())
}

fn signing_key(stored: &Stored) -> Result<SigningKey, String> {
    Base64UrlUnpadded::decode_vec(&stored.private_key)
        .ok()
        .and_then(|bytes| SigningKey::from_slice(&bytes).ok())
        .ok_or_else(|| "the kept switchboard key is not a P-256 private key".to_owned())
}

/// The public half as the agent's card takes it, and its RFC 7638 thumbprint
/// as the card shows it back.
fn public_jwk(key: &SigningKey) -> (String, String) {
    let point = key.verifying_key().to_sec1_point(false);
    let half =
        |range: std::ops::Range<usize>| Base64UrlUnpadded::encode_string(&point.as_bytes()[range]);
    let (x, y) = (half(1..33), half(33..65));
    // The members RFC 7638 hashes, in its order. Base64url needs no escaping.
    let jwk = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#);
    let thumbprint = Base64UrlUnpadded::encode_string(&Sha256::digest(jwk.as_bytes()));
    (jwk, thumbprint)
}

/// The signed statement that this Hive is that client (RFC 7523).
fn assertion(key: &SigningKey, client_id: &str, audience: &str, now: i64) -> String {
    let claims = json!({
        "iss": client_id,
        "sub": client_id,
        "aud": audience,
        "jti": Uuid::now_v7().to_string(),
        "iat": now,
        "exp": now.saturating_add(ASSERTION_SECONDS),
    });
    let signed = format!(
        "{}.{}",
        Base64UrlUnpadded::encode_string(br#"{"typ":"JWT","alg":"ES256"}"#),
        Base64UrlUnpadded::encode_string(claims.to_string().as_bytes())
    );
    let signature: Signature = key.sign(signed.as_bytes());
    format!(
        "{signed}.{}",
        Base64UrlUnpadded::encode_string(&signature.to_bytes())
    )
}

/// Writes the file whole and private, or removes it.
fn write_stored(path: &Path, stored: Option<&Stored>) -> std::io::Result<()> {
    use std::{
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let Some(stored) = stored else {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    let temporary = path.with_extension("json.tmp");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(&serde_json::to_vec(stored)?)?;
    file.sync_all()?;
    std::fs::rename(temporary, path)
}

/// Cuts words from or for a thread to what one note on a task holds.
pub(super) fn as_note(mut words: String) -> String {
    const CUT: &str = "\n[Cut here: the whole text is in the thread.]";
    let limit = swarm_persistence::MAX_TASK_ACTIVITY_NOTE_BYTES;
    if words.len() > limit {
        let mut end = limit - CUT.len();
        while !words.is_char_boundary(end) {
            end -= 1;
        }
        words.truncate(end);
        words.push_str(CUT);
    }
    words
}

/// What Queen or the Scout does on a switchboard task.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum SwitchboardAction {
    Read,
    Message,
    Claim,
    Progress,
    Question,
    Done,
    Decline,
    Acknowledge,
    /// Accepts the result of a task this Hive sent (ADR 0342).
    Accept,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SwitchboardTaskInput {
    pub(super) task_id: String,
    /// Which of the task's threads there, when it has several.
    pub(super) link: Option<String>,
    pub(super) action: SwitchboardAction,
    body: Option<String>,
    #[serde(default)]
    evidence: Vec<String>,
    /// Repeats a post whose answer never came, without posting it twice.
    retry_id: Option<Uuid>,
    before: Option<u64>,
    after: Option<u64>,
}

impl SwitchboardTaskInput {
    /// Whether this can be done where the Swarm task came from. A conversation
    /// has no task to claim or finish.
    pub(super) fn fits(&self, place: Place) -> bool {
        matches!(place, Place::Task(_))
            || matches!(
                self.action,
                SwitchboardAction::Read | SwitchboardAction::Message
            )
    }

    /// Everything this would post, for the check on what may leave.
    pub(super) fn words(&self) -> String {
        let mut words = self.body.clone().unwrap_or_default();
        for evidence in &self.evidence {
            words.push('\n');
            words.push_str(evidence);
        }
        words
    }

    /// The switchboard tool this is, and what to send it for the place the
    /// Swarm task was filed from.
    pub(super) fn call(&self, place: Place, write_id: Uuid) -> (&'static str, Value) {
        let mut arguments = match place {
            Place::Task(task) => json!({ "task_id": task }),
            Place::Conversation(conversation) => json!({ "conversation_id": conversation }),
        };
        let tool = match self.action {
            SwitchboardAction::Read => {
                for (name, at) in [("before", self.before), ("after", self.after)] {
                    if let Some(at) = at {
                        arguments[name] = json!(at);
                    }
                }
                return ("read_thread", arguments);
            }
            SwitchboardAction::Message => "send_message",
            _ => {
                arguments["kind"] = json!(self.kind());
                "update_task"
            }
        };
        arguments["client_id"] = json!(write_id);
        if let Some(body) = &self.body {
            arguments["body"] = json!(body);
        }
        if !self.evidence.is_empty() {
            arguments["evidence"] = json!(self.evidence);
        }
        (tool, arguments)
    }

    /// The id the switchboard stores this write under, once.
    pub(super) fn write_id(&self) -> Uuid {
        self.retry_id.unwrap_or_else(Uuid::now_v7)
    }

    fn kind(&self) -> &'static str {
        match self.action {
            SwitchboardAction::Read => "read",
            SwitchboardAction::Message => "message",
            SwitchboardAction::Claim => "claim",
            SwitchboardAction::Progress => "progress",
            SwitchboardAction::Question => "question",
            SwitchboardAction::Done => "done",
            SwitchboardAction::Decline => "decline",
            SwitchboardAction::Acknowledge => "acknowledge",
            SwitchboardAction::Accept => "accept",
        }
    }

    /// The line kept on the Swarm task. Nobody presses for these words, so the
    /// task holds what left.
    pub(super) fn record(&self) -> String {
        let mut line = format!("Posted in the switchboard thread ({})", self.kind());
        if let Some(body) = &self.body {
            line.push_str(": ");
            line.push_str(body);
        }
        for evidence in &self.evidence {
            line.push_str("\n- ");
            line.push_str(evidence);
        }
        as_note(line)
    }
}

/// What Settings shows. The private key is never in it.
#[derive(Serialize)]
struct SwitchboardStatus {
    /// `no_key`, `waiting_for_client_id` or `connected`.
    state: &'static str,
    address: String,
    client_id: Option<String>,
    public_key: Option<String>,
    thumbprint: Option<String>,
    /// When this Hive last looked for tasks there, and what went wrong if
    /// anything did.
    looked_at: Option<i64>,
    problem: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConnectRequest {
    address: String,
    client_id: String,
}

fn refused(message: String) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "switchboard_refused",
        message,
    )
}

fn answer(state: &AppState) -> Result<Response, ApiError> {
    let status = state.switchboard.status().map_err(refused)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(status)).into_response())
}

pub(super) async fn switchboard_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    answer(&state)
}

pub(super) async fn make_switchboard_key(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    state.switchboard.make_key().map_err(refused)?;
    answer(&state)
}

pub(super) async fn connect_switchboard(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(input): Json<ConnectRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    state
        .switchboard
        .connect(&input.address, &input.client_id)
        .await
        .map_err(refused)?;
    answer(&state)
}

pub(super) async fn disconnect_switchboard(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    state.switchboard.disconnect().map_err(refused)?;
    answer(&state)
}

#[cfg(test)]
#[path = "switchboard_tests.rs"]
pub(super) mod tests;
