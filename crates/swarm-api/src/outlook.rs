use base64ct::{Base64, Encoding};
use chrono::DateTime;
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};

use crate::microsoft_oauth::{MicrosoftAccess, MicrosoftOAuthClient, OAuthError};

mod outgoing;
pub(crate) use outgoing::NewMail;

const MAX_INBOX_MESSAGES: usize = 50;
const MAX_ATTACHMENTS: usize = 16;
const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;
/// An imported body becomes the task description verbatim, so fetching more
/// than that can be stored means fetching mail we will then refuse to import.
/// Tied to the storage cap rather than restated, so the two cannot drift.
const MAX_BODY_BYTES: usize = swarm_persistence::MAX_TASK_DESCRIPTION_BYTES;
const MAX_QUERY_BYTES: usize = 256;

#[derive(Clone, Default)]
pub(crate) enum OutlookProbe {
    #[default]
    NotConfigured,
    OAuth(MicrosoftOAuthClient),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct OutlookReadiness {
    pub configured: bool,
    pub connection: OutlookConnectionState,
    /// The DEFAULT mailbox — the one that answers when nothing names an
    /// account. Kept beside `accounts` rather than replaced by it so an older
    /// client reading only these two fields still shows a connected Hive.
    pub account_name: Option<String>,
    pub account_address: Option<String>,
    /// Every linked mailbox, default first. Empty when none is linked.
    pub accounts: Vec<crate::microsoft_oauth::LinkedAccount>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutlookConnectionState {
    NotConnected,
    Ready,
    CredentialsInvalid,
    PermissionDenied,
    NetworkUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct OutlookMessageSummary {
    pub id: String,
    pub conversation_id: String,
    pub internet_message_id: Option<String>,
    pub subject: String,
    pub sender_name: String,
    pub sender_address: String,
    pub received_at: i64,
    pub web_url: String,
    pub has_attachments: bool,
    pub preview: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct OutlookMessage {
    #[serde(skip)]
    pub integration_id: String,
    pub summary: OutlookMessageSummary,
    pub body_text: String,
    pub attachments: Vec<OutlookAttachment>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct OutlookAttachment {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub byte_size: u64,
    pub inline: bool,
    pub content_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OutlookAttachmentContent {
    pub metadata: OutlookAttachment,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutlookError {
    NotConfigured,
    CredentialsInvalid,
    PermissionDenied,
    NetworkUnavailable,
    NotFound,
    InvalidRequest,
    InvalidResponse,
    ResponseLimitExceeded,
    UnsupportedAttachment,
    AmbiguousDelivery,
    /// The mailbox has not let Swarm write mail, so a draft cannot be saved
    /// until the operator reconnects it for drafts (ADR 0121).
    DraftPermissionMissing,
}

/// A reply saved in the mailbox's Drafts folder, not sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OutlookDraft {
    pub(crate) id: String,
    pub(crate) web_link: Option<String>,
}

#[derive(Deserialize)]
struct GraphDraft {
    id: String,
    #[serde(rename = "webLink")]
    web_link: Option<String>,
}

impl std::fmt::Display for OutlookError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::NotConfigured => "Email is not connected",
            Self::CredentialsInvalid => "Microsoft credentials are invalid",
            Self::PermissionDenied => "Microsoft denied mailbox access",
            Self::NetworkUnavailable => "Microsoft Outlook is temporarily unavailable",
            Self::NotFound => "The email message was not found",
            Self::InvalidRequest => "The email request was invalid",
            Self::InvalidResponse => "Microsoft Outlook returned an invalid response",
            Self::ResponseLimitExceeded => "The email response exceeded Swarm's safety limit",
            Self::UnsupportedAttachment => "The email attachment is not supported",
            Self::AmbiguousDelivery => "The reply result could not be confirmed",
            Self::DraftPermissionMissing => {
                "This mailbox has not let Swarm save drafts; reconnect it for drafts"
            }
        })
    }
}

#[derive(Deserialize)]
struct MessagePage {
    #[serde(default)]
    value: Vec<GraphMessage>,
}

#[derive(Deserialize)]
struct GraphMessage {
    id: String,
    #[serde(rename = "conversationId")]
    conversation_id: String,
    #[serde(rename = "internetMessageId")]
    internet_message_id: Option<String>,
    #[serde(default)]
    subject: String,
    from: Option<GraphRecipient>,
    #[serde(rename = "receivedDateTime")]
    received_at: String,
    #[serde(rename = "webLink")]
    web_url: String,
    #[serde(rename = "hasAttachments", default)]
    has_attachments: bool,
    #[serde(rename = "bodyPreview", default)]
    preview: String,
    body: Option<GraphBody>,
}

#[derive(Deserialize)]
struct GraphRecipient {
    #[serde(rename = "emailAddress")]
    email_address: GraphAddress,
}

#[derive(Deserialize)]
struct GraphAddress {
    #[serde(default)]
    name: String,
    #[serde(default)]
    address: String,
}

#[derive(Deserialize)]
struct GraphBody {
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct AttachmentPage {
    #[serde(default)]
    value: Vec<GraphAttachment>,
}

#[derive(Deserialize)]
struct GraphAttachment {
    #[serde(rename = "@odata.type", default)]
    kind: String,
    id: String,
    #[serde(default)]
    name: String,
    #[serde(rename = "contentType", default)]
    media_type: String,
    #[serde(default)]
    size: u64,
    #[serde(rename = "isInline", default)]
    inline: bool,
    #[serde(rename = "contentId")]
    content_id: Option<String>,
    #[serde(rename = "contentBytes")]
    content_bytes: Option<String>,
}

impl OutlookProbe {
    pub(crate) fn oauth(client: MicrosoftOAuthClient) -> Self {
        Self::OAuth(client)
    }

    pub(crate) fn oauth_client(&self) -> Option<&MicrosoftOAuthClient> {
        if let Self::OAuth(client) = self {
            Some(client)
        } else {
            None
        }
    }

    pub(crate) async fn readiness(&self) -> OutlookReadiness {
        if matches!(self, Self::NotConfigured) {
            return readiness(
                false,
                OutlookConnectionState::NotConnected,
                None,
                Vec::new(),
            );
        }
        // Listed even when the default mailbox cannot be reached. A credential
        // that has gone bad on ONE account must still show the others, or the
        // operator is told the whole integration is broken when one link is.
        let accounts = self.linked_accounts().await;
        let state = |connection| readiness(true, connection, None, accounts.clone());
        match self.access().await {
            Ok(access) => readiness(
                true,
                OutlookConnectionState::Ready,
                Some(&access),
                accounts.clone(),
            ),
            Err(OutlookError::NotConfigured) => state(OutlookConnectionState::NotConnected),
            Err(OutlookError::CredentialsInvalid) => {
                state(OutlookConnectionState::CredentialsInvalid)
            }
            Err(OutlookError::PermissionDenied) => state(OutlookConnectionState::PermissionDenied),
            Err(_) => state(OutlookConnectionState::NetworkUnavailable),
        }
    }

    pub(crate) async fn inbox(
        &self,
        query: Option<&str>,
    ) -> Result<Vec<OutlookMessageSummary>, OutlookError> {
        let query = query.map(str::trim).filter(|value| !value.is_empty());
        if query.is_some_and(|value| {
            value.len() > MAX_QUERY_BYTES || value.chars().any(char::is_control)
        }) {
            return Err(OutlookError::InvalidRequest);
        }
        let access = self.access().await?;
        let mut url = endpoint(
            &access.base_url,
            &["me", "mailFolders", "inbox", "messages"],
        )?;
        url.query_pairs_mut()
            .append_pair("$top", &MAX_INBOX_MESSAGES.to_string())
            .append_pair("$orderby", "receivedDateTime desc")
            .append_pair(
                "$select",
                "id,conversationId,internetMessageId,subject,from,receivedDateTime,webLink,hasAttachments,bodyPreview",
            );
        let page = graph_json::<MessagePage>(&access, url, false).await?;
        if page.value.len() > MAX_INBOX_MESSAGES {
            return Err(OutlookError::ResponseLimitExceeded);
        }
        let needle = query.map(str::to_lowercase);
        page.value
            .into_iter()
            .map(message_summary)
            .collect::<Result<Vec<_>, _>>()
            .map(|messages| {
                messages
                    .into_iter()
                    .filter(|message| {
                        needle.as_ref().is_none_or(|needle| {
                            message.subject.to_lowercase().contains(needle)
                                || message.sender_name.to_lowercase().contains(needle)
                                || message.sender_address.to_lowercase().contains(needle)
                                || message.preview.to_lowercase().contains(needle)
                        })
                    })
                    .collect()
            })
    }

    pub(crate) async fn message(&self, message_id: &str) -> Result<OutlookMessage, OutlookError> {
        validate_identifier(message_id)?;
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, &["me", "messages", message_id])?;
        url.query_pairs_mut().append_pair(
            "$select",
            "id,conversationId,internetMessageId,subject,from,receivedDateTime,webLink,hasAttachments,bodyPreview,body",
        );
        let graph_message = graph_json::<GraphMessage>(&access, url, true).await?;
        let body_text = graph_message
            .body
            .as_ref()
            .map_or("", |body| body.content.trim())
            .to_owned();
        if body_text.len() > MAX_BODY_BYTES {
            return Err(OutlookError::ResponseLimitExceeded);
        }
        // ⚠️ hasAttachments IS FALSE FOR A MESSAGE WHOSE ONLY ATTACHMENTS ARE
        // INLINE, so gating the fetch on it alone silently drops every emailed
        // screenshot that was pasted into the body rather than attached.
        //
        // Reported 2026-09-12: a thread carrying two inline images left their
        // [cid:...] markers in the ingested body and stored NOTHING. The store
        // itself was fine — 44 rows across 21 tasks — which is what made it
        // look like a storage bug rather than a fetch that never ran.
        //
        // The evidence that settles it is on this box. The ONE stored row with
        // is_inline=1 sits beside SIX non-inline attachments on the same task:
        // that message had ordinary attachments, so hasAttachments was true,
        // the fetch ran, and the inline one came along with the rest. Inline
        // storage was never broken; it was only ever reached by accident.
        //
        // So the body is consulted too. A cid: reference in the body is the
        // message saying it has inline parts whatever hasAttachments claims,
        // and attachments_with_access already selects isInline and handles them
        // correctly once it is actually called.
        let references_inline_parts = body_text.contains("cid:");
        let attachments = if graph_message.has_attachments || references_inline_parts {
            self.attachments_with_access(&access, message_id).await?
        } else {
            Vec::new()
        };
        Ok(OutlookMessage {
            integration_id: access.integration_id.clone(),
            summary: message_summary(graph_message)?,
            body_text,
            attachments,
        })
    }

    pub(crate) async fn attachment(
        &self,
        message_id: &str,
        attachment_id: &str,
    ) -> Result<OutlookAttachmentContent, OutlookError> {
        validate_identifier(message_id)?;
        validate_identifier(attachment_id)?;
        let access = self.access().await?;
        let url = endpoint(
            &access.base_url,
            &["me", "messages", message_id, "attachments", attachment_id],
        )?;
        let attachment = graph_json::<GraphAttachment>(&access, url, false).await?;
        let metadata = attachment_metadata(&attachment)?;
        let encoded = attachment
            .content_bytes
            .ok_or(OutlookError::UnsupportedAttachment)?;
        if encoded.len() > MAX_ATTACHMENT_BYTES.saturating_mul(2) {
            return Err(OutlookError::ResponseLimitExceeded);
        }
        let bytes = Base64::decode_vec(&encoded).map_err(|_| OutlookError::InvalidResponse)?;
        if bytes.is_empty()
            || bytes.len() > MAX_ATTACHMENT_BYTES
            || bytes.len() as u64 > metadata.byte_size.saturating_add(3)
        {
            return Err(OutlookError::ResponseLimitExceeded);
        }
        Ok(OutlookAttachmentContent { metadata, bytes })
    }

    /// The message's CURRENT Graph id, found by its stable internet id.
    ///
    /// A Graph `id` is folder-scoped and CHANGES when a message moves — filed,
    /// archived, or swept by a rule. The internet message id is the RFC 5322
    /// Message-ID and does not change. Storing the first and replying to it
    /// months later is why every reply this Hive sent on 2026-08-25 came back
    /// 404 and was cancelled: seventeen targets, none delivered, and the
    /// operator found out by looking in Outlook and seeing nothing.
    ///
    /// A 404 there was never a token or mailbox problem — those are 401 and 403.
    /// It meant authenticated, and that exact id is not in this mailbox any
    /// more.
    ///
    /// Returns `NotFound` only when the message genuinely is not there, which
    /// is then an honest fact about the mailbox rather than something to retry.
    /// Finds a moved message again, in the mailbox it belongs to.
    ///
    /// Searching the wrong mailbox would report the message gone and cancel a
    /// deliverable reply, so this takes the account rather than defaulting.
    pub(crate) async fn message_id_for_internet_id(
        &self,
        account_id: &str,
        internet_message_id: &str,
    ) -> Result<String, OutlookError> {
        if internet_message_id.is_empty()
            || internet_message_id.len() > 998
            || internet_message_id.contains('\'')
            || internet_message_id.chars().any(char::is_control)
        {
            return Err(OutlookError::InvalidRequest);
        }
        let access = self.access_for(account_id).await?;
        let mut url = endpoint(&access.base_url, &["me", "messages"])?;
        url.query_pairs_mut()
            .append_pair(
                "$filter",
                &format!("internetMessageId eq '{internet_message_id}'"),
            )
            .append_pair("$select", "id")
            .append_pair("$top", "1");
        let response = access
            .client
            .get(url)
            .bearer_auth(&access.access_token)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| OutlookError::NetworkUnavailable)?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED => return Err(OutlookError::CredentialsInvalid),
            StatusCode::FORBIDDEN => return Err(OutlookError::PermissionDenied),
            status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
                return Err(OutlookError::NetworkUnavailable);
            }
            _ => return Err(OutlookError::InvalidResponse),
        }
        let payload = response
            .json::<serde_json::Value>()
            .await
            .map_err(|_| OutlookError::InvalidResponse)?;
        payload
            .get("value")
            .and_then(|value| value.as_array())
            .and_then(|messages| messages.first())
            .and_then(|message| message.get("id"))
            .and_then(|id| id.as_str())
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned)
            .ok_or(OutlookError::NotFound)
    }

    /// The reply body as the markup Graph actually renders.
    ///
    /// `comment` IS HTML, not text. Passing plain prose sent every reply as one
    /// unbroken blob in a serif face — paragraph breaks are newlines, and HTML
    /// collapses newlines to spaces. The operator saw it in their own Sent Items
    /// on 2026-08-26, after the replies had gone to real people.
    ///
    /// Three things this does, in order of how badly each was needed:
    ///
    /// ESCAPES FIRST. A reply is written by a worker and edited by the operator,
    /// and either may contain `<`, `>` or `&` — a bare ampersand in a URL is
    /// enough. Interpolating that into a message body is how a stray character
    /// silently eats the rest of a sentence, and how anything worse would get in.
    ///
    /// PARAGRAPHS FROM BLANK LINES, line breaks from single ones, which is the
    /// convention every one of these drafts is written in.
    ///
    /// A FONT, because inheriting nothing is what produced the serif. Aptos is the
    /// current Outlook default with the older ones behind it, so a reply looks like
    /// the rest of the thread rather than like something pasted in.
    fn reply_html(body: &str) -> String {
        let escaped = body
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let mut paragraphs = String::new();
        for block in escaped
            .split("\n\n")
            .map(str::trim)
            .filter(|block| !block.is_empty())
        {
            paragraphs.push_str("<p>");
            paragraphs.push_str(&block.replace('\n', "<br>"));
            paragraphs.push_str("</p>");
        }
        format!(
            "<div style=\"font-family:Aptos,Calibri,'Segoe UI',sans-serif;font-size:11pt\">{paragraphs}</div>"
        )
    }

    /// Answers from the mailbox the message arrived on.
    ///
    /// `account_id` is the `integration_id` recorded on the imported message.
    pub(crate) async fn reply_from(
        &self,
        account_id: &str,
        message_id: &str,
        body: &str,
    ) -> Result<String, OutlookError> {
        validate_identifier(message_id)?;
        let body = body.trim();
        if body.is_empty() || body.len() > 10_000 || body.chars().any(|character| character == '\0')
        {
            return Err(OutlookError::InvalidRequest);
        }
        let access = self.access_for(account_id).await?;
        let url = endpoint(&access.base_url, &["me", "messages", message_id, "reply"])?;
        let response = access
            .client
            .post(url)
            .bearer_auth(&access.access_token)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&serde_json::json!({ "comment": Self::reply_html(body) }))
            .send()
            .await
            .map_err(|_| OutlookError::AmbiguousDelivery)?;
        match response.status() {
            StatusCode::ACCEPTED | StatusCode::NO_CONTENT => Ok(format!("graph:{message_id}")),
            StatusCode::UNAUTHORIZED => Err(OutlookError::CredentialsInvalid),
            StatusCode::FORBIDDEN => Err(OutlookError::PermissionDenied),
            StatusCode::NOT_FOUND => Err(OutlookError::NotFound),
            status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
                Err(OutlookError::AmbiguousDelivery)
            }
            _ => Err(OutlookError::InvalidResponse),
        }
    }

    /// Saves a reply to one message as a draft in the mailbox it arrived on,
    /// without sending it (ADR 0121).
    ///
    /// `createReply`, matching `reply_from`, so the draft is addressed to the
    /// same person a send would have reached. A repeated call makes a second
    /// draft rather than sending anything, which is why a failure here is
    /// retried by the operator rather than treated as ambiguous delivery.
    pub(crate) async fn reply_draft_from(
        &self,
        account_id: &str,
        message_id: &str,
        body: &str,
    ) -> Result<OutlookDraft, OutlookError> {
        validate_identifier(message_id)?;
        let body = body.trim();
        if body.is_empty() || body.len() > 10_000 || body.chars().any(|character| character == '\0')
        {
            return Err(OutlookError::InvalidRequest);
        }
        let access = match self {
            Self::NotConfigured => return Err(OutlookError::NotConfigured),
            Self::OAuth(client) => client
                .draft_access_for(account_id)
                .await
                .map_err(map_oauth_error)?,
        };
        let url = endpoint(
            &access.base_url,
            &["me", "messages", message_id, "createReply"],
        )?;
        let response = access
            .client
            .post(url)
            .bearer_auth(&access.access_token)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&serde_json::json!({ "comment": Self::reply_html(body) }))
            .send()
            .await
            .map_err(|_| OutlookError::NetworkUnavailable)?;
        match response.status() {
            StatusCode::CREATED | StatusCode::OK => {
                let draft = response
                    .json::<GraphDraft>()
                    .await
                    .map_err(|_| OutlookError::InvalidResponse)?;
                validate_identifier(&draft.id)?;
                Ok(OutlookDraft {
                    id: draft.id,
                    web_link: draft.web_link.filter(|link| link.len() <= 4_096),
                })
            }
            StatusCode::UNAUTHORIZED => Err(OutlookError::CredentialsInvalid),
            StatusCode::FORBIDDEN => Err(OutlookError::DraftPermissionMissing),
            StatusCode::NOT_FOUND => Err(OutlookError::NotFound),
            status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
                Err(OutlookError::NetworkUnavailable)
            }
            _ => Err(OutlookError::InvalidResponse),
        }
    }

    async fn attachments_with_access(
        &self,
        access: &MicrosoftAccess,
        message_id: &str,
    ) -> Result<Vec<OutlookAttachment>, OutlookError> {
        let mut url = endpoint(
            &access.base_url,
            &["me", "messages", message_id, "attachments"],
        )?;
        url.query_pairs_mut()
            .append_pair("$top", &MAX_ATTACHMENTS.to_string())
            // `contentId` belongs to `fileAttachment`, not Graph's base
            // `attachment` resource. Selecting it (or `@odata.type`) on the
            // collection makes Graph reject every message with attachments.
            // The type discriminator is returned automatically, while the
            // concrete attachment download supplies `contentId` during import.
            .append_pair("$select", "id,name,contentType,size,isInline");
        let page = graph_json::<AttachmentPage>(access, url, false).await?;
        if page.value.len() > MAX_ATTACHMENTS {
            return Err(OutlookError::ResponseLimitExceeded);
        }
        page.value.iter().map(attachment_metadata).collect()
    }

    async fn access(&self) -> Result<MicrosoftAccess, OutlookError> {
        match self {
            Self::NotConfigured => Err(OutlookError::NotConfigured),
            Self::OAuth(client) => client.access().await.map_err(map_oauth_error),
        }
    }

    /// Reaches a NAMED mailbox rather than the default one.
    ///
    /// Reading can reasonably use whichever mailbox is linked; answering cannot.
    /// A reply leaving from a different address than the one the sender wrote to
    /// is worse than no reply, so every send resolves the account recorded on
    /// the message it is answering.
    pub(crate) async fn linked_accounts(&self) -> Vec<crate::microsoft_oauth::LinkedAccount> {
        match self {
            Self::NotConfigured => Vec::new(),
            Self::OAuth(client) => client.linked_accounts().await,
        }
    }

    /// Unlinks one mailbox, leaving the rest connected.
    pub(crate) async fn disconnect_account(&self, account_id: &str) -> Result<(), OutlookError> {
        match self {
            Self::NotConfigured => Err(OutlookError::NotConfigured),
            Self::OAuth(client) => client
                .disconnect_account(account_id)
                .await
                .map_err(map_oauth_error),
        }
    }

    async fn access_for(&self, account_id: &str) -> Result<MicrosoftAccess, OutlookError> {
        match self {
            Self::NotConfigured => Err(OutlookError::NotConfigured),
            Self::OAuth(client) => client.access_for(account_id).await.map_err(map_oauth_error),
        }
    }
}

fn readiness(
    configured: bool,
    connection: OutlookConnectionState,
    access: Option<&MicrosoftAccess>,
    accounts: Vec<crate::microsoft_oauth::LinkedAccount>,
) -> OutlookReadiness {
    OutlookReadiness {
        configured,
        connection,
        account_name: access.map(|access| access.account_name.clone()),
        account_address: access.map(|access| access.account_address.clone()),
        accounts,
    }
}

fn message_summary(message: GraphMessage) -> Result<OutlookMessageSummary, OutlookError> {
    validate_identifier(&message.id)?;
    validate_identifier(&message.conversation_id)?;
    let sender = message
        .from
        .ok_or(OutlookError::InvalidResponse)?
        .email_address;
    let received_at = DateTime::parse_from_rfc3339(&message.received_at)
        .map_err(|_| OutlookError::InvalidResponse)?
        .timestamp();
    if received_at <= 0
        || sender.address.trim().is_empty()
        || sender.address.len() > 320
        || message.subject.len() > 2_000
        || message.preview.len() > 10_000
    {
        return Err(OutlookError::InvalidResponse);
    }
    let web_url = Url::parse(message.web_url.trim()).map_err(|_| OutlookError::InvalidResponse)?;
    if web_url.scheme() != "https" || !web_url.username().is_empty() || web_url.password().is_some()
    {
        return Err(OutlookError::InvalidResponse);
    }
    Ok(OutlookMessageSummary {
        id: message.id,
        conversation_id: message.conversation_id,
        internet_message_id: message.internet_message_id,
        subject: message.subject.trim().to_owned(),
        sender_name: sender.name.trim().to_owned(),
        sender_address: sender.address.trim().to_owned(),
        received_at,
        web_url: web_url.to_string(),
        has_attachments: message.has_attachments,
        preview: message.preview.trim().to_owned(),
    })
}

fn attachment_metadata(value: &GraphAttachment) -> Result<OutlookAttachment, OutlookError> {
    validate_identifier(&value.id)?;
    if value.kind != "#microsoft.graph.fileAttachment" {
        return Err(OutlookError::UnsupportedAttachment);
    }
    if value.name.trim().is_empty()
        || value.name.len() > 255
        || value.name.chars().any(char::is_control)
        || value.media_type.trim().is_empty()
        || value.media_type.len() > 127
        || value.media_type.chars().any(char::is_control)
        || value.size == 0
        || value.size > MAX_ATTACHMENT_BYTES as u64
    {
        return Err(OutlookError::ResponseLimitExceeded);
    }
    Ok(OutlookAttachment {
        id: value.id.clone(),
        name: value.name.trim().to_owned(),
        media_type: value.media_type.trim().to_owned(),
        byte_size: value.size,
        inline: value.inline,
        content_id: value.content_id.clone().filter(|value| !value.is_empty()),
    })
}

async fn graph_json<T: for<'de> Deserialize<'de>>(
    access: &MicrosoftAccess,
    url: Url,
    plain_text: bool,
) -> Result<T, OutlookError> {
    let mut request = access
        .client
        .get(url)
        .bearer_auth(&access.access_token)
        .header(reqwest::header::ACCEPT, "application/json");
    if plain_text {
        request = request.header("Prefer", "outlook.body-content-type=\"text\"");
    }
    let response = request
        .send()
        .await
        .map_err(|_| OutlookError::NetworkUnavailable)?;
    match response.status() {
        StatusCode::UNAUTHORIZED => return Err(OutlookError::CredentialsInvalid),
        StatusCode::FORBIDDEN => return Err(OutlookError::PermissionDenied),
        StatusCode::NOT_FOUND => return Err(OutlookError::NotFound),
        status if status.is_success() => {}
        status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
            return Err(OutlookError::NetworkUnavailable);
        }
        _ => return Err(OutlookError::InvalidResponse),
    }
    response
        .json::<T>()
        .await
        .map_err(|_| OutlookError::InvalidResponse)
}

fn endpoint(base_url: &Url, segments: &[&str]) -> Result<Url, OutlookError> {
    let mut url = base_url.clone();
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|()| OutlookError::InvalidRequest)?;
        path.pop_if_empty();
        for segment in segments {
            path.push(segment);
        }
    }
    Ok(url)
}

fn validate_identifier(value: &str) -> Result<(), OutlookError> {
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        Err(OutlookError::InvalidRequest)
    } else {
        Ok(())
    }
}

fn map_oauth_error(error: OAuthError) -> OutlookError {
    match error {
        OAuthError::NotConnected => OutlookError::NotConfigured,
        OAuthError::ConsentRequired => OutlookError::DraftPermissionMissing,
        OAuthError::CredentialsInvalid => OutlookError::CredentialsInvalid,
        OAuthError::PermissionDenied => OutlookError::PermissionDenied,
        OAuthError::NetworkUnavailable => OutlookError::NetworkUnavailable,
        OAuthError::InvalidResponse | OAuthError::InvalidState | OAuthError::Storage => {
            OutlookError::InvalidResponse
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::{
        Json, Router,
        body::Bytes,
        extract::{Path, Query},
        http::{HeaderMap, StatusCode},
        routing::{get, post},
    };
    use reqwest::Client;
    use serde_json::json;

    use super::*;

    /// A message whose ONLY attachment is inline: Graph reports
    /// hasAttachments=false and the body carries the [cid:...] marker.
    async fn inline_only_probe() -> (OutlookProbe, Url, tempfile::TempDir) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let fetched = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = fetched.clone();
        let app = Router::new()
            .route("/token", post(|| async { Json(json!({"access_token":"access","refresh_token":"refresh","expires_in":3600})) }))
            .route("/me", get(|| async { Json(json!({"id":"account-1","displayName":"Operator","mail":"operator@example.test","userPrincipalName":"operator@example.test"})) }))
            .route("/me/mailFolders/inbox/messages", get(|| async {
                Json(json!({"value":[{"id":"message-1","conversationId":"conversation-1","internetMessageId":"<one@example.test>","subject":"Screenshots","from":{"emailAddress":{"name":"Reporter","address":"reporter@example.test"}},"receivedDateTime":"2026-09-10T12:30:00Z","webLink":"https://outlook.office.com/mail/message-1","hasAttachments":false,"bodyPreview":"See below"}]}))
            }))
            // ⚠️ hasAttachments FALSE, and the body references an inline part.
            .route("/me/messages/{id}", get(|| async {
                Json(json!({"id":"message-1","conversationId":"conversation-1","internetMessageId":"<one@example.test>","subject":"Screenshots","from":{"emailAddress":{"name":"Reporter","address":"reporter@example.test"}},"receivedDateTime":"2026-09-10T12:30:00Z","webLink":"https://outlook.office.com/mail/message-1","hasAttachments":false,"bodyPreview":"See below","body":{"contentType":"text","content":"Here it is\n[cid:40ab0969-04bb-4060-9382-4dd4bbb2e128]\n"}}))
            }))
            .route("/me/messages/{id}/attachments", get(move || {
                let counted = counted.clone();
                async move {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Json(json!({"value":[{"@odata.type":"#microsoft.graph.fileAttachment","id":"attachment-1","name":"screen.png","contentType":"image/png","size":15,"isInline":true}]}))
                }
            }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let directory = tempfile::tempdir().unwrap();
        let oauth = MicrosoftOAuthClient::new_with_endpoints(
            Client::new(),
            "client-id",
            Some("client-secret"),
            "https://swarm.example.test/",
            directory.path().join("email-oauth.json"),
            "https://login.microsoft.test/authorize",
            &format!("http://{address}/token"),
            &format!("http://{address}/"),
        )
        .unwrap();
        let authorization = oauth.authorization_url().await.unwrap();
        let state = authorization
            .query_pairs()
            .find_map(|(name, value)| (name == "state").then(|| value.into_owned()))
            .unwrap();
        oauth.exchange_code(&state, "code").await.unwrap();
        (
            OutlookProbe::oauth(oauth),
            Url::parse(&format!("http://{address}/")).unwrap(),
            directory,
        )
    }

    async fn connected_probe() -> (OutlookProbe, Url, tempfile::TempDir) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/token", post(|| async { Json(json!({"access_token":"access","refresh_token":"refresh","expires_in":3600})) }))
            .route("/me", get(|| async { Json(json!({"id":"account-1","displayName":"Operator","mail":"operator@example.test","userPrincipalName":"operator@example.test"})) }))
            .route("/me/mailFolders/inbox/messages", get(|headers: HeaderMap| async move {
                assert_eq!(headers.get("authorization").unwrap(), "Bearer access");
                Json(json!({"value":[{"id":"message-1","conversationId":"conversation-1","internetMessageId":"<one@example.test>","subject":"Website issue","from":{"emailAddress":{"name":"Reporter","address":"reporter@example.test"}},"receivedDateTime":"2026-08-14T12:30:00Z","webLink":"https://outlook.office.com/mail/message-1","hasAttachments":true,"bodyPreview":"The page is broken"}]}))
            }))
            .route("/me/messages/{id}", get(|Path(id): Path<String>, headers: HeaderMap| async move {
                assert_eq!(id, "message-1");
                assert_eq!(headers.get("prefer").unwrap(), "outlook.body-content-type=\"text\"");
                Json(json!({"id":"message-1","conversationId":"conversation-1","internetMessageId":"<one@example.test>","subject":"Website issue","from":{"emailAddress":{"name":"Reporter","address":"reporter@example.test"}},"receivedDateTime":"2026-08-14T12:30:00Z","webLink":"https://outlook.office.com/mail/message-1","hasAttachments":true,"bodyPreview":"The page is broken","body":{"contentType":"text","content":"The page is broken in production."}}))
            }))
            .route("/me/messages/{id}/attachments", get(|Query(query): Query<HashMap<String, String>>| async move {
                assert_eq!(query.get("$top").map(String::as_str), Some("16"));
                assert_eq!(
                    query.get("$select").map(String::as_str),
                    Some("id,name,contentType,size,isInline")
                );
                Json(json!({"value":[{"@odata.type":"#microsoft.graph.fileAttachment","id":"attachment-1","name":"screen.png","contentType":"image/png","size":15,"isInline":false}]}))
            }))
            .route("/me/messages/{id}/attachments/{attachment_id}", get(|| async { Json(json!({"@odata.type":"#microsoft.graph.fileAttachment","id":"attachment-1","name":"screen.png","contentType":"image/png","size":15,"isInline":false,"contentId":null,"contentBytes":"iVBORw0KGgpwcml2YXRl"})) }))
            .route("/me/messages/{id}/reply", post(|Path(id): Path<String>, body: Bytes| async move {
                assert_eq!(id, "message-1");
                assert!(String::from_utf8_lossy(&body).contains("Shipped and verified"));
                StatusCode::ACCEPTED
            }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let directory = tempfile::tempdir().unwrap();
        let oauth = MicrosoftOAuthClient::new_with_endpoints(
            Client::new(),
            "client-id",
            Some("client-secret"),
            "https://swarm.example.test/",
            directory.path().join("email-oauth.json"),
            "https://login.microsoft.test/authorize",
            &format!("http://{address}/token"),
            &format!("http://{address}/"),
        )
        .unwrap();
        let authorization = oauth.authorization_url().await.unwrap();
        let state = authorization
            .query_pairs()
            .find_map(|(name, value)| (name == "state").then(|| value.into_owned()))
            .unwrap();
        oauth.exchange_code(&state, "code").await.unwrap();
        (
            OutlookProbe::oauth(oauth),
            Url::parse(&format!("http://{address}/")).unwrap(),
            directory,
        )
    }

    /// A mailbox whose refresh token may or may not mint a token that writes
    /// mail, for the Outlook-draft path (ADR 0121).
    async fn draft_probe(writes_allowed: bool) -> (OutlookProbe, tempfile::TempDir) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/token", post(move |body: Bytes| async move {
                let form = String::from_utf8_lossy(&body).into_owned();
                if form.contains("Mail.ReadWrite") && !writes_allowed {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error":"invalid_grant","error_description":"AADSTS65001: The user or administrator has not consented to use the application."})),
                    );
                }
                let token = if form.contains("Mail.ReadWrite") { "write-access" } else { "access" };
                (StatusCode::OK, Json(json!({"access_token":token,"refresh_token":"refresh","expires_in":3600})))
            }))
            .route("/me", get(|| async { Json(json!({"id":"account-1","displayName":"Operator","mail":"operator@example.test","userPrincipalName":"operator@example.test"})) }))
            .route("/me/messages/{id}/createReply", post(|Path(id): Path<String>, headers: HeaderMap, body: Bytes| async move {
                assert_eq!(id, "message-1");
                assert_eq!(headers.get("authorization").unwrap(), "Bearer write-access");
                assert!(String::from_utf8_lossy(&body).contains("Short answers for now"));
                (StatusCode::CREATED, Json(json!({"id":"draft-1","webLink":"https://outlook.office.com/mail/drafts/draft-1"})))
            }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let directory = tempfile::tempdir().unwrap();
        let oauth = MicrosoftOAuthClient::new_with_endpoints(
            Client::new(),
            "client-id",
            Some("client-secret"),
            "https://swarm.example.test/",
            directory.path().join("email-oauth.json"),
            "https://login.microsoft.test/authorize",
            &format!("http://{address}/token"),
            &format!("http://{address}/"),
        )
        .unwrap();
        let authorization = oauth.authorization_url().await.unwrap();
        let state = authorization
            .query_pairs()
            .find_map(|(name, value)| (name == "state").then(|| value.into_owned()))
            .unwrap();
        oauth.exchange_code(&state, "code").await.unwrap();
        (OutlookProbe::oauth(oauth), directory)
    }

    /// Saving a reply as a draft uses a token that may write, asked for at
    /// that moment, and replies to the same message a send would.
    #[tokio::test]
    async fn a_reply_is_saved_as_an_outlook_draft_with_a_token_that_may_write() {
        let (probe, _directory) = draft_probe(true).await;

        let draft = probe
            .reply_draft_from("account-1", "message-1", "Short answers for now.")
            .await
            .unwrap();

        assert_eq!(draft.id, "draft-1");
        assert_eq!(
            draft.web_link.as_deref(),
            Some("https://outlook.office.com/mail/drafts/draft-1")
        );
    }

    /// A mailbox that never let Swarm write says so, so the card can offer a
    /// reconnect, and it does not break the ordinary read-and-send token.
    #[tokio::test]
    async fn a_mailbox_that_never_allowed_writing_asks_for_a_reconnect() {
        let (probe, _directory) = draft_probe(false).await;

        assert_eq!(
            probe
                .reply_draft_from("account-1", "message-1", "Short answers for now.")
                .await,
            Err(OutlookError::DraftPermissionMissing)
        );
        // The ordinary token is untouched: the stored access still works.
        assert!(probe.access_for("account-1").await.is_ok());
    }

    /// Reconnecting for drafts asks Microsoft for writing; the ordinary
    /// connect still does not.
    #[tokio::test]
    async fn only_a_reconnect_for_drafts_asks_to_write_mail() {
        let (probe, _directory) = draft_probe(true).await;
        let OutlookProbe::OAuth(oauth) = &probe else {
            panic!("configured probe");
        };
        let scope = |url: Url| {
            url.query_pairs()
                .find_map(|(name, value)| (name == "scope").then(|| value.into_owned()))
                .unwrap()
        };

        assert!(!scope(oauth.authorization_url().await.unwrap()).contains("Mail.ReadWrite"));
        assert!(
            scope(oauth.authorization_url_for_drafts().await.unwrap()).contains("Mail.ReadWrite")
        );
    }

    /// The reply the recipient actually reads.
    ///
    /// `comment` is HTML. Sending plain prose through it produced one unbroken
    /// blob in a serif face, which the operator found in their own Sent Items
    /// on 2026-08-26 — after those replies had gone to real people.
    #[test]
    fn a_reply_keeps_its_paragraphs_and_cannot_carry_markup() {
        let rendered = OutlookProbe::reply_html(
            "Hello Mrs. E,\n\nYou were right.\nI have added a view.\n\nRegards,\nBrad",
        );

        // Blank lines are paragraphs; single newlines are breaks. Without this
        // the whole reply arrives as one run-on line.
        assert_eq!(rendered.matches("<p>").count(), 3, "{rendered}");
        assert!(
            rendered.contains("You were right.<br>I have added a view."),
            "{rendered}"
        );
        assert!(rendered.contains("Regards,<br>Brad"), "{rendered}");
        // And it looks like the thread rather than something pasted into it.
        assert!(rendered.contains("font-family:Aptos"), "{rendered}");
    }

    /// A draft is written by a worker and edited by the operator, and either may
    /// type a character that means something to HTML. An ampersand in a URL is
    /// enough to eat the rest of a sentence.
    #[test]
    fn a_reply_containing_markup_is_escaped_rather_than_interpreted() {
        let rendered = OutlookProbe::reply_html("Use <b>this</b> link: ?a=1&b=2");

        assert!(rendered.contains("&lt;b&gt;this&lt;/b&gt;"), "{rendered}");
        assert!(rendered.contains("?a=1&amp;b=2"), "{rendered}");
        // The only tags in the output are the ones this function put there.
        assert!(!rendered.contains("<b>"), "{rendered}");
    }

    /// An emailed screenshot pasted INTO the body must still be fetched.
    ///
    /// ⚠️ GRAPH REPORTS hasAttachments=false WHEN THE ONLY ATTACHMENTS ARE
    /// INLINE, so gating the fetch on it alone drops every such image silently.
    /// Reported 2026-09-12: a thread with two inline screenshots ingested its
    /// body — [cid:...] markers and all — and stored nothing, while the store
    /// itself was healthy at 44 rows across 21 tasks.
    ///
    /// The evidence that identified it: the single stored row with `is_inline=1`
    /// sits beside SIX non-inline attachments on the same task. That message had
    /// ordinary attachments, so the fetch ran and the inline one came along by
    /// accident. Inline storage was never broken; it was only ever reached.
    #[tokio::test]
    async fn an_inline_only_message_still_fetches_its_attachments() {
        let (probe, _, _directory) = inline_only_probe().await;
        let message = probe.message("message-1").await.unwrap();
        assert!(
            message.body_text.contains("[cid:40ab0969"),
            "the fixture must carry the inline marker the body references"
        );
        assert_eq!(
            message.attachments.len(),
            1,
            "hasAttachments was false, but the body references an inline part"
        );
        assert!(message.attachments[0].inline, "and it is the inline one");
    }

    #[tokio::test]
    async fn lists_previews_downloads_and_replies_with_bounded_graph_calls() {
        let (probe, _, directory) = connected_probe().await;
        let directory_path = directory.path().to_path_buf();
        let readiness = probe.readiness().await;
        assert_eq!(readiness.connection, OutlookConnectionState::Ready);
        let inbox = probe.inbox(Some("reporter")).await.unwrap();
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].subject, "Website issue");
        let message = probe.message("message-1").await.unwrap();
        assert_eq!(message.body_text, "The page is broken in production.");
        assert_eq!(message.attachments.len(), 1);
        let attachment = probe.attachment("message-1", "attachment-1").await.unwrap();
        assert!(attachment.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            probe
                .reply_from("account-1", "message-1", "Shipped and verified")
                .await
                .unwrap(),
            "graph:message-1"
        );

        // ⚠️ A REPLY MUST NOT FALL BACK TO SOME OTHER MAILBOX. Answering from an
        // address the sender never wrote to is worse than not answering, so an
        // account this Hive has not linked is refused rather than quietly
        // served by the default one.
        assert!(
            matches!(
                probe
                    .reply_from("account-nobody", "message-1", "Shipped and verified")
                    .await,
                Err(OutlookError::NotConfigured)
            ),
            "an unlinked account must not be silently replaced by the default mailbox"
        );
        drop(probe);
        drop(directory);
        assert!(!directory_path.exists());
    }

    #[tokio::test]
    async fn rejects_unbounded_search_and_identifiers() {
        let (probe, _, _directory) = connected_probe().await;
        assert_eq!(
            probe.inbox(Some(&"x".repeat(MAX_QUERY_BYTES + 1))).await,
            Err(OutlookError::InvalidRequest)
        );
        assert_eq!(
            probe.message("line\nbreak").await,
            Err(OutlookError::InvalidRequest)
        );
    }
}
