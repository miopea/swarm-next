//! Comments and tickets written when the operator asks, posted on their press
//! (ADR 0336).
//!
//! Jira's own reason for a refusal is kept, because a project can require a
//! field Swarm knows nothing about and only Jira can name it.

use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use swarm_persistence::OutgoingAssignee;

use super::{JiraAdapterError, JiraReadinessProbe, authorize, endpoint, issue_url};

const MAX_REASON_CHARS: usize = 400;
const MAX_ANSWER_BYTES: usize = 64 * 1024;
const MAX_PEOPLE: usize = 20;

/// A new ticket, already checked by the store that kept it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewIssue<'a> {
    pub project_key: &'a str,
    pub issue_type: &'a str,
    pub summary: &'a str,
    pub body: &'a str,
    pub assignee: Option<&'a OutgoingAssignee>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignablePerson {
    account_id: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    email_address: Option<String>,
    #[serde(default = "active")]
    active: bool,
}

const fn active() -> bool {
    true
}

/// Why a post did not go through.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum JiraPostError {
    /// Jira did not take it, and why.
    Refused(String),
    /// It may have been posted.
    Unknown,
    /// Posted as a staff-only note, and Jira did not say it kept it to staff.
    NotConfirmedStaffOnly,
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
        staff_only: bool,
    ) -> Result<JiraPosted, JiraPostError> {
        let mut comment = json!({ "body": document(body) });
        if staff_only {
            self.takes_staff_notes(issue_key)
                .await
                .map_err(|error| JiraPostError::Refused(error.to_string()))?;
            comment["properties"] = super::audience::staff_only_property();
        }
        let answer = self
            .post(&["issue", issue_key, "comment"], &comment)
            .await?;
        if staff_only && !super::audience::kept_to_staff(&answer) {
            return Err(JiraPostError::NotConfirmedStaffOnly);
        }
        Ok(self.posted(issue_key).await)
    }

    /// Creates a ticket and answers with its key.
    pub(crate) async fn create_issue(
        &self,
        issue: NewIssue<'_>,
    ) -> Result<JiraPosted, JiraPostError> {
        let mut fields = json!({
            "project": { "key": issue.project_key },
            "issuetype": { "name": issue.issue_type },
            "summary": issue.summary,
            "description": document(issue.body),
        });
        if let Some(person) = issue.assignee {
            fields["assignee"] = json!({ "accountId": person.account_id });
        }
        let answer = self.post(&["issue"], &json!({ "fields": fields })).await?;
        // Taken, but not named: pressing again would make a second ticket.
        let key = answer["key"]
            .as_str()
            .filter(|key| !key.is_empty() && key.len() <= 128)
            .ok_or(JiraPostError::Unknown)?;
        Ok(self.posted(key).await)
    }

    /// The one person a new ticket in this project can be assigned to by that
    /// name or address. Several, or none, is refused with the names Jira gave:
    /// a ticket on the wrong person is worse than a question.
    pub(crate) async fn assignable(
        &self,
        project_key: &str,
        who: &str,
    ) -> Result<OutgoingAssignee, String> {
        let who = who.trim();
        let project = project_key.trim().to_uppercase();
        if who.is_empty() || who.len() > 255 || who.chars().any(char::is_control) {
            return Err("the assignee must be a name or an email address".to_owned());
        }
        let access = self.access().await.map_err(|error| error.to_string())?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/user/assignable/search")
            .map_err(|error| error.to_string())?;
        url.query_pairs_mut()
            .append_pair("project", &project)
            .append_pair("query", who)
            .append_pair("maxResults", &MAX_PEOPLE.to_string());
        let response = authorize(access.client.get(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable.to_string())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!(
                "Jira did not say who can be assigned a ticket in {project} (status {})",
                status.as_u16()
            ));
        }
        let mut people = response
            .json::<Vec<AssignablePerson>>()
            .await
            .map_err(|_| JiraAdapterError::InvalidResponse.to_string())?;
        people.retain(|person| person.active && !person.display_name.trim().is_empty());
        let exact = |person: &AssignablePerson| {
            person.display_name.trim().eq_ignore_ascii_case(who)
                || person
                    .email_address
                    .as_deref()
                    .is_some_and(|address| address.eq_ignore_ascii_case(who))
        };
        if people.iter().filter(|person| exact(person)).count() == 1 {
            people.retain(exact);
        }
        match people.as_slice() {
            [person] => Ok(OutgoingAssignee {
                account_id: person.account_id.clone(),
                name: person.display_name.trim().to_owned(),
            }),
            [] => Err(format!(
                "nobody who can be assigned a ticket in {project} matches \"{who}\"; Jira may know them by a fuller or different name, so ask the operator"
            )),
            several => Err(format!(
                "\"{who}\" matches several people in {project}: {}; ask the operator which, and give the full name",
                several
                    .iter()
                    .map(|person| person.display_name.trim())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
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
