//! Who sees a comment on a ticket, and notes for staff alone (ADR 0361).
//!
//! In a service desk project the person who raised a ticket sees every ordinary
//! comment on it. Any other project shows every comment to everyone who can
//! open the ticket, and has no staff-only notes. Jira says which a project is;
//! a comment's own `jsdPublic` does not, because it is true in both.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{JiraAdapterError, JiraReadinessProbe, authorize, endpoint, ensure_success};

/// Who sees an ordinary comment on a ticket.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JiraAudience {
    /// A service desk: the person who raised it does. Staff-only notes exist.
    Requester,
    /// Everyone who can open the ticket. There are no staff-only notes.
    Project,
}

#[derive(Deserialize)]
struct IssueProject {
    fields: IssueProjectFields,
}

#[derive(Deserialize)]
struct IssueProjectFields {
    project: ProjectKind,
}

#[derive(Deserialize)]
struct ProjectKind {
    #[serde(rename = "projectTypeKey")]
    kind: String,
}

/// What marks a comment as a staff-only note when Jira creates it.
pub(super) fn staff_only_property() -> Value {
    json!([{ "key": "sd.public.comment", "value": { "internal": true } }])
}

/// Whether Jira's answer to a new comment says the requester cannot see it.
/// Anything but a plain no is not a confirmation.
pub(super) fn kept_to_staff(answer: &Value) -> bool {
    answer["jsdPublic"] == Value::Bool(false)
}

impl JiraReadinessProbe {
    /// Who sees an ordinary comment on this ticket, read from Jira each time:
    /// a ticket can move to another project.
    pub(crate) async fn comment_audience(
        &self,
        issue_key: &str,
    ) -> Result<JiraAudience, JiraAdapterError> {
        let issue = super::valid_issue_identifier(issue_key)?;
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/issue/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(issue);
        url.query_pairs_mut().append_pair("fields", "project");
        let response = authorize(access.client.get(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())?;
        let issue = response
            .json::<IssueProject>()
            .await
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        Ok(if issue.fields.project.kind == "service_desk" {
            JiraAudience::Requester
        } else {
            JiraAudience::Project
        })
    }

    /// Refuses a staff-only note where Jira would show it to everyone. Asked
    /// right before every post of one: Jira takes the marking in any project
    /// and only a service desk honours it.
    pub(super) async fn takes_staff_notes(&self, issue_key: &str) -> Result<(), JiraAdapterError> {
        match self.comment_audience(issue_key).await? {
            JiraAudience::Requester => Ok(()),
            JiraAudience::Project => Err(JiraAdapterError::StaffNotesUnavailable),
        }
    }
}
