//! New mail, written when the operator asks and sent on their press (ADR 0336).

use reqwest::StatusCode;

use super::{
    GraphDraft, OutlookDraft, OutlookError, OutlookProbe, endpoint, map_oauth_error,
    validate_identifier,
};

/// A new email, already checked by the store that kept it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewMail<'a> {
    pub to: &'a [String],
    pub cc: &'a [String],
    pub subject: &'a str,
    pub body: &'a str,
}

impl NewMail<'_> {
    fn message(&self) -> serde_json::Value {
        let list = |addresses: &[String]| {
            addresses
                .iter()
                .map(|address| serde_json::json!({ "emailAddress": { "address": address } }))
                .collect::<Vec<_>>()
        };
        serde_json::json!({
            "subject": self.subject,
            "body": { "contentType": "HTML", "content": OutlookProbe::reply_html(self.body) },
            "toRecipients": list(self.to),
            "ccRecipients": list(self.cc),
        })
    }
}

impl OutlookProbe {
    /// Sends a new email from the named mailbox. Anything that leaves the
    /// result unknown is `AmbiguousDelivery`, as it is for a reply.
    pub(crate) async fn send_new(
        &self,
        account_id: &str,
        mail: NewMail<'_>,
    ) -> Result<(), OutlookError> {
        let access = self.access_for(account_id).await?;
        let url = endpoint(&access.base_url, &["me", "sendMail"])?;
        let response = access
            .client
            .post(url)
            .bearer_auth(&access.access_token)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&serde_json::json!({ "message": mail.message(), "saveToSentItems": true }))
            .send()
            .await
            .map_err(|_| OutlookError::AmbiguousDelivery)?;
        match response.status() {
            status if status.is_success() => Ok(()),
            StatusCode::UNAUTHORIZED => Err(OutlookError::CredentialsInvalid),
            StatusCode::FORBIDDEN => Err(OutlookError::PermissionDenied),
            status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
                Err(OutlookError::AmbiguousDelivery)
            }
            _ => Err(OutlookError::InvalidRequest),
        }
    }

    /// Saves a new email in the named mailbox's Drafts folder, not sent.
    pub(crate) async fn draft_new(
        &self,
        account_id: &str,
        mail: NewMail<'_>,
    ) -> Result<OutlookDraft, OutlookError> {
        let access = match self {
            Self::NotConfigured => return Err(OutlookError::NotConfigured),
            Self::OAuth(client) => client
                .draft_access_for(account_id)
                .await
                .map_err(map_oauth_error)?,
        };
        let response = access
            .client
            .post(endpoint(&access.base_url, &["me", "messages"])?)
            .bearer_auth(&access.access_token)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&mail.message())
            .send()
            .await
            .map_err(|_| OutlookError::NetworkUnavailable)?;
        match response.status() {
            status if status.is_success() => {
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
            status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
                Err(OutlookError::NetworkUnavailable)
            }
            _ => Err(OutlookError::InvalidRequest),
        }
    }
}
