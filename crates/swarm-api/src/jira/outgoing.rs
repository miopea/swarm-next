//! Comments and tickets written when the operator asks, posted on their press
//! (ADR 0336).
//!
//! Jira's own reason for a refusal is kept, because a project can require a
//! field Swarm knows nothing about and only Jira can name it.

use reqwest::StatusCode;
use serde_json::{Value, json};

use super::{JiraAdapterError, JiraReadinessProbe, authorize, endpoint, issue_url};

const MAX_REASON_CHARS: usize = 400;
const MAX_ANSWER_BYTES: usize = 64 * 1024;

/// Why a post did not go through.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum JiraPostError {
    /// Jira did not take it, and why.
    Refused(String),
    /// It may have been posted.
    Unknown,
}

/// A ticket Jira made or commented on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct JiraPosted {
    pub key: String,
    pub link: Option<String>,
}

/// Jira's document form of plain text: a paragraph per blank line, and a line
/// break for each single one.
fn document(body: &str) -> Value {
    let paragraphs = body
        .replace("\r\n", "\n")
        .split("\n\n")
        .map(|block| block.trim_matches('\n'))
        .filter(|block| !block.trim().is_empty())
        .map(|block| {
            let mut content = Vec::new();
            for (index, line) in block.split('\n').enumerate() {
                if index > 0 {
                    content.push(json!({ "type": "hardBreak" }));
                }
                // Jira refuses an empty text node.
                if !line.is_empty() {
                    content.push(json!({ "type": "text", "text": line }));
                }
            }
            json!({ "type": "paragraph", "content": content })
        })
        .collect::<Vec<_>>();
    json!({ "type": "doc", "version": 1, "content": paragraphs })
}

/// What Jira said in a refusal: its messages, and its complaint per field.
fn reason(answer: &Value) -> Option<String> {
    let general = answer["errorMessages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToOwned::to_owned);
    let fields = answer["errors"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(field, why)| why.as_str().map(|why| format!("{field}: {why}")));
    let said = general.chain(fields).collect::<Vec<_>>().join(" ");
    let said = said
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_REASON_CHARS)
        .collect::<String>();
    (!said.trim().is_empty()).then_some(said)
}

impl JiraReadinessProbe {
    /// Comments on any ticket this Hive's Jira account can reach.
    pub(crate) async fn post_comment(
        &self,
        issue_key: &str,
        body: &str,
    ) -> Result<JiraPosted, JiraPostError> {
        self.post(
            &["issue", issue_key, "comment"],
            &json!({ "body": document(body) }),
        )
        .await?;
        Ok(self.posted(issue_key).await)
    }

    /// Creates a ticket and answers with its key.
    pub(crate) async fn create_issue(
        &self,
        project_key: &str,
        issue_type: &str,
        summary: &str,
        body: &str,
    ) -> Result<JiraPosted, JiraPostError> {
        let answer = self
            .post(
                &["issue"],
                &json!({ "fields": {
                    "project": { "key": project_key },
                    "issuetype": { "name": issue_type },
                    "summary": summary,
                    "description": document(body),
                }}),
            )
            .await?;
        // Taken, but not named: pressing again would make a second ticket.
        let key = answer["key"]
            .as_str()
            .filter(|key| !key.is_empty() && key.len() <= 128)
            .ok_or(JiraPostError::Unknown)?;
        Ok(self.posted(key).await)
    }

    async fn posted(&self, key: &str) -> JiraPosted {
        JiraPosted {
            key: key.to_owned(),
            link: self
                .browser_base_url()
                .await
                .and_then(|base| issue_url(&base, key)),
        }
    }

    async fn post(&self, path: &[&str], body: &Value) -> Result<Value, JiraPostError> {
        let refused = |error: JiraAdapterError| JiraPostError::Refused(error.to_string());
        let access = self.access().await.map_err(refused)?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/").map_err(refused)?;
        url.path_segments_mut()
            .map_err(|()| refused(JiraAdapterError::InvalidResponse))?
            .pop_if_empty()
            .extend(path);
        let response = authorize(access.client.post(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(body)
            .send()
            .await
            .map_err(|error| {
                if error.is_connect() {
                    refused(JiraAdapterError::NetworkUnavailable)
                } else {
                    JiraPostError::Unknown
                }
            })?;
        let status = response.status();
        if status.is_server_error() {
            return Err(JiraPostError::Unknown);
        }
        let answer = response
            .bytes()
            .await
            .ok()
            .filter(|bytes| bytes.len() <= MAX_ANSWER_BYTES)
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(answer);
        }
        Err(JiraPostError::Refused(reason(&answer).unwrap_or_else(
            || {
                match status {
                    StatusCode::UNAUTHORIZED => JiraAdapterError::CredentialsInvalid.to_string(),
                    StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                        "Jira does not have it, or this Hive's Jira account may not post there"
                            .to_owned()
                    }
                    _ => format!("Jira refused it with status {}", status.as_u16()),
                }
            },
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_post_keeps_its_paragraphs_and_line_breaks() {
        assert_eq!(
            document("One\ntwo\n\n\nThree"),
            json!({ "type": "doc", "version": 1, "content": [
                { "type": "paragraph", "content": [
                    { "type": "text", "text": "One" }, { "type": "hardBreak" },
                    { "type": "text", "text": "two" }] },
                { "type": "paragraph", "content": [{ "type": "text", "text": "Three" }] },
            ]})
        );
    }

    #[test]
    fn a_refusal_names_the_field_jira_wants() {
        let said = reason(
            &json!({ "errorMessages": [], "errors": { "components": "Component is required." } }),
        );
        assert_eq!(said.as_deref(), Some("components: Component is required."));
        assert_eq!(reason(&json!({})), None);
    }
}
