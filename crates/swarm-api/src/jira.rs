use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};

use futures_util::StreamExt;
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use swarm_domain::{JiraConnectionState, TaskPriority, TaskState};
use swarm_persistence::MAX_TASK_DESCRIPTION_BYTES as MAX_ISSUE_DESCRIPTION_BYTES;

mod audience;
mod outgoing;
pub(crate) use audience::JiraAudience;
pub(crate) use outgoing::{JiraPostError, JiraPosted, NewIssue};

const PAGE_SIZE: usize = 50;
const MAX_PROJECTS: usize = 500;
const MAX_PROJECT_STATUSES: usize = 128;
const MAX_ISSUES: usize = 200;
const MAX_TRANSITIONS: usize = 128;
const MAX_COMMENTS: usize = 100;
const MAX_ATTACHMENTS: usize = 40;
const MAX_ATTACHMENT_BYTES: usize = 15 * 1024 * 1024;

#[derive(Clone, Default)]
pub(crate) enum JiraReadinessProbe {
    #[default]
    NotConfigured,
    Configured {
        client: Box<Client>,
        /// Swappable while the process runs.
        ///
        /// These used to be read from the environment at start and fixed for
        /// the life of the process, so a fresh Hive could not connect Jira at
        /// all without editing a systemd unit and restarting — which is not
        /// something an operator can do from the settings page they are
        /// looking at. Reported 2026-08-24 from a first install: "she should
        /// be able to run through the auth flow herself with her creds."
        credentials: Arc<tokio::sync::RwLock<Option<JiraCredentials>>>,
    },
}

/// What one Atlassian account needs to reach its site.
#[derive(Clone, Debug)]
pub(crate) struct JiraCredentials {
    pub(crate) base_url: Url,
    pub(crate) email: Arc<str>,
    pub(crate) api_token: Arc<str>,
    /// When SWARM was handed this token — NOT when Atlassian minted it, and the
    /// difference is the whole reason this is worded carefully everywhere it
    /// surfaces.
    ///
    /// Atlassian expires an API token within a year of its CREATION, and tells
    /// us nothing about that date: basic auth carries no expiry and there is no
    /// endpoint to ask. A token can also be pasted months after it was made. So
    /// this is a LOWER BOUND on remaining life — the token was created at or
    /// before this instant, so it dies at or before this instant plus a year.
    /// Report it as "on or before", never as the expiry.
    ///
    /// `None` on a connection stored before this field existed. Unknown is a
    /// third state and must read as unknown, not as new.
    pub(crate) connected_at: Option<u64>,
}

#[derive(Clone)]
struct JiraAccess {
    client: Client,
    base_url: Url,
    authorization: JiraAuthorization,
}

#[derive(Clone)]
enum JiraAuthorization {
    Basic {
        email: Arc<str>,
        api_token: Arc<str>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct JiraReadiness {
    pub configured: bool,
    pub connection: JiraConnectionState,
    pub account_name: Option<String>,
    pub account_address: Option<String>,
    /// Unix seconds when this host was given the current API token, or `None`
    /// when it is not connected or the connection predates the field.
    ///
    /// A LOWER BOUND on the token's life, not its expiry — see
    /// `JiraCredentials::connected_at`. The wording lives in the UI because
    /// that is where the sentence is read.
    pub token_connected_at: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct JiraProject {
    pub id: String,
    pub key: String,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct JiraProjectStatus {
    pub id: String,
    pub name: String,
    pub category_key: String,
    pub recommended_task_state: TaskState,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct JiraIssue {
    pub id: String,
    pub key: String,
    pub summary: String,
    pub description: String,
    pub status_id: String,
    pub status_name: String,
    pub assignee_account_id: Option<String>,
    pub assignee_name: Option<String>,
    /// Who raised the issue. In a service desk the reporter is the customer
    /// a reply answers (ADR 0177).
    pub reporter_name: Option<String>,
    pub updated_at: String,
    /// What the reporting side considered important, mapped onto our four.
    ///
    /// ⚠️ ABSENT AND "MEDIUM" BOTH LAND ON Normal, AND THAT IS THE POINT. Jira
    /// priority is often unset, and depending on project configuration the API
    /// returns either null or an auto-applied default, usually Medium. Normal is
    /// already what every imported task got, so an auto-default cannot
    /// manufacture a judgement nobody made. The honest limit is that a
    /// DELIBERATE Medium and an auto-applied one are indistinguishable here —
    /// which is exactly the information the board had before, not a new loss.
    pub priority: TaskPriority,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct JiraComment {
    pub id: String,
    pub author_name: String,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    /// A note the person who raised the ticket does not see (ADR 0361).
    #[serde(default)]
    pub staff_only: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct JiraIssueAttachment {
    pub id: String,
    pub filename: String,
    pub media_type: String,
    pub byte_size: usize,
    pub is_image: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct JiraIssueDetail {
    pub summary: String,
    pub description: String,
    pub attachments: Vec<JiraIssueAttachment>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct JiraAttachmentContent {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct JiraTransitionResult {
    pub status_id: String,
    pub status_name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum JiraAdapterError {
    NotConfigured,
    CredentialsInvalid,
    PermissionDenied,
    NetworkUnavailable,
    InvalidResponse,
    ResponseLimitExceeded,
    TransitionUnavailable,
    /// Every comment in this project is seen by everyone who can open it.
    StaffNotesUnavailable,
    /// Jira took a staff-only note without saying it kept it to staff.
    StaffNoteNotConfirmed,
}

impl std::fmt::Display for JiraAdapterError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::NotConfigured => "Jira is not connected",
            Self::CredentialsInvalid => "Jira credentials are invalid",
            Self::PermissionDenied => "Jira denied access",
            Self::NetworkUnavailable => "Jira is temporarily unavailable",
            Self::InvalidResponse => "Jira returned an invalid response",
            Self::ResponseLimitExceeded => "Jira response exceeded the bounded operation limit",
            Self::TransitionUnavailable => {
                "Jira does not offer a mapped transition for this task state"
            }
            Self::StaffNotesUnavailable => {
                "This Jira project has no staff-only notes: everyone who can open the ticket sees every comment"
            }
            Self::StaffNoteNotConfirmed => {
                "Jira took the note but did not say it kept it to staff, so the person who raised the ticket may see it"
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(crate) struct JiraAccount {
    #[serde(rename = "accountId")]
    pub account_id: String,
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    #[serde(rename = "emailAddress")]
    pub email_address: Option<String>,
}

#[derive(Deserialize)]
struct JiraProjectPage {
    #[serde(default)]
    values: Vec<JiraProject>,
    #[serde(rename = "isLast")]
    is_last: Option<bool>,
    total: Option<usize>,
}

#[derive(Deserialize)]
struct JiraIssueTypeStatuses {
    #[serde(default)]
    statuses: Vec<JiraStatusResponse>,
}

#[derive(Deserialize)]
struct JiraStatusResponse {
    id: String,
    name: String,
    #[serde(rename = "statusCategory")]
    status_category: JiraStatusCategory,
}

#[derive(Deserialize)]
struct JiraStatusCategory {
    key: String,
}

#[derive(Deserialize)]
struct JiraIssuePage {
    #[serde(rename = "isLast")]
    is_last: Option<bool>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
    #[serde(default)]
    issues: Vec<JiraIssueResponse>,
}

#[derive(Deserialize)]
struct JiraIssueResponse {
    id: String,
    key: String,
    fields: JiraIssueFields,
}

#[derive(Deserialize)]
struct JiraIssueFields {
    summary: String,
    description: Option<serde_json::Value>,
    status: JiraIssueStatus,
    assignee: Option<JiraIssuePerson>,
    /// Defaulted: a project can hide the reporter field.
    #[serde(default)]
    reporter: Option<JiraIssuePerson>,
    updated: String,
    #[serde(default)]
    attachment: Vec<JiraIssueAttachmentResponse>,
    /// Defaulted, because a project that does not use priorities omits the
    /// field entirely and an issue with none set returns null.
    #[serde(default)]
    priority: Option<JiraIssuePriority>,
}

#[derive(Deserialize)]
struct JiraIssueAttachmentResponse {
    id: String,
    filename: String,
    #[serde(rename = "mimeType")]
    media_type: String,
    size: usize,
}

#[derive(Deserialize)]
struct JiraIssuePriority {
    name: Option<String>,
}

#[derive(Deserialize)]
struct JiraIssueStatus {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct JiraIssuePerson {
    #[serde(rename = "accountId")]
    account_id: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct JiraTransitionsResponse {
    #[serde(default)]
    transitions: Vec<JiraTransitionResponse>,
}

#[derive(Deserialize)]
struct JiraCommentPage {
    #[serde(default)]
    comments: Vec<JiraCommentResponse>,
}

#[derive(Deserialize)]
struct JiraCommentResponse {
    id: String,
    author: JiraIssuePerson,
    body: serde_json::Value,
    created: String,
    updated: String,
    #[serde(rename = "jsdPublic")]
    shown_to_requester: Option<bool>,
}

#[derive(Deserialize)]
struct JiraTransitionResponse {
    id: String,
    to: JiraTransitionStatus,
}

#[derive(Deserialize)]
struct JiraTransitionStatus {
    id: String,
    name: String,
}

impl JiraReadinessProbe {
    pub(crate) async fn browser_base_url(&self) -> Option<Url> {
        match self {
            Self::Configured { credentials, .. } => credentials
                .read()
                .await
                .as_ref()
                .map(|held| held.base_url.clone()),
            Self::NotConfigured => None,
        }
    }

    pub(crate) fn configured(
        base_url: &str,
        email: impl Into<Arc<str>>,
        api_token: impl Into<Arc<str>>,
    ) -> Result<Self, String> {
        let base_url =
            Url::parse(base_url).map_err(|_| "SWARM_JIRA_BASE_URL must be a valid URL")?;
        let permitted_transport = base_url.scheme() == "https"
            || (base_url.scheme() == "http"
                && base_url
                    .host_str()
                    .is_some_and(|host| matches!(host, "127.0.0.1" | "::1" | "localhost")));
        if !permitted_transport || base_url.username() != "" || base_url.password().is_some() {
            return Err(
                "SWARM_JIRA_BASE_URL must use HTTPS and must not contain credentials".to_owned(),
            );
        }
        Self::runtime(Some(JiraCredentials {
            base_url,
            email: email.into(),
            api_token: api_token.into(),
            // A host-configured token is handed over at every start, so this
            // moves forward on each restart and can only OVERSTATE remaining
            // life. Still a lower bound in the right direction: it is never
            // later than the token's creation.
            connected_at: Some(unix_seconds()),
        }))
    }

    /// A probe whose credentials can be set later, from the settings page.
    ///
    /// Installed even with nothing configured, so a fresh Hive has somewhere to
    /// put an Atlassian API token without editing a unit file and restarting.
    pub(crate) fn runtime(credentials: Option<JiraCredentials>) -> Result<Self, String> {
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|error| format!("Jira HTTP client could not start: {error}"))?;
        Ok(Self::Configured {
            client: Box::new(client),
            credentials: Arc::new(tokio::sync::RwLock::new(credentials)),
        })
    }

    /// Replaces the stored account, or clears it. Takes effect on the next
    /// request; nothing restarts.
    pub(crate) async fn set_credentials(&self, next: Option<JiraCredentials>) -> bool {
        match self {
            Self::Configured { credentials, .. } => {
                *credentials.write().await = next;
                true
            }
            Self::NotConfigured => false,
        }
    }

    /// When this host was handed the token it is holding, if it holds one.
    pub(crate) async fn token_connected_at(&self) -> Option<u64> {
        match self {
            Self::Configured { credentials, .. } => credentials
                .read()
                .await
                .as_ref()
                .and_then(|held| held.connected_at),
            Self::NotConfigured => None,
        }
    }

    pub(crate) async fn readiness(&self) -> JiraReadiness {
        // Read ONCE, and carry it into every branch below -- including the
        // failure ones. An expired token surfaces as CredentialsInvalid, so
        // that is exactly the branch where knowing the connection is a year
        // old turns a mystery refusal into an explanation.
        let token_connected_at = self.token_connected_at().await;
        if matches!(self, Self::NotConfigured) {
            return JiraReadiness {
                configured: false,
                connection: JiraConnectionState::NotConnected,
                account_name: None,
                account_address: None,
                token_connected_at: None,
            };
        }
        let access = match self.access().await {
            Ok(access) => access,
            Err(JiraAdapterError::NotConfigured) => {
                return JiraReadiness {
                    configured: true,
                    connection: JiraConnectionState::NotConnected,
                    account_name: None,
                    account_address: None,
                    token_connected_at,
                };
            }
            Err(JiraAdapterError::CredentialsInvalid) => {
                return JiraReadiness {
                    configured: true,
                    connection: JiraConnectionState::CredentialsInvalid,
                    account_name: None,
                    account_address: None,
                    token_connected_at,
                };
            }
            Err(JiraAdapterError::PermissionDenied) => {
                return JiraReadiness {
                    configured: true,
                    connection: JiraConnectionState::PermissionDenied,
                    account_name: None,
                    account_address: None,
                    token_connected_at,
                };
            }
            Err(_) => return unavailable(token_connected_at),
        };
        let Ok(mut project_probe_url) = endpoint(&access.base_url, "/rest/api/3/project/search")
        else {
            return unavailable(token_connected_at);
        };
        project_probe_url
            .query_pairs_mut()
            .append_pair("startAt", "0")
            .append_pair("maxResults", "1");
        let project_response =
            authorize(access.client.get(project_probe_url), &access.authorization)
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await;
        let Ok(project_response) = project_response else {
            return unavailable(token_connected_at);
        };
        match project_response.status() {
            StatusCode::UNAUTHORIZED => {
                return JiraReadiness {
                    configured: true,
                    connection: JiraConnectionState::CredentialsInvalid,
                    account_name: None,
                    account_address: None,
                    token_connected_at,
                };
            }
            StatusCode::FORBIDDEN => {
                return JiraReadiness {
                    configured: true,
                    connection: JiraConnectionState::PermissionDenied,
                    account_name: None,
                    account_address: None,
                    token_connected_at,
                };
            }
            status if status.is_success() => {}
            _ => return unavailable(token_connected_at),
        }

        // Project discovery is the capability Swarm requires. Profile access is
        // cosmetic and older otherwise-valid grants may not include read:jira-user.
        let profile = account(&access).await.ok();
        let account_name = profile
            .as_ref()
            .and_then(|account| account.display_name.clone())
            .filter(|name| !name.trim().is_empty());
        // Jira may hide email on OAuth profiles. A successfully authenticated
        // API-token connection already has the owner's login email; never use a
        // token, account ID or guessed address as contact identity.
        let account_address = profile
            .and_then(|account| account.email_address)
            .filter(|email| !email.trim().is_empty())
            .or_else(|| {
                let JiraAuthorization::Basic { email, .. } = &access.authorization;
                Some(email.to_string())
            });
        JiraReadiness {
            configured: true,
            connection: JiraConnectionState::Ready,
            account_name,
            account_address,
            token_connected_at,
        }
    }

    pub(crate) async fn projects(
        &self,
        query: Option<&str>,
    ) -> Result<Vec<JiraProject>, JiraAdapterError> {
        let access = self.access().await?;
        let mut projects = Vec::new();
        for start_at in (0..MAX_PROJECTS).step_by(PAGE_SIZE) {
            let mut url = endpoint(&access.base_url, "/rest/api/3/project/search")?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair("startAt", &start_at.to_string());
                pairs.append_pair("maxResults", &PAGE_SIZE.to_string());
                if let Some(query) = query.map(str::trim).filter(|value| !value.is_empty()) {
                    pairs.append_pair("query", query);
                }
            }
            let response = authorize(access.client.get(url), &access.authorization)
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await
                .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
            ensure_success(response.status())?;
            let bytes = response
                .bytes()
                .await
                .map_err(|_| JiraAdapterError::InvalidResponse)?;
            let page = serde_json::from_slice::<JiraProjectPage>(&bytes)
                .map_err(|_| JiraAdapterError::InvalidResponse)?;
            if page.values.len() > PAGE_SIZE {
                return Err(JiraAdapterError::ResponseLimitExceeded);
            }
            let page_len = page.values.len();
            projects.extend(page.values.into_iter().filter(valid_project));
            if projects.len() > MAX_PROJECTS {
                return Err(JiraAdapterError::ResponseLimitExceeded);
            }
            let exhausted = page.is_last == Some(true)
                || page_len < PAGE_SIZE
                || page.total.is_some_and(|total| start_at + page_len >= total);
            if exhausted {
                return Ok(projects);
            }
        }
        Err(JiraAdapterError::ResponseLimitExceeded)
    }

    pub(crate) async fn project_statuses(
        &self,
        project_id_or_key: &str,
    ) -> Result<Vec<JiraProjectStatus>, JiraAdapterError> {
        let access = self.access().await?;
        let project = project_id_or_key.trim();
        if project.is_empty() || project.len() > 128 || project.chars().any(char::is_control) {
            return Err(JiraAdapterError::InvalidResponse);
        }
        let mut url = endpoint(&access.base_url, "/rest/api/3/project/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(project)
            .push("statuses");
        let response = authorize(access.client.get(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())?;
        let bytes = response
            .bytes()
            .await
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        let issue_types = serde_json::from_slice::<Vec<JiraIssueTypeStatuses>>(&bytes)
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        let mut statuses = BTreeMap::new();
        for status in issue_types.into_iter().flat_map(|item| item.statuses) {
            if statuses.len() >= MAX_PROJECT_STATUSES && !statuses.contains_key(&status.id) {
                return Err(JiraAdapterError::ResponseLimitExceeded);
            }
            if status.id.is_empty() || status.name.trim().is_empty() {
                continue;
            }
            let category_key = status.status_category.key;
            statuses.insert(
                status.id.clone(),
                JiraProjectStatus {
                    recommended_task_state: recommended_state(&category_key, &status.name),
                    id: status.id,
                    name: status.name,
                    category_key,
                },
            );
        }
        Ok(statuses.into_values().collect())
    }

    pub(crate) async fn issues(
        &self,
        project_id: &str,
    ) -> Result<Vec<JiraIssue>, JiraAdapterError> {
        self.issues_with_scope(project_id, JiraIssueScope::All)
            .await
    }

    pub(crate) async fn hive_intake_issues(
        &self,
        project_id: &str,
    ) -> Result<Vec<JiraIssue>, JiraAdapterError> {
        self.issues_with_scope(project_id, JiraIssueScope::UnassignedOpen)
            .await
    }

    pub(crate) async fn assigned_open_issues(
        &self,
        project_id: &str,
    ) -> Result<Vec<JiraIssue>, JiraAdapterError> {
        self.issues_with_scope(project_id, JiraIssueScope::AssignedToCurrentUserOpen)
            .await
    }

    /// Fetches the exact set of already-linked issues, including terminal Jira states.
    /// This avoids losing an older or closed linked issue behind a project's bounded
    /// newest-first catalog window.
    pub(crate) async fn linked_issues(
        &self,
        issue_ids: &[String],
    ) -> Result<Vec<JiraIssue>, JiraAdapterError> {
        if issue_ids.is_empty() {
            return Ok(Vec::new());
        }
        if issue_ids.len() > MAX_ISSUES
            || issue_ids.iter().any(|id| {
                id.trim().is_empty() || id.len() > 128 || id.chars().any(char::is_control)
            })
        {
            return Err(JiraAdapterError::InvalidResponse);
        }
        let quoted_ids = issue_ids
            .iter()
            .map(|id| {
                format!(
                    "\"{}\"",
                    id.trim().replace('\\', "\\\\").replace('"', "\\\"")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.search_issues(&format!("id in ({quoted_ids}) ORDER BY updated DESC"))
            .await
    }

    async fn issues_with_scope(
        &self,
        project_id: &str,
        scope: JiraIssueScope,
    ) -> Result<Vec<JiraIssue>, JiraAdapterError> {
        let project_id = project_id.trim();
        if project_id.is_empty()
            || project_id.len() > 128
            || project_id.chars().any(char::is_control)
        {
            return Err(JiraAdapterError::InvalidResponse);
        }
        let jql_project = if project_id
            .chars()
            .all(|character| character.is_ascii_digit())
        {
            project_id.to_owned()
        } else {
            format!(
                "\"{}\"",
                project_id.replace('\\', "\\\\").replace('\"', "\\\"")
            )
        };
        let jql = match scope {
            JiraIssueScope::All => format!("project = {jql_project} ORDER BY updated DESC"),
            JiraIssueScope::UnassignedOpen => format!(
                "project = {jql_project} AND assignee IS EMPTY AND statusCategory != Done ORDER BY updated DESC"
            ),
            JiraIssueScope::AssignedToCurrentUserOpen => format!(
                "project = {jql_project} AND assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC"
            ),
        };
        self.search_issues(&jql).await
    }

    async fn search_issues(&self, jql: &str) -> Result<Vec<JiraIssue>, JiraAdapterError> {
        let access = self.access().await?;
        let mut issues = Vec::new();
        let mut next_page_token: Option<String> = None;
        for _ in 0..(MAX_ISSUES / PAGE_SIZE) {
            let mut url = endpoint(&access.base_url, "/rest/api/3/search/jql")?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair("jql", jql);
                pairs.append_pair("maxResults", &PAGE_SIZE.to_string());
                pairs.append_pair(
                    "fields",
                    "summary,description,status,assignee,reporter,updated,priority",
                );
                if let Some(token) = next_page_token.as_deref() {
                    pairs.append_pair("nextPageToken", token);
                }
            }
            let response = authorize(access.client.get(url), &access.authorization)
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await
                .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
            ensure_success(response.status())?;
            let bytes = response
                .bytes()
                .await
                .map_err(|_| JiraAdapterError::InvalidResponse)?;
            let page = serde_json::from_slice::<JiraIssuePage>(&bytes)
                .map_err(|_| JiraAdapterError::InvalidResponse)?;
            if page.issues.len() > PAGE_SIZE {
                return Err(JiraAdapterError::ResponseLimitExceeded);
            }
            issues.extend(page.issues.into_iter().filter_map(jira_issue));
            if issues.len() > MAX_ISSUES {
                return Err(JiraAdapterError::ResponseLimitExceeded);
            }
            if page.is_last == Some(true) || page.next_page_token.is_none() {
                return Ok(issues);
            }
            next_page_token = page.next_page_token;
        }
        Ok(issues)
    }

    pub(crate) async fn current_account(&self) -> Result<JiraAccount, JiraAdapterError> {
        let access = self.access().await?;
        account(&access).await
    }

    pub(crate) async fn assign_issue(
        &self,
        issue_id_or_key: &str,
        account_id: &str,
    ) -> Result<(), JiraAdapterError> {
        let issue = issue_id_or_key.trim();
        let account_id = account_id.trim();
        if issue.is_empty()
            || issue.len() > 128
            || issue.chars().any(char::is_control)
            || account_id.is_empty()
            || account_id.len() > 128
            || account_id.chars().any(char::is_control)
        {
            return Err(JiraAdapterError::InvalidResponse);
        }
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/issue/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(issue)
            .push("assignee");
        let response = authorize(access.client.put(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&serde_json::json!({ "accountId": account_id }))
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())
    }

    pub(crate) async fn claim_unassigned_issues(
        &self,
        issues: &mut [JiraIssue],
    ) -> Result<(), JiraAdapterError> {
        if !issues
            .iter()
            .any(|issue| issue.assignee_account_id.is_none())
        {
            return Ok(());
        }
        let account = self.current_account().await?;
        for issue in issues
            .iter_mut()
            .filter(|issue| issue.assignee_account_id.is_none())
        {
            self.assign_issue(&issue.id, &account.account_id).await?;
            issue.assignee_account_id = Some(account.account_id.clone());
            issue.assignee_name.clone_from(&account.display_name);
        }
        Ok(())
    }

    pub(crate) async fn comments(
        &self,
        issue_id_or_key: &str,
    ) -> Result<Vec<JiraComment>, JiraAdapterError> {
        let issue = issue_id_or_key.trim();
        if issue.is_empty() || issue.len() > 128 || issue.chars().any(char::is_control) {
            return Err(JiraAdapterError::InvalidResponse);
        }
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/issue/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(issue)
            .push("comment");
        url.query_pairs_mut()
            .append_pair("startAt", "0")
            .append_pair("maxResults", &MAX_COMMENTS.to_string())
            .append_pair("orderBy", "created");
        let response = authorize(access.client.get(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())?;
        let bytes = response
            .bytes()
            .await
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        let page = serde_json::from_slice::<JiraCommentPage>(&bytes)
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        if page.comments.len() > MAX_COMMENTS {
            return Err(JiraAdapterError::ResponseLimitExceeded);
        }
        Ok(page
            .comments
            .into_iter()
            .filter_map(|comment| {
                let body = jira_document_text(&comment.body);
                let author_name = comment
                    .author
                    .display_name
                    .unwrap_or_else(|| "Jira user".into());
                if comment.id.trim().is_empty()
                    || body.is_empty()
                    || comment.created.trim().is_empty()
                    || comment.updated.trim().is_empty()
                {
                    return None;
                }
                Some(JiraComment {
                    id: comment.id,
                    author_name,
                    body,
                    created_at: comment.created,
                    updated_at: comment.updated,
                    staff_only: comment.shown_to_requester == Some(false),
                })
            })
            .collect())
    }

    pub(crate) async fn issue_detail(
        &self,
        issue_id_or_key: &str,
    ) -> Result<JiraIssueDetail, JiraAdapterError> {
        let issue = valid_issue_identifier(issue_id_or_key)?;
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/issue/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(issue);
        url.query_pairs_mut().append_pair(
            "fields",
            "summary,description,attachment,status,assignee,reporter,updated,priority",
        );
        let response = authorize(access.client.get(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())?;
        let bytes = response
            .bytes()
            .await
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        let response = serde_json::from_slice::<JiraIssueResponse>(&bytes)
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        let summary = response.fields.summary.trim().to_owned();
        if summary.is_empty() || summary.len() > 240 {
            return Err(JiraAdapterError::InvalidResponse);
        }
        if response.fields.attachment.len() > MAX_ATTACHMENTS {
            return Err(JiraAdapterError::ResponseLimitExceeded);
        }
        let attachments = response
            .fields
            .attachment
            .into_iter()
            .filter_map(valid_attachment)
            .collect();
        Ok(JiraIssueDetail {
            summary,
            description: response
                .fields
                .description
                .as_ref()
                .map(jira_document_text)
                .unwrap_or_default(),
            attachments,
        })
    }

    pub(crate) async fn attachment(
        &self,
        issue_id_or_key: &str,
        attachment_id: &str,
    ) -> Result<JiraAttachmentContent, JiraAdapterError> {
        let attachment_id = valid_attachment_identifier(attachment_id)?;
        let detail = self.issue_detail(issue_id_or_key).await?;
        let attachment = detail
            .attachments
            .into_iter()
            .find(|candidate| candidate.id == attachment_id)
            .filter(|candidate| candidate.is_image)
            .ok_or(JiraAdapterError::PermissionDenied)?;
        if attachment.byte_size > MAX_ATTACHMENT_BYTES {
            return Err(JiraAdapterError::ResponseLimitExceeded);
        }
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/attachment/content/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(attachment_id);
        // Atlassian normally redirects this endpoint to its media host. Asking
        // Jira to proxy the bytes keeps the bounded download on the already
        // authenticated API connection and avoids cross-host redirect/TLS
        // failures in long-running installations.
        url.query_pairs_mut().append_pair("redirect", "false");
        // Atlassian returns HTTP 406 when this non-redirect endpoint receives
        // a media-specific Accept header. Let Jira select the representation,
        // then enforce the declared type and file signature below.
        let response = authorize(access.client.get(url), &access.authorization)
            .send()
            .await
            .map_err(|error| {
                tracing::warn!(
                    timeout = error.is_timeout(),
                    connect = error.is_connect(),
                    request = error.is_request(),
                    status = ?error.status(),
                    "Jira attachment content request failed"
                );
                JiraAdapterError::NetworkUnavailable
            })?;
        ensure_success(response.status())?;
        if response
            .content_length()
            .is_some_and(|length| length > MAX_ATTACHMENT_BYTES as u64)
        {
            return Err(JiraAdapterError::ResponseLimitExceeded);
        }
        let mut bytes = Vec::with_capacity(attachment.byte_size.min(MAX_ATTACHMENT_BYTES));
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| JiraAdapterError::InvalidResponse)?;
            if bytes.len().saturating_add(chunk.len()) > MAX_ATTACHMENT_BYTES {
                return Err(JiraAdapterError::ResponseLimitExceeded);
            }
            bytes.extend_from_slice(&chunk);
        }
        if bytes.is_empty() || !matches_image_signature(&attachment.media_type, &bytes) {
            return Err(JiraAdapterError::InvalidResponse);
        }
        Ok(JiraAttachmentContent {
            media_type: attachment.media_type,
            bytes,
        })
    }

    pub(crate) async fn add_comment(
        &self,
        issue_id_or_key: &str,
        body: &str,
        staff_only: bool,
    ) -> Result<(), JiraAdapterError> {
        let issue = issue_id_or_key.trim();
        let body = body.trim();
        if issue.is_empty()
            || issue.len() > 128
            || issue.chars().any(char::is_control)
            || body.is_empty()
            || body.len() > 4_000
            || body.chars().any(|character| character == '\0')
        {
            return Err(JiraAdapterError::InvalidResponse);
        }
        if staff_only {
            self.takes_staff_notes(issue).await?;
        }
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/issue/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(issue)
            .push("comment");
        let mut comment = serde_json::json!({
            "body": {
                "type": "doc",
                "version": 1,
                "content": [{
                    "type": "paragraph",
                    "content": [{ "type": "text", "text": body }]
                }]
            }
        });
        if staff_only {
            comment["properties"] = audience::staff_only_property();
        }
        let response = authorize(access.client.post(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&comment)
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())?;
        if staff_only {
            let answer = response.json().await.unwrap_or(serde_json::Value::Null);
            if !audience::kept_to_staff(&answer) {
                return Err(JiraAdapterError::StaffNoteNotConfirmed);
            }
        }
        Ok(())
    }

    pub(crate) async fn transition_issue(
        &self,
        issue_id_or_key: &str,
        target_status_ids: &[String],
    ) -> Result<JiraTransitionResult, JiraAdapterError> {
        let issue = issue_id_or_key.trim();
        let targets = target_status_ids
            .iter()
            .map(|status| status.trim())
            .filter(|status| !status.is_empty() && status.len() <= 128)
            .collect::<HashSet<_>>();
        if issue.is_empty()
            || issue.len() > 128
            || issue.chars().any(char::is_control)
            || targets.is_empty()
        {
            return Err(JiraAdapterError::InvalidResponse);
        }
        let access = self.access().await?;
        let mut url = endpoint(&access.base_url, "/rest/api/3/issue/")?;
        url.path_segments_mut()
            .map_err(|()| JiraAdapterError::InvalidResponse)?
            .pop_if_empty()
            .push(issue)
            .push("transitions");
        let response = authorize(access.client.get(url.clone()), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())?;
        let bytes = response
            .bytes()
            .await
            .map_err(|_| JiraAdapterError::InvalidResponse)?;
        let transitions = serde_json::from_slice::<JiraTransitionsResponse>(&bytes)
            .map_err(|_| JiraAdapterError::InvalidResponse)?
            .transitions;
        if transitions.len() > MAX_TRANSITIONS {
            return Err(JiraAdapterError::ResponseLimitExceeded);
        }
        let transition = transitions
            .into_iter()
            .find(|transition| targets.contains(transition.to.id.trim()))
            .ok_or(JiraAdapterError::TransitionUnavailable)?;
        if transition.id.trim().is_empty()
            || transition.id.len() > 128
            || transition.to.name.trim().is_empty()
            || transition.to.name.len() > 240
        {
            return Err(JiraAdapterError::InvalidResponse);
        }
        let response = authorize(access.client.post(url), &access.authorization)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&serde_json::json!({ "transition": { "id": transition.id } }))
            .send()
            .await
            .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
        ensure_success(response.status())?;
        Ok(JiraTransitionResult {
            status_id: transition.to.id,
            status_name: transition.to.name,
        })
    }

    async fn access(&self) -> Result<JiraAccess, JiraAdapterError> {
        match self {
            Self::NotConfigured => Err(JiraAdapterError::NotConfigured),
            Self::Configured {
                client,
                credentials,
            } => {
                let held = credentials.read().await;
                let held = held.as_ref().ok_or(JiraAdapterError::NotConfigured)?;
                Ok(JiraAccess {
                    client: client.as_ref().clone(),
                    base_url: held.base_url.clone(),
                    authorization: JiraAuthorization::Basic {
                        email: held.email.clone(),
                        api_token: held.api_token.clone(),
                    },
                })
            }
        }
    }
}

#[derive(Clone, Copy)]
enum JiraIssueScope {
    All,
    UnassignedOpen,
    AssignedToCurrentUserOpen,
}

pub(crate) fn issue_url(base_url: &Url, issue_key: &str) -> Option<String> {
    let issue_key = issue_key.trim();
    if issue_key.is_empty()
        || issue_key.len() > 128
        || issue_key.chars().any(char::is_control)
        || !matches!(base_url.scheme(), "https" | "http")
    {
        return None;
    }
    let mut url = base_url.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut()
        .ok()?
        .clear()
        .push("browse")
        .push(issue_key);
    Some(url.into())
}

fn authorize(
    request: reqwest::RequestBuilder,
    authorization: &JiraAuthorization,
) -> reqwest::RequestBuilder {
    let JiraAuthorization::Basic { email, api_token } = authorization;
    request.basic_auth(email.as_ref(), Some(api_token.as_ref()))
}

async fn account(access: &JiraAccess) -> Result<JiraAccount, JiraAdapterError> {
    let url = endpoint(&access.base_url, "/rest/api/3/myself")?;
    let response = authorize(access.client.get(url), &access.authorization)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| JiraAdapterError::NetworkUnavailable)?;
    ensure_success(response.status())?;
    let bytes = response
        .bytes()
        .await
        .map_err(|_| JiraAdapterError::InvalidResponse)?;
    let account = serde_json::from_slice::<JiraAccount>(&bytes)
        .map_err(|_| JiraAdapterError::InvalidResponse)?;
    if account.account_id.trim().is_empty()
        || account.account_id.len() > 128
        || account.account_id.chars().any(char::is_control)
    {
        return Err(JiraAdapterError::InvalidResponse);
    }
    Ok(account)
}

fn endpoint(base_url: &Url, path: &str) -> Result<Url, JiraAdapterError> {
    Url::parse(&format!(
        "{}{}",
        base_url.as_str().trim_end_matches('/'),
        path
    ))
    .map_err(|_| JiraAdapterError::InvalidResponse)
}

fn ensure_success(status: StatusCode) -> Result<(), JiraAdapterError> {
    match status {
        value if value.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED => Err(JiraAdapterError::CredentialsInvalid),
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => Err(JiraAdapterError::PermissionDenied),
        _ => Err(JiraAdapterError::NetworkUnavailable),
    }
}

fn valid_project(project: &JiraProject) -> bool {
    !project.id.trim().is_empty()
        && project.id.len() <= 128
        && !project.key.trim().is_empty()
        && project.key.len() <= 64
        && !project.name.trim().is_empty()
        && project.name.len() <= 240
}

fn valid_issue_identifier(value: &str) -> Result<&str, JiraAdapterError> {
    let value = value.trim();
    if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
        return Err(JiraAdapterError::InvalidResponse);
    }
    Ok(value)
}

fn valid_attachment_identifier(value: &str) -> Result<&str, JiraAdapterError> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return Err(JiraAdapterError::InvalidResponse);
    }
    Ok(value)
}

fn valid_attachment(value: JiraIssueAttachmentResponse) -> Option<JiraIssueAttachment> {
    let filename = value.filename.trim().to_owned();
    let media_type = value.media_type.trim().to_ascii_lowercase();
    if valid_attachment_identifier(&value.id).is_err()
        || filename.is_empty()
        || filename.len() > 240
        || filename.chars().any(char::is_control)
        || media_type.len() > 128
        || media_type.chars().any(char::is_control)
    {
        return None;
    }
    let is_image = matches!(
        media_type.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    );
    Some(JiraIssueAttachment {
        id: value.id,
        filename,
        media_type,
        byte_size: value.size,
        is_image,
    })
}

fn matches_image_signature(media_type: &str, bytes: &[u8]) -> bool {
    match media_type {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "image/webp" => bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
        _ => false,
    }
}

/// The lifecycle state a Jira status is offered as, before the operator edits it.
///
/// Jira exposes three status categories, so a recommendation drawn from the
/// category alone can only ever produce three of the six lifecycle states, and
/// blocked, review, and draft become unreachable from the defaults the settings
/// page fills in. A binding built by accepting those defaults cannot express
/// half its own lifecycle, and the failure only surfaces later, when someone
/// tries to move a task to a state no status was mapped to.
///
/// The status name carries what the category cannot. It is only a default, and
/// the operator overrides it in the same dropdown, so a wrong guess costs a
/// correction rather than a broken workflow — which is what the alternative
/// costs today.
fn recommended_state(category_key: &str, status_name: &str) -> TaskState {
    // A finished status is finished, whatever it is called. Jira's done
    // category is unambiguous, and a name like "Approved" or "Reviewed"
    // describes how the work ended rather than something still awaited.
    if matches!(category_key, "done" | "completed") {
        return TaskState::Completed;
    }
    // Below that, the name carries what the category cannot: two categories
    // have to cover four remaining states.
    let name = status_name.trim().to_ascii_lowercase();
    if name.contains("review") || name.contains("proofing") || name.contains("approval") {
        return TaskState::Review;
    }
    if name.contains("block")
        || name.contains("waiting")
        || name.contains("on hold")
        || name.contains("impediment")
    {
        return TaskState::Blocked;
    }
    // A backlog is work nobody has committed to. Ready claims the opposite —
    // triaged, available, someone may pick it up now — and the board makes that
    // stronger claim on weaker evidence if these are conflated. Draft is what
    // "not decided about yet" already means here, and Queen triages drafts.
    //
    // Blast radius is the reason this matters more than one row: sync a project
    // with a real backlog and the Ready column fills with work nobody has
    // chosen, which destroys the meaning of Ready for everything beside it.
    if name.contains("backlog") || name.contains("icebox") || name.contains("triage") {
        return TaskState::Draft;
    }
    match category_key {
        "indeterminate" | "in-flight" | "in_progress" => TaskState::Active,
        _ => TaskState::Ready,
    }
}

fn jira_issue(issue: JiraIssueResponse) -> Option<JiraIssue> {
    let summary = issue.fields.summary.trim().to_owned();
    let description = issue
        .fields
        .description
        .as_ref()
        .map(jira_document_text)
        .unwrap_or_default();
    let status_name = issue.fields.status.name.trim().to_owned();
    if issue.id.is_empty()
        || issue.id.len() > 128
        || issue.key.is_empty()
        || issue.key.len() > 128
        || summary.is_empty()
        || summary.len() > 240
        || issue.fields.status.id.is_empty()
        || status_name.is_empty()
        || issue.fields.updated.is_empty()
    {
        return None;
    }
    Some(JiraIssue {
        id: issue.id,
        key: issue.key,
        summary,
        description,
        status_id: issue.fields.status.id,
        status_name,
        assignee_account_id: issue
            .fields
            .assignee
            .as_ref()
            .and_then(|assignee| assignee.account_id.clone()),
        assignee_name: issue
            .fields
            .assignee
            .and_then(|assignee| assignee.display_name),
        reporter_name: issue
            .fields
            .reporter
            .and_then(|reporter| reporter.display_name),
        updated_at: issue.fields.updated,
        priority: task_priority_from_jira(
            issue
                .fields
                .priority
                .as_ref()
                .and_then(|priority| priority.name.as_deref()),
        ),
    })
}

/// Jira's five default levels onto our four.
///
/// ⚠️ EVERY UNKNOWN NAME FALLS TO Normal ON PURPOSE. A priority SCHEME is
/// configurable, so the names here are the default set and nothing guarantees a
/// project uses them. Guessing at an unrecognised label would invent a ranking
/// from a string we do not understand; landing on Normal leaves the task exactly
/// where it lands today, so an unfamiliar scheme degrades to current behaviour
/// rather than to a wrong answer.
///
/// Lowest and Low both become Low because there is no fifth level to hold them
/// apart, and collapsing downward is the direction that cannot overstate
/// importance.
fn task_priority_from_jira(name: Option<&str>) -> TaskPriority {
    match name
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "highest" => TaskPriority::Urgent,
        "high" => TaskPriority::High,
        "low" | "lowest" => TaskPriority::Low,
        _ => TaskPriority::Normal,
    }
}

#[cfg(test)]
mod priority_tests {
    use super::*;

    /// ⚠️ AN AUTO-APPLIED DEFAULT MUST NOT READ AS A JUDGEMENT.
    ///
    /// The ticket's own design note is the reason this mapping is safe: Jira
    /// priority is often unset, and depending on project configuration the API
    /// returns either null or an auto-applied default, usually "Medium". Both
    /// land on Normal — which is exactly where every imported task already
    /// landed — so switching this on cannot invent a ranking nobody chose.
    ///
    /// The three cases are asserted together because the claim is that they are
    /// INDISTINGUISHABLE by design, not that each happens to work.
    #[test]
    fn an_absent_or_default_jira_priority_lands_where_todays_imports_already_land() {
        assert_eq!(task_priority_from_jira(None), TaskPriority::Normal);
        assert_eq!(
            task_priority_from_jira(Some("Medium")),
            TaskPriority::Normal
        );
        assert_eq!(task_priority_from_jira(Some("")), TaskPriority::Normal);
    }

    /// The levels a default Jira scheme actually sends, case and padding as the
    /// API has been seen to return them.
    #[test]
    fn the_default_jira_levels_map_onto_our_four() {
        for (name, expected) in [
            ("Highest", TaskPriority::Urgent),
            ("High", TaskPriority::High),
            ("Medium", TaskPriority::Normal),
            ("Low", TaskPriority::Low),
            ("Lowest", TaskPriority::Low),
            ("  high  ", TaskPriority::High),
            ("HIGHEST", TaskPriority::Urgent),
        ] {
            assert_eq!(
                task_priority_from_jira(Some(name)),
                expected,
                "{name} mapped wrong"
            );
        }
    }

    /// ⚠️ AN UNRECOGNISED SCHEME DEGRADES TO TODAY, NOT TO A GUESS.
    ///
    /// A Jira priority scheme is configurable, so nothing guarantees the default
    /// names. Inventing a ranking from a label we do not understand would be
    /// worse than the absence this ticket is about: it would be a judgement
    /// nobody made, wearing the authority of one that was. Normal is where these
    /// tasks land today, so an unfamiliar scheme is no worse off than before.
    #[test]
    fn an_unrecognised_priority_name_does_not_invent_a_ranking() {
        for name in ["P0", "Blocker", "Critical", "Trivial", "Severity 1", "🔥"] {
            assert_eq!(
                task_priority_from_jira(Some(name)),
                TaskPriority::Normal,
                "{name} must not be guessed at"
            );
        }
    }
}

/// Containers that hold nothing of their own, so an empty one loses nothing.
const DOCUMENT_CONTAINERS: &[&str] = &[
    "doc",
    "paragraph",
    "heading",
    "bulletList",
    "orderedList",
    "listItem",
    "blockquote",
    "codeBlock",
    "rule",
    "panel",
    "expand",
    "nestedExpand",
    "table",
    "tableRow",
    "tableCell",
    "tableHeader",
    "mediaSingle",
    "mediaGroup",
    "caption",
    "taskList",
    "taskItem",
    "decisionList",
    "decisionItem",
    "layoutSection",
    "layoutColumn",
];

/// Jira's rich-text description as the plain text a worker reads.
///
/// ⚠️ A NODE WHOSE TEXT LIVES IN `attrs` IS NOT A `text` NODE, AND READING
/// ONLY `text` NODES DROPPED EVERY ONE OF THEM. An issue key pasted into Jira
/// becomes an `inlineCard` holding only a URL, so "Ready once ABC-102 and
/// ABC-103 are done" reached the board as "Ready once  and  are done". 78
/// such cards were found across 70 issues of one project in a fortnight, and
/// nothing said anything was missing.
///
/// So each kind is written out from what it holds: an issue link as its key,
/// any other link as its URL, a mention, date, status or emoji as its text.
/// Anything whose text is unknown becomes a visible placeholder rather than
/// nothing, because a gap a reader cannot see is worse than one they can.
fn jira_document_text(value: &serde_json::Value) -> String {
    fn visit(value: &serde_json::Value, output: &mut String) {
        match value {
            serde_json::Value::String(text) => output.push_str(text),
            serde_json::Value::Array(items) => {
                for item in items {
                    visit(item, output);
                }
            }
            serde_json::Value::Object(object) => {
                let node_type = object.get("type").and_then(serde_json::Value::as_str);
                if node_type.is_some_and(|kind| write_leaf(kind, object, output)) {
                    return;
                }
                if let Some(content) = object.get("content") {
                    visit(content, output);
                } else if let Some(kind) = node_type
                    && !DOCUMENT_CONTAINERS.contains(&kind)
                {
                    output.push('[');
                    output.push_str(kind);
                    output.push_str(" not shown]");
                }
                if matches!(
                    node_type,
                    Some(
                        "paragraph"
                            | "heading"
                            | "listItem"
                            | "blockquote"
                            | "codeBlock"
                            | "mediaSingle"
                            | "mediaGroup"
                    )
                ) && !output.ends_with('\n')
                {
                    output.push('\n');
                }
            }
            _ => {}
        }
    }

    let mut output = String::new();
    visit(value, &mut output);
    let normalized = output.trim().replace("\n\n\n", "\n\n");
    if normalized.len() <= MAX_ISSUE_DESCRIPTION_BYTES {
        return normalized;
    }
    let mut boundary = MAX_ISSUE_DESCRIPTION_BYTES;
    while !normalized.is_char_boundary(boundary) {
        boundary -= 1;
    }
    normalized[..boundary].trim_end().to_owned()
}

/// Writes a node that carries its own text instead of child content, and says
/// whether it was one.
fn write_leaf(
    kind: &str,
    node: &serde_json::Map<String, serde_json::Value>,
    output: &mut String,
) -> bool {
    let attr = |name: &str| {
        node.get("attrs")
            .and_then(|attrs| attrs.get(name))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    match kind {
        "text" => {
            if let Some(text) = node.get("text").and_then(serde_json::Value::as_str) {
                output.push_str(text);
            }
        }
        "hardBreak" => output.push('\n'),
        "inlineCard" => output.push_str(&card_text(node.get("attrs"))),
        "blockCard" | "embedCard" => {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&card_text(node.get("attrs")));
            output.push('\n');
        }
        // Never the account id: it is not a name anyone knows.
        "mention" => output.push_str(attr("text").unwrap_or("[mention]")),
        "date" => output.push_str(
            &attr("timestamp")
                .and_then(document_date)
                .unwrap_or_else(|| "[date]".to_owned()),
        ),
        "status" => output.push_str(attr("text").unwrap_or("[status]")),
        "emoji" => output.push_str(
            attr("text")
                .or_else(|| attr("shortName"))
                .unwrap_or("[emoji]"),
        ),
        "media" | "mediaInline" => match attr("alt") {
            Some(alt) => {
                output.push_str("[attachment: ");
                output.push_str(alt);
                output.push(']');
            }
            None => output.push_str("[attachment]"),
        },
        _ => return false,
    }
    true
}

/// A link card as the text a reader needs: an issue's key for a Jira issue
/// link, else the URL, else the name its linked data gives.
///
/// Jira writes an issue link as `https://<site>/browse/ABC-102#icft=ABC-102`.
/// The key is what the editor shows and what a worker searches for; the
/// fragment is Jira's own bookkeeping.
fn card_text(attrs: Option<&serde_json::Value>) -> String {
    let field = |value: Option<&serde_json::Value>, name: &str| {
        value
            .and_then(|value| value.get(name))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    if let Some(url) = field(attrs, "url") {
        return issue_key_from_url(&url).unwrap_or(url);
    }
    let data = attrs.and_then(|attrs| attrs.get("data"));
    field(data, "name")
        .or_else(|| field(data, "url"))
        .unwrap_or_else(|| "[link]".to_owned())
}

fn issue_key_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let mut segments = parsed.path_segments()?;
    if segments.next()? != "browse" {
        return None;
    }
    let key = segments.next()?;
    if segments.next().is_some_and(|rest| !rest.is_empty()) {
        return None;
    }
    let (project, number) = key.split_once('-')?;
    let valid = project.starts_with(|c: char| c.is_ascii_uppercase())
        && project
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit());
    valid.then(|| key.to_owned())
}

/// A date node's timestamp as an ISO date. Atlassian's reference shows epoch
/// seconds and the editor writes milliseconds, so both are read; a date is a
/// calendar day at UTC midnight, so it is formatted in UTC. A value of a
/// hundred billion or more is milliseconds: as seconds it would be past the
/// year 5000, and the only milliseconds it misreads fall before March 1973.
fn document_date(timestamp: &str) -> Option<String> {
    let value = timestamp.parse::<i64>().ok()?;
    let seconds = if value.unsigned_abs() >= 100_000_000_000 {
        value / 1000
    } else {
        value
    };
    chrono::DateTime::from_timestamp(seconds, 0).map(|date| date.format("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod document_text_tests {
    use super::*;
    use serde_json::json;

    fn paragraph(content: &serde_json::Value) -> serde_json::Value {
        json!({ "type": "doc", "version": 1, "content": [{ "type": "paragraph", "content": content }] })
    }

    /// The live shape, read 2026-10-30: the key was the only
    /// thing in the sentence a worker needed, and it was the thing dropped.
    #[test]
    fn an_issue_link_reads_as_its_key() {
        let document = paragraph(&json!([
            { "type": "text", "text": "Status: Ready once " },
            { "type": "inlineCard", "attrs": { "url": "https://example.atlassian.net/browse/ABC-102#icft=ABC-102" } },
            { "type": "text", "text": " and " },
            { "type": "inlineCard", "attrs": { "url": "https://example.atlassian.net/browse/ABC-103#icft=ABC-103" } },
            { "type": "text", "text": " are done." }
        ]));
        assert_eq!(
            jira_document_text(&document),
            "Status: Ready once ABC-102 and ABC-103 are done."
        );
    }

    #[test]
    fn any_other_link_reads_as_its_url_or_its_linked_name() {
        let document = paragraph(&json!([
            { "type": "inlineCard", "attrs": { "url": "https://github.com/example/app/pull/704" } },
            { "type": "text", "text": " / " },
            { "type": "inlineCard", "attrs": { "url": "https://example.atlassian.net/browse/ABC-102/extra" } },
            { "type": "text", "text": " / " },
            { "type": "inlineCard", "attrs": { "data": { "@type": "Document", "name": "Search design" } } },
            { "type": "text", "text": " / " },
            { "type": "inlineCard", "attrs": { "data": { "@type": "Document" } } }
        ]));
        assert_eq!(
            jira_document_text(&document),
            "https://github.com/example/app/pull/704 / \
             https://example.atlassian.net/browse/ABC-102/extra / Search design / [link]"
        );
    }

    #[test]
    fn a_block_card_stands_on_its_own_line() {
        let document = json!({ "type": "doc", "version": 1, "content": [
            { "type": "paragraph", "content": [{ "type": "text", "text": "Depends on:" }] },
            { "type": "blockCard", "attrs": { "url": "https://example.atlassian.net/browse/ABC-101" } },
            { "type": "embedCard", "attrs": { "url": "https://example.test/board", "layout": "wide" } },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Then ship." }] }
        ] });
        assert_eq!(
            jira_document_text(&document),
            "Depends on:\nABC-101\nhttps://example.test/board\nThen ship."
        );
    }

    /// The account id is an opaque identifier, not a name. Writing it in place
    /// of a missing name would look like information and be none.
    #[test]
    fn a_mention_reads_as_its_name_and_never_its_account_id() {
        let document = paragraph(&json!([
            { "type": "text", "text": "Ask " },
            { "type": "mention", "attrs": { "id": "557058:abc", "text": "@Bea Lopez" } },
            { "type": "text", "text": " or " },
            { "type": "mention", "attrs": { "id": "557058:def" } }
        ]));
        let text = jira_document_text(&document);
        assert_eq!(text, "Ask @Bea Lopez or [mention]");
        assert!(!text.contains("557058"));
    }

    #[test]
    fn a_date_reads_as_its_calendar_day_whether_seconds_or_milliseconds() {
        let document = paragraph(&json!([
            { "type": "date", "attrs": { "timestamp": "1582152559" } },
            { "type": "text", "text": " " },
            { "type": "date", "attrs": { "timestamp": "1582070400000" } },
            { "type": "text", "text": " " },
            { "type": "date", "attrs": { "timestamp": "next week" } },
            { "type": "text", "text": " " },
            { "type": "date", "attrs": { "timestamp": "-9223372036854775808" } }
        ]));
        assert_eq!(
            jira_document_text(&document),
            "2020-02-19 2020-02-19 [date] [date]"
        );
    }

    #[test]
    fn a_status_reads_as_its_label() {
        let document = paragraph(&json!([
            { "type": "text", "text": "Design: " },
            { "type": "status", "attrs": { "text": "In Progress", "color": "yellow", "localId": "a1" } },
            { "type": "text", "text": ", copy: " },
            { "type": "status", "attrs": { "color": "neutral" } }
        ]));
        assert_eq!(
            jira_document_text(&document),
            "Design: In Progress, copy: [status]"
        );
    }

    #[test]
    fn an_emoji_reads_as_itself_or_its_short_name() {
        let document = paragraph(&json!([
            { "type": "emoji", "attrs": { "shortName": ":grinning:", "text": "😀" } },
            { "type": "emoji", "attrs": { "shortName": ":party_parrot:", "id": "atlassian-parrot" } }
        ]));
        assert_eq!(jira_document_text(&document), "😀:party_parrot:");
    }

    #[test]
    fn an_attachment_is_marked_where_it_sat() {
        let document = json!({ "type": "doc", "version": 1, "content": [
            { "type": "mediaSingle", "content": [
                { "type": "media", "attrs": { "type": "file", "id": "f1", "collection": "c", "alt": "results mock-up" } }
            ] },
            { "type": "paragraph", "content": [
                { "type": "text", "text": "See " },
                { "type": "mediaInline", "attrs": { "type": "file", "id": "f2", "collection": "c" } }
            ] }
        ] });
        assert_eq!(
            jira_document_text(&document),
            "[attachment: results mock-up]\nSee [attachment]"
        );
    }

    /// A kind added to Jira after this was written still leaves a mark.
    #[test]
    fn a_node_of_an_unknown_kind_is_marked_rather_than_dropped() {
        let document = paragraph(&json!([
            { "type": "text", "text": "Before " },
            { "type": "inlineExtension", "attrs": { "extensionKey": "jira-macro" } },
            { "type": "text", "text": " after" }
        ]));
        assert_eq!(
            jira_document_text(&document),
            "Before [inlineExtension not shown] after"
        );
    }

    /// Empty structure carries nothing, so it must not be reported as missing.
    #[test]
    fn empty_structure_adds_no_placeholder() {
        let document = json!({ "type": "doc", "version": 1, "content": [
            { "type": "paragraph" },
            { "type": "rule" },
            { "type": "mediaSingle", "content": [
                { "type": "media", "attrs": { "type": "file", "id": "f1", "collection": "c" } },
                { "type": "caption" }
            ] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Only this." }] }
        ] });
        assert_eq!(jira_document_text(&document), "[attachment]\nOnly this.");
    }

    #[test]
    fn the_description_bound_still_holds_with_cards_in_it() {
        let card = json!({ "type": "inlineCard", "attrs": { "url": "https://example.atlassian.net/browse/ABC-102#icft=ABC-102" } });
        let document = paragraph(&json!(vec![card; 20_000]));
        let text = jira_document_text(&document);
        assert!(text.len() <= MAX_ISSUE_DESCRIPTION_BYTES);
        assert!(text.starts_with("ABC-102ABC-102"));
    }
}

/// Validates what an operator typed, without contacting anything.
///
/// The same transport rule the environment path enforces: HTTPS, or a loopback
/// host for a local test, and never credentials smuggled into the URL.
pub(crate) fn parse_credentials(
    base_url: &str,
    email: &str,
    api_token: &str,
) -> Result<JiraCredentials, String> {
    let base_url = Url::parse(base_url).map_err(|_| {
        "That Jira site is not a valid URL. It looks like https://yourcompany.atlassian.net"
            .to_owned()
    })?;
    let permitted_transport = base_url.scheme() == "https"
        || (base_url.scheme() == "http"
            && base_url
                .host_str()
                .is_some_and(|host| matches!(host, "127.0.0.1" | "::1" | "localhost")));
    if !permitted_transport {
        return Err("The Jira site must use https.".to_owned());
    }
    if base_url.username() != "" || base_url.password().is_some() {
        return Err("The Jira site must not contain a username or password.".to_owned());
    }
    Ok(JiraCredentials {
        base_url,
        email: email.into(),
        api_token: api_token.into(),
        connected_at: Some(unix_seconds()),
    })
}

/// Seconds since the epoch, saturating rather than panicking on a clock before
/// it — a Hive with a wrong clock should report a useless hint, not die.
fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The Atlassian account this host uses, kept on the host and nowhere else.
///
/// Stored beside the OAuth token, with the same private permissions, so an
/// operator who typed a token into Settings still has it after a restart.
#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct StoredJiraCredentials {
    pub(crate) base_url: String,
    pub(crate) email: String,
    pub(crate) api_token: String,
    /// `default` is what lets a file written before this field existed still
    /// load. A Hive does not get disconnected to gain an expiry hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) connected_at: Option<u64>,
}

/// Reads the account a previous session stored, if any.
pub(crate) fn read_stored_credentials(path: &std::path::Path) -> Option<JiraCredentials> {
    let bytes = std::fs::read(path).ok()?;
    let stored: StoredJiraCredentials = serde_json::from_slice(&bytes).ok()?;
    Some(JiraCredentials {
        base_url: Url::parse(&stored.base_url).ok()?,
        email: stored.email.into(),
        api_token: stored.api_token.into(),
        connected_at: stored.connected_at,
    })
}

/// Writes the account privately, or removes it. The token never goes anywhere
/// else — not into the database, not into a log, not back out of the API.
pub(crate) fn write_stored_credentials(
    path: &std::path::Path,
    credentials: Option<&JiraCredentials>,
) -> Result<(), String> {
    let Some(credentials) = credentials else {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("the Jira account could not be cleared: {error}")),
        }
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("the Jira account could not be saved: {error}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let stored = StoredJiraCredentials {
        base_url: credentials.base_url.to_string(),
        email: credentials.email.to_string(),
        api_token: credentials.api_token.to_string(),
        connected_at: credentials.connected_at,
    };
    let bytes = serde_json::to_vec(&stored)
        .map_err(|error| format!("the Jira account could not be prepared: {error}"))?;
    let temporary = path.with_extension("json.tmp");
    write_private_bytes(&temporary, &bytes)?;
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("the Jira account could not be saved: {error}"))
}

#[cfg(unix)]
fn write_private_bytes(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| format!("the Jira account could not be saved: {error}"))?;
    file.write_all(bytes)
        .map_err(|error| format!("the Jira account could not be saved: {error}"))
}

#[cfg(not(unix))]
fn write_private_bytes(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes)
        .map_err(|error| format!("the Jira account could not be saved: {error}"))
}

fn unavailable(token_connected_at: Option<u64>) -> JiraReadiness {
    JiraReadiness {
        configured: true,
        connection: JiraConnectionState::NetworkUnavailable,
        account_name: None,
        account_address: None,
        token_connected_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::Query, http::StatusCode as AxumStatus, routing::get};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The connect time survives a round trip to disk, and a file written
    /// before the field existed still loads.
    ///
    /// The second half is the one that matters operationally: a Hive connected
    /// last month must not be disconnected, nor silently reported as freshly
    /// connected, merely because Swarm learned to record a date. Unknown is a
    /// third state and it has to stay distinguishable from "just connected" —
    /// otherwise every pre-existing connection would claim a year of life it
    /// may not have.
    #[test]
    fn a_stored_connection_keeps_its_date_and_an_older_file_still_loads() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("secrets/jira-api-token.json");

        let credentials = parse_credentials(
            "https://example.atlassian.net",
            "person@example.test",
            "token-value",
        )
        .unwrap();
        let recorded = credentials
            .connected_at
            .expect("a freshly parsed credential records when it arrived");
        write_stored_credentials(&path, Some(&credentials)).unwrap();

        let read_back = read_stored_credentials(&path).expect("the stored account reloads");
        assert_eq!(
            read_back.connected_at,
            Some(recorded),
            "the date has to survive the restart, or the warning resets every time"
        );

        // A file from before the field existed. Not a hypothetical: every Hive
        // already connected has one of these.
        std::fs::write(
            &path,
            br#"{"base_url":"https://example.atlassian.net","email":"person@example.test","api_token":"token-value"}"#,
        )
        .unwrap();
        let legacy = read_stored_credentials(&path).expect("an older file must still load");
        assert_eq!(
            legacy.email.as_ref(),
            "person@example.test",
            "the connection keeps working"
        );
        assert_eq!(
            legacy.connected_at, None,
            "and reports its date as UNKNOWN rather than borrowing today's"
        );
    }

    async fn probe(project_status: AxumStatus, profile_status: AxumStatus) -> JiraReadiness {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route(
                "/rest/api/3/project/search",
                get(move || async move { (project_status, Json(json!({ "values": [] }))) }),
            )
            .route(
                "/rest/api/3/myself",
                get(move || async move {
                    (
                        profile_status,
                        Json(json!({ "accountId": "account-1", "displayName": "Bea" })),
                    )
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap()
        .readiness()
        .await
    }

    #[tokio::test]
    async fn connected_identity_reuses_login_email_only_after_successful_authentication() {
        let connected = probe(AxumStatus::OK, AxumStatus::OK).await;
        assert_eq!(connected.account_name.as_deref(), Some("Bea"));
        assert_eq!(
            connected.account_address.as_deref(),
            Some("operator@example.test")
        );
        let restricted = probe(AxumStatus::OK, AxumStatus::FORBIDDEN).await;
        assert!(restricted.account_name.is_none());
        assert_eq!(
            restricted.account_address.as_deref(),
            Some("operator@example.test")
        );
        let rejected = probe(AxumStatus::UNAUTHORIZED, AxumStatus::OK).await;
        assert!(rejected.account_address.is_none());
    }

    #[test]
    fn profile_email_is_optional_when_jira_privacy_hides_it() {
        let visible: JiraAccount = serde_json::from_value(json!({
            "accountId": "fictional", "displayName": "Bea", "emailAddress": "bea@example.test"
        }))
        .unwrap();
        assert_eq!(visible.email_address.as_deref(), Some("bea@example.test"));
        let hidden: JiraAccount = serde_json::from_value(json!({
            "accountId": "fictional", "displayName": "Bea"
        }))
        .unwrap();
        assert!(hidden.email_address.is_none());
    }

    #[tokio::test]
    async fn distinguishes_ready_credentials_and_permission_states() {
        assert_eq!(
            probe(AxumStatus::OK, AxumStatus::OK).await.connection,
            JiraConnectionState::Ready
        );
        assert_eq!(
            probe(AxumStatus::UNAUTHORIZED, AxumStatus::OK)
                .await
                .connection,
            JiraConnectionState::CredentialsInvalid
        );
        assert_eq!(
            probe(AxumStatus::FORBIDDEN, AxumStatus::OK)
                .await
                .connection,
            JiraConnectionState::PermissionDenied
        );
        assert_eq!(
            probe(AxumStatus::OK, AxumStatus::UNAUTHORIZED)
                .await
                .connection,
            JiraConnectionState::Ready
        );
    }

    #[tokio::test]
    async fn rejects_insecure_remote_and_embedded_credentials() {
        assert!(JiraReadinessProbe::configured("http://jira.example.test", "a", "b").is_err());
        assert!(JiraReadinessProbe::configured("https://a:b@jira.example.test", "a", "b").is_err());
    }

    #[tokio::test]
    async fn applies_only_an_available_mapped_issue_transition() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let writes = Arc::new(AtomicUsize::new(0));
        let written = writes.clone();
        let app = Router::new().route(
            "/rest/api/3/issue/WEB-42/transitions",
            get(|| async {
                Json(json!({ "transitions": [
                    { "id": "21", "to": { "id": "2", "name": "In Progress" } },
                    { "id": "31", "to": { "id": "3", "name": "Done" } }
                ] }))
            })
            .post(move |Json(body): Json<serde_json::Value>| {
                let written = written.clone();
                async move {
                    assert_eq!(body["transition"]["id"], "21");
                    written.fetch_add(1, Ordering::SeqCst);
                    AxumStatus::NO_CONTENT
                }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let probe = JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap();

        let result = probe
            .transition_issue("WEB-42", &["2".to_owned()])
            .await
            .unwrap();
        assert_eq!(result.status_id, "2");
        assert_eq!(result.status_name, "In Progress");
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert_eq!(
            probe.transition_issue("WEB-42", &["99".to_owned()]).await,
            Err(JiraAdapterError::TransitionUnavailable)
        );
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }

    async fn configured_catalog() -> JiraReadinessProbe {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route(
                "/rest/api/3/project/search",
                get(|| async {
                    Json(json!({
                        "isLast": true,
                        "total": 2,
                        "values": [
                            { "id": "10001", "key": "WEB", "name": "Website Services" },
                            { "id": "10002", "key": "OPS", "name": "Operations" }
                        ]
                    }))
                }),
            )
            .route(
                "/rest/api/3/project/WEB/statuses",
                get(|| async {
                    Json(json!([{
                        "statuses": [
                            { "id": "1", "name": "To Do", "statusCategory": { "key": "new" } },
                            { "id": "3", "name": "In Progress", "statusCategory": { "key": "indeterminate" } },
                            { "id": "5", "name": "Done", "statusCategory": { "key": "done" } }
                        ]
                    }, {
                        "statuses": [
                            { "id": "3", "name": "In Progress", "statusCategory": { "key": "indeterminate" } }
                        ]
                    }]))
                }),
            )
            .route(
                "/rest/api/3/search/jql",
                get(|Query(query): Query<HashMap<String, String>>| async move {
                    assert!(query.get("fields").is_some_and(|fields| {
                        fields.split(',').any(|field| field == "reporter")
                    }));
                    Json(json!({
                        "isLast": true,
                        "issues": [{
                            "id": "20001",
                            "key": "WEB-42",
                            "fields": {
                                "summary": "Polish the launch page",
                                "description": {
                                    "type": "doc",
                                    "version": 1,
                                    "content": [{
                                        "type": "paragraph",
                                        "content": [
                                            { "type": "text", "text": "Verify desktop" },
                                            { "type": "hardBreak" },
                                            { "type": "text", "text": "and mobile." }
                                        ]
                                    }]
                                },
                                "status": { "id": "3", "name": "In Progress" },
                                "assignee": { "accountId": "account-1", "displayName": "Bea" },
                                "reporter": { "accountId": "account-7", "displayName": "Cal" },
                                "updated": "2026-08-13T13:00:00.000+0000",
                                "priority": { "id": "2", "name": "High" }
                            }
                        }]
                    }))
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap()
    }

    #[tokio::test]
    async fn discovers_visible_projects_and_deduplicated_project_statuses() {
        let adapter = configured_catalog().await;
        let projects = adapter.projects(Some("web")).await.unwrap();
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].key, "WEB");
        let statuses = adapter.project_statuses("WEB").await.unwrap();
        assert_eq!(statuses.len(), 3);
        assert_eq!(statuses[0].recommended_task_state, TaskState::Ready);
        assert_eq!(statuses[1].recommended_task_state, TaskState::Active);
        assert_eq!(statuses[2].recommended_task_state, TaskState::Completed);
        let issues = adapter.issues("10001").await.unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].key, "WEB-42");
        assert_eq!(issues[0].description, "Verify desktop\nand mobile.");
        assert_eq!(issues[0].assignee_name.as_deref(), Some("Bea"));
        assert_eq!(issues[0].reporter_name.as_deref(), Some("Cal"));
        // ⚠️ OVER THE WIRE, not through the mapping function. The mapping tests
        // above call task_priority_from_jira directly, so every one of them
        // would still pass if the serde field were misnamed and `priority`
        // silently deserialised to None on every issue forever. This is the
        // assertion that catches that, and it is the only one that can.
        assert_eq!(issues[0].priority, TaskPriority::High);
    }

    #[test]
    fn every_lifecycle_state_is_reachable_from_the_offered_defaults() {
        // Jira has three status categories, so a recommendation drawn from the
        // category alone can only offer three of the six lifecycle states. A
        // binding built by accepting those defaults cannot express blocked or
        // review, which is how project 10009 ended up untransitionable to
        // either. These are the real status names from that project.
        assert_eq!(
            recommended_state("indeterminate", "In Review"),
            TaskState::Review
        );
        assert_eq!(
            recommended_state("indeterminate", "Proofing"),
            TaskState::Review
        );
        assert_eq!(recommended_state("new", "Waiting On"), TaskState::Blocked);
        assert_eq!(recommended_state("new", "Blocked"), TaskState::Blocked);

        // The category still decides everything the name does not claim.
        assert_eq!(recommended_state("new", "To Do"), TaskState::Ready);
        // A backlog is not Ready: Ready says somebody may pick this up now,
        // and a backlog says nobody has decided. To Do keeps its category,
        // because deciding to do something is exactly what it records.
        assert_eq!(recommended_state("new", "Backlog"), TaskState::Draft);
        assert_eq!(recommended_state("new", "Icebox"), TaskState::Draft);
        assert_eq!(
            recommended_state("indeterminate", "In Progress"),
            TaskState::Active
        );
        assert_eq!(recommended_state("done", "Done"), TaskState::Completed);
        // A done status keeps its category even when its name suggests review:
        // finished work is not waiting on anyone. Written the other way round
        // first, which is how the ordering flaw was found.
        assert_eq!(recommended_state("done", "Approved"), TaskState::Completed);
        assert_eq!(recommended_state("done", "Reviewed"), TaskState::Completed);
    }

    #[tokio::test]
    async fn fetches_bounded_issue_detail_and_validated_image_attachment() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route(
                "/rest/api/3/issue/WEB-42",
                get(|Query(query): Query<HashMap<String, String>>| async move {
                    assert!(query.get("fields").is_some_and(|fields| fields.contains("attachment")));
                    Json(json!({
                        "id": "20001",
                        "key": "WEB-42",
                        "fields": {
                            "summary": "Show the evidence",
                            "description": { "type": "doc", "version": 1, "content": [{
                                "type": "paragraph", "content": [{ "type": "text", "text": "Full Jira detail" }]
                            }] },
                            "status": { "id": "1", "name": "To Do" },
                            "assignee": null,
                            "updated": "2026-08-16T13:00:00.000+0000",
                            "attachment": [{
                                "id": "attachment-1", "filename": "evidence.png", "mimeType": "image/png", "size": 12
                            }]
                        }
                    }))
                }),
            )
            .route(
                "/rest/api/3/attachment/content/attachment-1",
                get(|Query(query): Query<HashMap<String, String>>| async move {
                    assert_eq!(query.get("redirect").map(String::as_str), Some("false"));
                    (
                        [(reqwest::header::CONTENT_TYPE.as_str(), "image/png")],
                        b"\x89PNG\r\n\x1a\nbody".to_vec(),
                    )
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let adapter = JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap();

        let detail = adapter.issue_detail("WEB-42").await.unwrap();
        assert_eq!(detail.description, "Full Jira detail");
        assert_eq!(detail.attachments.len(), 1);
        assert!(detail.attachments[0].is_image);
        let image = adapter.attachment("WEB-42", "attachment-1").await.unwrap();
        assert_eq!(image.media_type, "image/png");
        assert!(image.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            adapter.attachment("WEB-42", "not-linked").await,
            Err(JiraAdapterError::PermissionDenied)
        );
    }

    #[tokio::test]
    async fn hive_intake_requests_only_unassigned_open_work() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/rest/api/3/search/jql",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                let jql = query.get("jql").map(String::as_str).unwrap_or_default();
                assert!(jql.contains("project = 10001"));
                assert!(jql.contains("assignee IS EMPTY"));
                assert!(!jql.contains("currentUser()"));
                assert!(jql.contains("statusCategory != Done"));
                Json(json!({ "isLast": true, "issues": [] }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let adapter = JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap();

        assert!(
            adapter
                .hive_intake_issues("10001")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn assigned_sync_requests_only_current_users_open_work() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/rest/api/3/search/jql",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                let jql = query.get("jql").map(String::as_str).unwrap_or_default();
                assert!(jql.contains("project = 10001"));
                assert!(jql.contains("assignee = currentUser()"));
                assert!(!jql.contains("assignee IS EMPTY"));
                assert!(jql.contains("statusCategory != Done"));
                Json(json!({ "isLast": true, "issues": [] }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let adapter = JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap();

        assert!(
            adapter
                .assigned_open_issues("10001")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn linked_sync_requests_exact_issues_without_excluding_done() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/rest/api/3/search/jql",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                let jql = query.get("jql").map(String::as_str).unwrap_or_default();
                assert!(jql.contains("id in (\"20001\", \"20002\")"));
                assert!(!jql.contains("statusCategory != Done"));
                Json(json!({ "isLast": true, "issues": [] }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let adapter = JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap();

        assert!(
            adapter
                .linked_issues(&["20001".to_owned(), "20002".to_owned()])
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn assigns_an_issue_to_the_explicit_connected_account() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let writes = Arc::new(AtomicUsize::new(0));
        let written = writes.clone();
        let app = Router::new()
            .route(
                "/rest/api/3/myself",
                get(|| async { Json(json!({ "accountId": "account-1", "displayName": "Bea" })) }),
            )
            .route(
                "/rest/api/3/issue/WEB-42/assignee",
                axum::routing::put(move |Json(body): Json<serde_json::Value>| {
                    let written = written.clone();
                    async move {
                        assert_eq!(body["accountId"], "account-1");
                        written.fetch_add(1, Ordering::SeqCst);
                        AxumStatus::NO_CONTENT
                    }
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let adapter = JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap();

        let account = adapter.current_account().await.unwrap();
        assert_eq!(account.account_id, "account-1");
        adapter
            .assign_issue("WEB-42", &account.account_id)
            .await
            .unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn reads_and_writes_bounded_rich_text_comments() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let writes = Arc::new(AtomicUsize::new(0));
        let written = writes.clone();
        let app = Router::new().route(
            "/rest/api/3/issue/WEB-42/comment",
            get(|| async {
                Json(json!({
                    "comments": [{
                        "id": "comment-1",
                        "author": { "accountId": "account-1", "displayName": "Bea" },
                        "body": { "type": "doc", "version": 1, "content": [{
                            "type": "paragraph",
                            "content": [{ "type": "text", "text": "Ready for review" }]
                        }]},
                        "created": "2026-08-13T12:00:00.000+0000",
                        "updated": "2026-08-13T12:00:00.000+0000"
                    }]
                }))
            })
            .post(move |Json(body): Json<serde_json::Value>| {
                let written = written.clone();
                async move {
                    assert_eq!(
                        body["body"]["content"][0]["content"][0]["text"],
                        "Shipped cleanly"
                    );
                    written.fetch_add(1, Ordering::SeqCst);
                    AxumStatus::CREATED
                }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let adapter = JiraReadinessProbe::configured(
            &format!("http://{address}"),
            "operator@example.test",
            "token",
        )
        .unwrap();

        let comments = adapter.comments("WEB-42").await.unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].author_name, "Bea");
        assert_eq!(comments[0].body, "Ready for review");
        adapter
            .add_comment("WEB-42", "Shipped cleanly", false)
            .await
            .unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }
}
