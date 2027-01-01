use std::{str::FromStr, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64ct::{Base64UrlUnpadded, Encoding};
use p256::PublicKey;
use serde::{Deserialize, Serialize};
use swarm_domain::{DecisionUrgency, NotificationPolicy, PresenceDeviceClass, PresenceDeviceId};
use swarm_persistence::{
    GRANT_COMMAND_ACTION, NotificationClear, NotificationDeliveryFailure, NotificationDispatch,
    NotificationSettings, PushAnswer, PushReply, PushResolution, PushSubscriptionInput, TaskStore,
};
use tokio::sync::Mutex;

use super::{
    ApiError, AppState, authorize, task_store, task_store_error,
    web_push::{self, VapidKey},
};

/// Where an answer given on a notification is recorded as coming from.
const ANSWER_SURFACE: &str = "notification";
const PUSH_TIMEOUT: Duration = Duration::from_secs(10);
const PUSH_TTL: Duration = Duration::from_secs(60 * 60);
/// A notification stays on a device that is offline, so taking it down waits
/// for that device longer than a new one would.
const CLEAR_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// What a notification's tag starts with, before the item it is about.
const TAG_PREFIX: &str = "swarm-";
/// Under the 4,096 bytes a browser push service carries, with room for the
/// encryption around it.
const MAX_PUSH_PAYLOAD_BYTES: usize = 3_800;

#[derive(Clone)]
pub struct NotificationSender {
    store: TaskStore,
    client: reqwest::Client,
    vapid: Arc<VapidKey>,
    public_key: Arc<str>,
    subject: Arc<str>,
    delivery_lock: Arc<Mutex<()>>,
}

impl NotificationSender {
    /// Creates or restores the installation key and one bounded shared HTTPS client.
    ///
    /// # Errors
    /// Returns key, storage, or HTTPS client initialization failures.
    pub fn initialize(store: TaskStore, subject: impl Into<Arc<str>>) -> Result<Self, String> {
        let generated = VapidKey::generate()?;
        let material = store
            .ensure_vapid_key(&generated.to_bytes(), &generated.public_key())
            .map_err(|error| error.to_string())?;
        let vapid = VapidKey::from_bytes(&material.private_key)?;
        if vapid.public_key() != material.public_key {
            return Err("stored notification key pair does not match".to_owned());
        }
        let public_key = Base64UrlUnpadded::encode_string(&material.public_key);
        let client = reqwest::Client::builder()
            .timeout(PUSH_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            store,
            client,
            vapid: Arc::new(vapid),
            public_key: public_key.into(),
            subject: subject.into(),
            delivery_lock: Arc::new(Mutex::new(())),
        })
    }

    #[must_use]
    pub fn public_key(&self) -> &str {
        &self.public_key
    }

    /// Sends one currently eligible bounded batch. Durable queue state owns retries.
    pub async fn deliver(&self) {
        let _guard = self.delivery_lock.lock().await;
        let deliveries = match self.store.claim_notification_deliveries(unix_timestamp()) {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(message = %error, "notification queue could not be claimed");
                return;
            }
        };
        for delivery in deliveries {
            let result = self.send(&delivery).await;
            let persisted = match result {
                Ok(()) => self
                    .store
                    .complete_notification_delivery(delivery.delivery_id, delivery.subscription_id),
                Err(failure) => self.store.fail_notification_delivery(
                    delivery.delivery_id,
                    delivery.subscription_id,
                    failure,
                    unix_timestamp(),
                ),
            };
            if let Err(error) = persisted {
                tracing::warn!(delivery_id = delivery.delivery_id, message = %error, "notification delivery outcome could not be persisted");
            }
        }
        self.clear_handled().await;
    }

    /// Takes down what devices still show for items handled since (ADR 0362).
    async fn clear_handled(&self) {
        let clears = match self.store.claim_notification_clears(unix_timestamp()) {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(message = %error, "handled notifications could not be claimed");
                return;
            }
        };
        for clear in clears {
            let result = self
                .push(
                    &clear.endpoint,
                    &clear.p256dh,
                    &clear.auth,
                    &clear_payload(&clear),
                    CLEAR_TTL,
                )
                .await;
            if let Err(error) = self.store.finish_notification_clear(&clear, result.err()) {
                tracing::warn!(message = %error, "a handled notification's outcome could not be persisted");
            }
        }
    }

    async fn send(
        &self,
        delivery: &NotificationDispatch,
    ) -> Result<(), NotificationDeliveryFailure> {
        self.push(
            &delivery.endpoint,
            &delivery.p256dh,
            &delivery.auth,
            &notification_payload(delivery),
            PUSH_TTL,
        )
        .await
    }

    async fn push(
        &self,
        endpoint: &str,
        p256dh: &[u8],
        auth: &[u8],
        payload: &[u8],
        ttl: Duration,
    ) -> Result<(), NotificationDeliveryFailure> {
        validate_push_endpoint(endpoint).map_err(|_| NotificationDeliveryFailure::Permanent)?;
        let endpoint =
            reqwest::Url::parse(endpoint).map_err(|_| NotificationDeliveryFailure::Permanent)?;
        let public_key = PublicKey::from_sec1_bytes(p256dh)
            .map_err(|_| NotificationDeliveryFailure::Permanent)?;
        if payload.len() > MAX_PUSH_PAYLOAD_BYTES {
            return Err(NotificationDeliveryFailure::Permanent);
        }
        let body = web_push::encrypt(payload, &public_key, auth)
            .map_err(|_| NotificationDeliveryFailure::Permanent)?;
        let authorization = self
            .vapid
            .authorization(&endpoint, &self.subject, PUSH_TTL, unix_timestamp())
            .map_err(|_| NotificationDeliveryFailure::Permanent)?;
        let response = self
            .client
            .post(endpoint)
            .header("TTL", ttl.as_secs())
            .header(header::CONTENT_ENCODING, "aes128gcm")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::AUTHORIZATION, authorization)
            .body(body)
            .send()
            .await
            .map_err(|_| NotificationDeliveryFailure::Retryable)?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            404 | 410 => Err(NotificationDeliveryFailure::Gone),
            408 | 429 | 500..=599 => Err(NotificationDeliveryFailure::Retryable),
            _ => Err(NotificationDeliveryFailure::Permanent),
        }
    }
}

/// What the service worker shows, and what its buttons send back.
#[derive(Serialize)]
struct PushPayload {
    title: String,
    body: String,
    tag: String,
    url: String,
    urgency: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    decision_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    actions: Vec<PushAction>,
}

/// One button. Browsers show two at most.
#[derive(Serialize)]
struct PushAction {
    /// `choice`, `reply` or `open`.
    kind: &'static str,
    title: String,
    /// The card's own label, which the answer carries back exactly.
    #[serde(skip_serializing_if = "Option::is_none")]
    choice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    placeholder: Option<&'static str>,
}

impl PushAction {
    fn choice(label: &str, title: &str) -> Self {
        Self {
            kind: "choice",
            title: clip(title, MAX_BUTTON_BYTES),
            choice: Some(label.to_owned()),
            placeholder: None,
        }
    }

    fn reply(placeholder: &'static str) -> Self {
        Self {
            kind: "reply",
            title: "Reply".to_owned(),
            choice: None,
            placeholder: Some(placeholder),
        }
    }

    fn open() -> Self {
        Self {
            kind: "open",
            title: "Open".to_owned(),
            choice: None,
            placeholder: None,
        }
    }
}

const MAX_TITLE_BYTES: usize = 160;
const MAX_DETAIL_BYTES: usize = 600;
const MAX_LISTED_CHOICE_BYTES: usize = 120;
const MAX_BUTTON_BYTES: usize = 60;
/// A button this long may be cut off on a phone, so the choice is also
/// written out in the text.
const WHOLE_BUTTON_BYTES: usize = 18;

/// Names the notification to take down and nothing about what it said.
fn clear_payload(clear: &NotificationClear) -> Vec<u8> {
    let tag = format!("{TAG_PREFIX}{}", clear.subject_key);
    serde_json::to_vec(&serde_json::json!({ "clear": tag })).expect("a tag is serializable")
}

fn notification_payload(delivery: &NotificationDispatch) -> Vec<u8> {
    let whole = worded_payload(delivery, true);
    if whole.len() <= MAX_PUSH_PAYLOAD_BYTES {
        whole
    } else {
        worded_payload(delivery, false)
    }
}

fn worded_payload(delivery: &NotificationDispatch, with_context: bool) -> Vec<u8> {
    let urgency = if delivery.urgency == DecisionUrgency::TimeSensitive {
        "time_sensitive"
    } else {
        "normal"
    };
    let payload = if delivery.test {
        PushPayload {
            title: "Swarm can reach you".to_owned(),
            body: "Notifications here name the worker and what it needs.".to_owned(),
            tag: format!("swarm-test-{}", delivery.subscription_id),
            url: "/?surface=settings".to_owned(),
            urgency,
            decision_id: None,
            actions: Vec::new(),
        }
    } else {
        let notice = &delivery.notice;
        let (actions, listed) = offered(&notice.answer);
        let mut body = vec![clip(&notice.detail, MAX_DETAIL_BYTES)];
        body.extend(listed);
        if with_context {
            body.push(clip(&notice.context, MAX_DETAIL_BYTES));
        }
        body.retain(|line| !line.is_empty());
        let headline = clip(&notice.headline, MAX_TITLE_BYTES);
        PushPayload {
            title: notice.worker.as_ref().map_or_else(
                || headline.clone(),
                |worker| format!("{worker}: {headline}"),
            ),
            body: body.join("\n"),
            tag: format!("{TAG_PREFIX}{}", delivery.subject_key),
            url: delivery.decision_id.map_or_else(
                || "/?surface=decisions".to_owned(),
                |id| format!("/?surface=decisions&decision={id}"),
            ),
            urgency,
            decision_id: delivery.decision_id.map(|id| id.to_string()),
            actions,
        }
    };
    serde_json::to_vec(&payload).expect("a notification payload is serializable")
}

/// The buttons for an answer, and the choices to write out above them.
fn offered(answer: &PushAnswer) -> (Vec<PushAction>, Vec<String>) {
    match answer {
        PushAnswer::Open => (vec![PushAction::open()], Vec::new()),
        PushAnswer::Command => (
            vec![
                PushAction::choice(GRANT_COMMAND_ACTION, "Allow"),
                PushAction::reply("Say something instead of allowing it"),
            ],
            vec!["It asks to run one command. Open the card to read it.".to_owned()],
        ),
        PushAnswer::Choices { labels, words } => match labels.as_slice() {
            [] => (
                vec![PushAction::reply("Your answer"), PushAction::open()],
                Vec::new(),
            ),
            [one] => {
                let mut actions = vec![PushAction::choice(one, one)];
                if *words {
                    actions.push(PushAction::reply("Your answer"));
                }
                (actions, written_out(labels))
            }
            [_, _] => (
                labels
                    .iter()
                    .map(|label| PushAction::choice(label, label))
                    .collect(),
                written_out(labels),
            ),
            many => (
                if *words {
                    vec![
                        PushAction::reply("A number, or your own words"),
                        PushAction::open(),
                    ]
                } else {
                    Vec::new()
                },
                many.iter()
                    .enumerate()
                    .map(|(index, label)| {
                        format!("{}. {}", index + 1, clip(label, MAX_LISTED_CHOICE_BYTES))
                    })
                    .collect(),
            ),
        },
    }
}

fn written_out(labels: &[String]) -> Vec<String> {
    if labels.iter().all(|label| label.len() <= WHOLE_BUTTON_BYTES) {
        return Vec::new();
    }
    labels
        .iter()
        .map(|label| format!("• {}", clip(label, MAX_LISTED_CHOICE_BYTES)))
        .collect()
}

/// One line of at most `limit` bytes, cut at a word where there is one.
fn clip(text: &str, limit: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.len() <= limit {
        return line;
    }
    let mut end = limit.saturating_sub('…'.len_utf8());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    let cut = &line[..end];
    let cut = cut.rsplit_once(' ').map_or(cut, |(before, _)| before);
    format!("{cut}…")
}

/// What a device no longer shows.
#[derive(Debug, Deserialize)]
pub(super) struct NotificationsClosed {
    /// The browser's own push address, which says which device this is.
    endpoint: String,
    /// The one that was closed, or every one when absent.
    #[serde(default)]
    tag: Option<String>,
}

/// Records that a device took notifications down, so none of them is sent
/// again or cleared a second time (ADR 0362).
pub(super) async fn record_notifications_closed(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<NotificationsClosed>,
) -> Result<StatusCode, ApiError> {
    authorize(&state, &headers)?;
    let subject = match request.tag.as_deref() {
        Some(tag) => match tag.strip_prefix(TAG_PREFIX) {
            Some(subject) => Some(subject),
            None => return Ok(StatusCode::NO_CONTENT),
        },
        None => None,
    };
    task_store(&state)?
        .record_notifications_closed(&request.endpoint, subject)
        .map_err(|error| task_store_error(&error))?;
    Ok(StatusCode::NO_CONTENT)
}

/// An answer pressed or typed on a notification.
#[derive(Debug, Deserialize)]
pub(super) struct AnswerFromNotification {
    decision_id: String,
    /// One of the card's own labels.
    #[serde(default)]
    choice: Option<String>,
    /// What the operator typed.
    #[serde(default)]
    words: Option<String>,
}

/// Records an answer given on a notification, as the card's own page would
/// (ADR 0360), and says what was recorded.
///
/// It takes the operator's own sign-in, never the trust a local process has:
/// a notification is shown on the operator's device, and its answer can allow
/// a command.
pub(super) async fn answer_from_notification(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<AnswerFromNotification>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let decision_id = super::parse_decision_id(&request.decision_id)?;
    let reply = match (request.choice, request.words) {
        (Some(choice), None) => PushReply::Choice(choice),
        (None, Some(words)) => PushReply::Words(words),
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_notification_answer",
                "an answer is one choice or some words",
            ));
        }
    };
    let resolution = task_store(&state)?
        .push_resolution(decision_id, reply)
        .map_err(|error| task_store_error(&error))?;
    let service = super::task_service(&state)?;
    let (recorded, resolved) = match resolution {
        PushResolution::Action(action) => {
            let resolved =
                service.resolve_operator_decision(decision_id, &action, "", ANSWER_SURFACE);
            let recorded = if action == GRANT_COMMAND_ACTION {
                "Allowed".to_owned()
            } else {
                action
            };
            (recorded, resolved)
        }
        PushResolution::Answers { answers, questions } => (
            answers
                .values()
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            service.answer_operator_decision_from_snapshot(
                decision_id,
                &answers,
                "",
                ANSWER_SURFACE,
                Some(&questions),
                &[],
            ),
        ),
    };
    let resolved = resolved.map_err(super::application_error)?;
    tracing::info!(decision_id = %decision_id, "operator answered from a notification");
    // The phone is told at once; waking the worker can take a while, and a
    // dropped connection must not stop it.
    let carrying = Arc::clone(&state);
    tokio::spawn(async move {
        super::decisions::carry_to_the_worker(
            &carrying,
            decision_id,
            resolved.requesting_worker_id,
        )
        .await;
    });
    Ok(
        Json(serde_json::json!({ "recorded": clip(&recorded, MAX_LISTED_CHOICE_BYTES) }))
            .into_response(),
    )
}

pub fn validate_push_endpoint(value: &str) -> Result<(), &'static str> {
    let url = reqwest::Url::parse(value).map_err(|_| "push endpoint must be a URL")?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some_and(|port| port != 443)
        || url.fragment().is_some()
    {
        return Err("push endpoint must use plain HTTPS on the default port");
    }
    let host = url
        .host_str()
        .ok_or("push endpoint must have a trusted host")?
        .to_ascii_lowercase();
    let trusted = host == "fcm.googleapis.com"
        || host == "updates.push.services.mozilla.com"
        || host == "push.services.mozilla.com"
        || host == "web.push.apple.com"
        || host.ends_with(".notify.windows.com");
    if !trusted {
        return Err("push endpoint host is not an approved browser push service");
    }
    Ok(())
}

pub fn validate_subscription_public_key(value: &[u8]) -> Result<(), &'static str> {
    PublicKey::from_sec1_bytes(value)
        .map(|_| ())
        .map_err(|_| "subscription public key is not a valid P-256 point")
}
pub fn decode_subscription_key(value: &str, expected: usize) -> Result<Vec<u8>, &'static str> {
    let decoded =
        Base64UrlUnpadded::decode_vec(value).map_err(|_| "subscription key is not base64url")?;
    if decoded.len() != expected {
        return Err("subscription key has an invalid length");
    }
    Ok(decoded)
}

#[derive(Debug, Deserialize)]
pub(super) struct SetNotificationPolicyRequest {
    policy: NotificationPolicy,
}

#[derive(Debug, Deserialize)]
pub(super) struct SaveNotificationSubscriptionRequest {
    device_class: PresenceDeviceClass,
    endpoint: String,
    keys: NotificationSubscriptionKeys,
}

#[derive(Debug, Deserialize)]
struct NotificationSubscriptionKeys {
    p256dh: String,
    auth: String,
}

#[derive(Debug, Serialize)]
pub(super) struct NotificationSubscriptionStatus {
    registered: bool,
}

pub(super) async fn notification_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let sender = state.notification_sender.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "notifications_unavailable",
            "notification transport is unavailable",
        )
    })?;
    let settings = task_store(&state)?
        .notification_settings()
        .map_err(|error| task_store_error(&error))?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(NotificationSettingsResponse {
            settings,
            vapid_public_key: sender.public_key(),
        }),
    )
        .into_response())
}

pub(super) async fn set_notification_policy(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<SetNotificationPolicyRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let settings = task_store(&state)?
        .set_notification_policy(request.policy, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    schedule_notification_delivery(&state);
    notification_settings_response(&state, settings)
}

pub(super) async fn save_notification_subscription(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
    Json(request): Json<SaveNotificationSubscriptionRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    validate_push_endpoint(&request.endpoint).map_err(|message| {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_push_endpoint", message)
    })?;
    let device_id = parse_notification_device_id(&device_id)?;
    let p256dh = decode_subscription_key(&request.keys.p256dh, 65)
        .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, "invalid_push_key", message))?;
    validate_subscription_public_key(&p256dh)
        .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, "invalid_push_key", message))?;
    let auth = decode_subscription_key(&request.keys.auth, 16)
        .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, "invalid_push_key", message))?;
    let settings = task_store(&state)?
        .save_notification_subscription(
            &PushSubscriptionInput {
                device_id,
                device_class: request.device_class,
                endpoint: request.endpoint,
                p256dh,
                auth,
            },
            unix_timestamp(),
        )
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    notification_settings_response(&state, settings)
}

pub(super) async fn notification_subscription_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let registered = task_store(&state)?
        .has_notification_subscription(parse_notification_device_id(&device_id)?)
        .map_err(|error| task_store_error(&error))?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(NotificationSubscriptionStatus { registered }),
    )
        .into_response())
}

pub(super) async fn remove_notification_subscription(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let settings = task_store(&state)?
        .remove_notification_subscription(parse_notification_device_id(&device_id)?)
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    notification_settings_response(&state, settings)
}

pub(super) async fn test_notification(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let queued = task_store(&state)?
        .enqueue_device_test_notification(
            parse_notification_device_id(&device_id)?,
            unix_timestamp(),
        )
        .map_err(|error| task_store_error(&error))?;
    if !queued {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "notification_device_not_found",
            "this browser is not registered for notifications",
        ));
    }
    schedule_notification_delivery(&state);
    let settings = task_store(&state)?
        .notification_settings()
        .map_err(|error| task_store_error(&error))?;
    notification_settings_response(&state, settings)
}

fn parse_notification_device_id(device_id: &str) -> Result<PresenceDeviceId, ApiError> {
    PresenceDeviceId::from_str(device_id).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_presence_device_id",
            "notification device ID must be a UUID",
        )
    })
}

fn schedule_notification_delivery(state: &Arc<AppState>) {
    let sender = state.notification_sender.clone();
    tokio::spawn(async move {
        if let Some(sender) = sender {
            sender.deliver().await;
        }
    });
}

fn notification_settings_response(
    state: &AppState,
    settings: NotificationSettings,
) -> Result<Response, ApiError> {
    let sender = state.notification_sender.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "notifications_unavailable",
            "notification transport is unavailable",
        )
    })?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(NotificationSettingsResponse {
            settings,
            vapid_public_key: sender.public_key(),
        }),
    )
        .into_response())
}

#[derive(Serialize)]
pub struct NotificationSettingsResponse<'a> {
    #[serde(flatten)]
    pub settings: NotificationSettings,
    pub vapid_public_key: &'a str,
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::PresenceDeviceId;
    use swarm_persistence::PushNotice;

    #[test]
    fn endpoint_allowlist_rejects_ssrf_shapes_and_accepts_browser_services() {
        assert!(validate_push_endpoint("https://fcm.googleapis.com/fcm/send/abc").is_ok());
        assert!(
            validate_push_endpoint("https://updates.push.services.mozilla.com/wpush/v2/x").is_ok()
        );
        assert!(
            validate_push_endpoint("https://wns2-par02p.notify.windows.com/w/?token=x").is_ok()
        );
        for rejected in [
            "http://fcm.googleapis.com/x",
            "https://fcm.googleapis.com:444/x",
            "https://fcm.googleapis.com.evil.example/x",
            "https://127.0.0.1/x",
            "https://user@fcm.googleapis.com/x",
        ] {
            assert!(validate_push_endpoint(rejected).is_err(), "{rejected}");
        }
    }

    fn delivery(notice: PushNotice) -> NotificationDispatch {
        let decision_id = swarm_domain::DecisionRequestId::new();
        NotificationDispatch {
            delivery_id: 1,
            subscription_id: PresenceDeviceId::new(),
            endpoint: "https://fcm.googleapis.com/fcm/send/test".into(),
            p256dh: vec![0; 65],
            auth: vec![0; 16],
            decision_id: Some(decision_id),
            urgency: DecisionUrgency::TimeSensitive,
            test: false,
            subject_key: format!("decision:{decision_id}"),
            notice,
        }
    }

    #[tokio::test]
    async fn a_device_reports_what_it_closed_by_tag_or_all_at_once() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt as _;

        let app = crate::router(
            AppState::default()
                .with_terminal_host(
                    swarm_terminal::HostClient::new("/unreachable/terminal.sock"),
                    "secret",
                )
                .with_task_store(TaskStore::in_memory().unwrap()),
        );
        let report = |body: serde_json::Value, host: &str| {
            let request = Request::post("/api/v1/notifications/closed")
                .header("host", host)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            app.clone().oneshot(request)
        };
        let endpoint = "https://fcm.googleapis.com/fcm/send/phone";
        for body in [
            serde_json::json!({ "endpoint": endpoint }),
            serde_json::json!({ "endpoint": endpoint, "tag": "swarm-decision:one" }),
            serde_json::json!({ "endpoint": endpoint, "tag": "somebody-elses" }),
        ] {
            assert_eq!(
                report(body, "127.0.0.1:8766").await.unwrap().status(),
                StatusCode::NO_CONTENT
            );
        }
        let refused = report(serde_json::json!({ "endpoint": endpoint }), "swarm.example");
        assert_eq!(refused.await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn a_clear_names_the_tag_that_was_shown_and_nothing_else() {
        let shown = delivery(asking(&["Yes", "No"]));
        let clear = NotificationClear {
            subscription_id: shown.subscription_id,
            endpoint: shown.endpoint.clone(),
            p256dh: shown.p256dh.clone(),
            auth: shown.auth.clone(),
            subject_key: shown.subject_key.clone(),
        };
        let sent: serde_json::Value = serde_json::from_slice(&clear_payload(&clear)).unwrap();
        let shown: serde_json::Value =
            serde_json::from_slice(&notification_payload(&shown)).unwrap();
        assert_eq!(sent, serde_json::json!({ "clear": shown["tag"] }));
    }

    fn payload(notice: PushNotice) -> serde_json::Value {
        serde_json::from_slice(&notification_payload(&delivery(notice))).unwrap()
    }

    fn asking(labels: &[&str]) -> PushNotice {
        PushNotice {
            worker: Some("Orchard".into()),
            headline: "Release 2.4?".into(),
            detail: "All checks passed.".into(),
            context: String::new(),
            answer: PushAnswer::Choices {
                labels: labels.iter().map(|label| (*label).to_owned()).collect(),
                words: true,
            },
        }
    }

    #[test]
    fn payload_names_the_worker_and_the_need_and_opens_that_card() {
        let delivery = delivery(asking(&["Release", "Hold"]));
        let shown: serde_json::Value =
            serde_json::from_slice(&notification_payload(&delivery)).unwrap();
        let id = delivery.decision_id.unwrap();
        assert_eq!(shown["title"], "Orchard: Release 2.4?");
        assert_eq!(shown["body"], "All checks passed.");
        assert_eq!(shown["tag"], format!("swarm-decision:{id}"));
        assert_eq!(shown["url"], format!("/?surface=decisions&decision={id}"));
        assert_eq!(shown["actions"][0]["choice"], "Release");
        assert_eq!(shown["actions"][1]["choice"], "Hold");
    }

    #[test]
    fn choices_that_do_not_fit_two_buttons_are_written_out() {
        let long = "Release it; undo it if it breaks";
        let shown = payload(asking(&[long, "Hold"]));
        assert_eq!(
            shown["body"],
            format!("All checks passed.\n• {long}\n• Hold")
        );
        let shown = payload(asking(&["Now", "Tonight", "Never"]));
        assert_eq!(
            shown["body"],
            "All checks passed.\n1. Now\n2. Tonight\n3. Never"
        );
        assert_eq!(shown["actions"][0]["kind"], "reply");
        assert_eq!(shown["actions"][1]["kind"], "open");
    }

    #[test]
    fn a_command_has_allow_and_what_only_the_card_can_answer_has_open() {
        let mut notice = asking(&[]);
        notice.answer = PushAnswer::Command;
        let shown = payload(notice.clone());
        assert_eq!(shown["actions"][0]["title"], "Allow");
        assert_eq!(shown["actions"][0]["choice"], GRANT_COMMAND_ACTION);
        assert_eq!(shown["actions"][1]["kind"], "reply");
        notice.answer = PushAnswer::Open;
        let shown = payload(notice);
        assert_eq!(shown["actions"].as_array().unwrap().len(), 1);
        assert_eq!(shown["actions"][0]["kind"], "open");
    }

    #[test]
    fn the_longest_notice_still_fits_what_a_push_service_carries() {
        for text in ["\"".repeat(9_000), "é ".repeat(9_000), "🐝".repeat(9_000)] {
            let long = PushNotice {
                worker: Some("🐝".repeat(20)),
                headline: text.clone(),
                detail: text.clone(),
                context: text.clone(),
                answer: PushAnswer::Choices {
                    labels: vec![text[..text.floor_char_boundary(200)].to_owned(); 6],
                    words: true,
                },
            };
            let bytes = notification_payload(&delivery(long));
            assert!(bytes.len() <= MAX_PUSH_PAYLOAD_BYTES, "{}", bytes.len());
        }
    }

    /// A press on a phone records the card's own choice, and only the
    /// operator's sign-in can make it: the trust a local process has cannot.
    #[tokio::test]
    async fn an_answer_from_a_notification_is_recorded_once_and_needs_the_sign_in() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt as _;

        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/fictional/queen").unwrap();
        let actions = vec!["Ship".to_owned(), "Hold".to_owned()];
        let id = store
            .create_decision_request(&swarm_persistence::NewDecisionRequest {
                requesting_worker_id: queen.id,
                task_id: None,
                kind: swarm_domain::DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Ship it?",
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "Ship",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap()
            .id;
        let app = crate::router(
            AppState::default()
                .with_terminal_host(
                    swarm_terminal::HostClient::new("/unreachable/terminal.sock"),
                    "secret",
                )
                .with_task_store(store.clone()),
        );
        let answer = |choice: &str, signed_in: bool| {
            let mut request = Request::builder()
                .method("POST")
                .uri("/api/v1/notifications/answer")
                .header("host", "127.0.0.1:8766")
                .header("content-type", "application/json");
            if signed_in {
                request = request.header("authorization", "Bearer secret");
            }
            let body = serde_json::json!({ "decision_id": id, "choice": choice }).to_string();
            app.clone().oneshot(request.body(Body::from(body)).unwrap())
        };
        let status = |response: Response| response.status();
        assert_eq!(
            status(answer("Ship", false).await.unwrap()),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(answer("Delete everything", true).await.unwrap()),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(status(answer("Ship", true).await.unwrap()), StatusCode::OK);
        assert_eq!(
            status(answer("Hold", true).await.unwrap()),
            StatusCode::CONFLICT
        );
        let settled = store.get_decision_request(id).unwrap();
        assert_eq!(settled.resolution_action.as_deref(), Some("Ship"));
        assert_eq!(settled.resolution_surface, ANSWER_SURFACE);
    }
}

/// What the service worker did when a notification was tapped.
///
/// Notification clicks happen in the service worker, where nothing is visible:
/// no console anyone reads, no page to inspect, and the failure the operator
/// reports is "nothing happens", which is indistinguishable from the handler
/// never running. This is how that becomes observable rather than guessed at —
/// the same reason the terminal size ledger exists.
#[derive(Debug, serde::Deserialize)]
pub(super) struct NotificationClickTrace {
    /// How many same-origin windows the worker could see.
    windows: u32,
    /// How many of those reported themselves visible.
    visible: u32,
    /// What it decided to do: "focus", "open", or "none".
    action: String,
    /// The surface the notification asked for.
    surface: String,
    /// Whatever went wrong, if anything.
    detail: Option<String>,
}

pub(super) async fn record_click_trace(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(trace): Json<NotificationClickTrace>,
) -> Result<StatusCode, ApiError> {
    authorize(&state, &headers)?;
    tracing::info!(
        windows = trace.windows,
        visible = trace.visible,
        action = %trace.action,
        surface = %trace.surface,
        detail = trace.detail.as_deref().unwrap_or(""),
        "notification click"
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Records that the operator is looking at Needs you right now.
///
/// Called while the queue is ON SCREEN, not on every poll. That distinction is
/// the whole value of the watermark: marking work seen that nobody read would
/// silence the queue permanently, which is a worse failure than notifying too
/// often because it is invisible.
pub(super) async fn record_attention_seen(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    task_store(&state)?
        .record_attention_seen(crate::unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
