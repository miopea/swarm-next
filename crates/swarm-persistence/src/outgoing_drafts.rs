//! Email and Jira posts a worker drafts when the operator asks, and what Queen
//! would send a switchboard agent, for the operator to send from Needs you
//! (ADR 0336, ADR 0342).
//!
//! A worker never sends. It records what would go out and to whom; the
//! operator edits it and presses. The press moves the draft to `sending`
//! before anything leaves this Hive, and only a draft still at the revision
//! the operator saw can be pressed, so no draft goes out twice by accident.
//! A send whose result is unknown stays on its card and says so.

use rusqlite::{OptionalExtension as _, Transaction, params};
use serde::{Deserialize, Serialize};
use swarm_domain::{ControlRoomEventKind, TaskId, WorkerId};

use crate::attention::NeedsYouSubject;
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

const MAX_BODY_BYTES: usize = 10_000;
const MAX_LINE_BYTES: usize = 255;
const MAX_RECIPIENTS: usize = 20;
/// More than this waiting is a worker drafting on its own, not on request.
const MAX_WAITING: i64 = 50;
/// How long a finished draft keeps its words.
const KEEP_FINISHED_SECONDS: i64 = 30 * 24 * 60 * 60;

/// What would go out.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutgoingContent {
    Email {
        to: Vec<String>,
        #[serde(default)]
        cc: Vec<String>,
        subject: String,
        body: String,
    },
    /// Answers the newest email of a task that came in by email.
    EmailReply { task_id: TaskId, body: String },
    JiraComment {
        issue_key: String,
        body: String,
        /// A note the person who raised the ticket does not see (ADR 0361).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        staff_only: bool,
    },
    JiraIssue {
        project_key: String,
        issue_type: String,
        summary: String,
        body: String,
        /// Nobody when left out, as every draft before this field was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        assignee: Option<OutgoingAssignee>,
    },
    /// Asks an agent on the switchboard for work (ADR 0342).
    SwitchboardTask {
        to: String,
        body: String,
        /// The task here it is for, which its replies go on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<TaskId>,
    },
    /// Says something to an agent or person there, about no task.
    SwitchboardMessage { to: String, body: String },
}

/// Who a new ticket is assigned to: Jira's own id, and the name the card shows.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutgoingAssignee {
    pub account_id: String,
    pub name: String,
}

impl OutgoingContent {
    const fn kind(&self) -> &'static str {
        match self {
            Self::Email { .. } => "email",
            Self::EmailReply { .. } => "email_reply",
            Self::JiraComment { .. } => "jira_comment",
            Self::JiraIssue { .. } => "jira_issue",
            Self::SwitchboardTask { .. } => "switchboard_task",
            Self::SwitchboardMessage { .. } => "switchboard_message",
        }
    }

    #[must_use]
    pub const fn is_email(&self) -> bool {
        matches!(self, Self::Email { .. } | Self::EmailReply { .. })
    }

    /// Trims every part and refuses what could not be sent.
    fn checked(self) -> Result<Self, TaskStoreError> {
        Ok(match self {
            Self::Email {
                to,
                cc,
                subject,
                body,
            } => {
                let to = addresses(to)?;
                if to.is_empty() {
                    return Err(invalid("an email needs at least one address in \"to\""));
                }
                Self::Email {
                    to,
                    cc: addresses(cc)?,
                    subject: line(&subject, "the subject")?,
                    body: text(&body)?,
                }
            }
            Self::EmailReply { task_id, body } => Self::EmailReply {
                task_id,
                body: text(&body)?,
            },
            Self::JiraComment {
                issue_key,
                body,
                staff_only,
            } => {
                let key = issue_key.trim().to_uppercase();
                let known = key.split_once('-').is_some_and(|(project, number)| {
                    is_project_key(project)
                        && !number.is_empty()
                        && number.len() <= 12
                        && number.bytes().all(|byte| byte.is_ascii_digit())
                });
                if !known {
                    return Err(invalid("the ticket must be a Jira key such as HELP-204"));
                }
                Self::JiraComment {
                    issue_key: key,
                    body: text(&body)?,
                    staff_only,
                }
            }
            Self::JiraIssue {
                project_key,
                issue_type,
                summary,
                body,
                assignee,
            } => {
                let project_key = project_key.trim().to_uppercase();
                if !is_project_key(&project_key) {
                    return Err(invalid(
                        "the project must be a Jira project key such as HELP",
                    ));
                }
                Self::JiraIssue {
                    project_key,
                    issue_type: line(&issue_type, "the issue type")?,
                    summary: line(&summary, "the title")?,
                    body: text(&body)?,
                    assignee: assignee
                        .map(|person| {
                            Ok::<_, TaskStoreError>(OutgoingAssignee {
                                account_id: line(&person.account_id, "the assignee's id")?,
                                name: line(&person.name, "the assignee's name")?,
                            })
                        })
                        .transpose()?,
                }
            }
            Self::SwitchboardTask { to, body, task_id } => Self::SwitchboardTask {
                to: member(&to)?,
                body: text(&body)?,
                task_id,
            },
            Self::SwitchboardMessage { to, body } => Self::SwitchboardMessage {
                to: member(&to)?,
                body: text(&body)?,
            },
        })
    }
}

fn invalid(why: &str) -> TaskStoreError {
    TaskStoreError::InvalidOutgoingDraft(why.to_owned())
}

fn is_project_key(value: &str) -> bool {
    value.len() <= 64
        && value.starts_with(|first: char| first.is_ascii_uppercase())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn text(value: &str) -> Result<String, TaskStoreError> {
    let value = value.trim();
    if value.is_empty() || value.len() > MAX_BODY_BYTES || value.contains('\0') {
        return Err(invalid("the text must be 1 to 10,000 bytes"));
    }
    Ok(value.to_owned())
}

fn line(value: &str, what: &str) -> Result<String, TaskStoreError> {
    let value = value.trim();
    if value.is_empty() || value.len() > MAX_LINE_BYTES || value.chars().any(char::is_control) {
        return Err(invalid(&format!(
            "{what} must be one line of 1 to 255 bytes"
        )));
    }
    Ok(value.to_owned())
}

/// One name on the switchboard, as its directory gives it. The label a message
/// from there carries, `agent:name`, is taken as the name.
fn member(value: &str) -> Result<String, TaskStoreError> {
    let value = value.trim();
    let name = value
        .strip_prefix("agent:")
        .or_else(|| value.strip_prefix("person:"))
        .unwrap_or(value);
    let name = line(name, "the name on the switchboard")?;
    if name.contains(|character: char| character.is_whitespace() || ",;:".contains(character)) {
        return Err(invalid("\"to\" takes one name from the switchboard"));
    }
    Ok(name)
}

/// Plain addresses only. A name beside one, or two in one entry, is refused,
/// so what the card shows is exactly who gets it.
fn addresses(values: Vec<String>) -> Result<Vec<String>, TaskStoreError> {
    if values.len() > MAX_RECIPIENTS {
        return Err(invalid("an email takes at most 20 addresses in each list"));
    }
    let mut kept: Vec<String> = Vec::with_capacity(values.len());
    for value in values {
        let value = value.trim();
        let usable = value.len() <= 254
            && value.split_once('@').is_some_and(|(name, domain)| {
                !name.is_empty()
                    && domain.contains('.')
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
                    && !domain.contains('@')
            })
            && !value.chars().any(|character| {
                character.is_whitespace()
                    || character.is_control()
                    || "<>,;:\"()[]\\".contains(character)
            });
        if !usable {
            return Err(invalid(&format!(
                "\"{}\" is not a plain email address",
                value.chars().take(80).collect::<String>()
            )));
        }
        if !kept.iter().any(|seen| seen.eq_ignore_ascii_case(value)) {
            kept.push(value.to_owned());
        }
    }
    Ok(kept)
}

/// The email a reply answers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct OutgoingThread {
    #[serde(skip)]
    pub integration_id: String,
    #[serde(skip)]
    pub message_id: String,
    #[serde(skip)]
    pub internet_message_id: Option<String>,
    pub sender_name: String,
    pub sender_address: String,
    pub received_at: i64,
    pub task_title: String,
}

/// A draft on its card in Needs you.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct OutgoingDraft {
    pub id: String,
    pub worker_name: Option<String>,
    pub content: OutgoingContent,
    /// Set for a reply only.
    pub thread: Option<OutgoingThread>,
    /// The title of the task here that a switchboard task is for.
    pub for_task: Option<String>,
    /// `waiting`, `sending`, `refused` or `uncertain`.
    pub state: String,
    pub error: Option<String>,
    /// Goes up with every change; a press names the one it was shown.
    pub revision: i64,
    pub drafted_at: i64,
}

/// What became of one draft, for the worker that wrote it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutgoingRecord {
    pub id: String,
    /// As it stands: the operator's edit, once they pressed.
    pub content: OutgoingContent,
    /// `waiting`, `sending`, `refused`, `uncertain`, `sent`, `saved` or `dropped`.
    pub state: String,
    pub error: Option<String>,
    /// The ticket Jira answered with. Absent on one sent before this was kept.
    pub ticket_key: Option<String>,
    pub drafted_at: i64,
    pub finished_at: Option<i64>,
}

/// What came of a press.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutgoingOutcome<'a> {
    Sent,
    /// Sent to Jira, on this ticket.
    Posted(&'a str),
    /// Kept in Outlook's Drafts folder for the operator to send there.
    SavedAsDraft,
    /// It did not go out, and why.
    Refused(&'a str),
    /// It may have gone out, and what is known.
    Uncertain(&'a str),
}

pub(crate) fn migrate_outgoing_drafts(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS outgoing_drafts (
             id TEXT PRIMARY KEY CHECK (length(id) = 36),
             kind TEXT NOT NULL
                 CHECK (kind IN ('email', 'email_reply', 'jira_comment', 'jira_issue')),
             content TEXT NOT NULL CHECK (json_valid(content)),
             -- The email a reply answers. Its thread is fixed when it is drafted.
             source_id TEXT REFERENCES email_message_links(id) ON DELETE CASCADE,
             drafted_by TEXT NOT NULL,
             drafted_at INTEGER NOT NULL,
             state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN
                 ('waiting', 'sending', 'refused', 'uncertain', 'sent', 'saved', 'dropped')),
             error TEXT,
             revision INTEGER NOT NULL DEFAULT 1,
             finished_at INTEGER,
             CHECK ((kind = 'email_reply') = (source_id IS NOT NULL))
         );
         CREATE INDEX IF NOT EXISTS outgoing_drafts_by_state
             ON outgoing_drafts(state, drafted_at);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Lets a draft be for the switchboard. `SQLite` cannot change a CHECK in
/// place, so the table is rebuilt with every row kept. Nothing refers to it.
pub(crate) fn migrate_switchboard_drafts(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    let done: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table'
             AND name = 'outgoing_drafts' AND sql LIKE '%switchboard_task%')",
        [],
        |row| row.get(0),
    )?;
    if !done {
        transaction.execute_batch(
            "ALTER TABLE outgoing_drafts RENAME TO outgoing_drafts_v285;
             CREATE TABLE outgoing_drafts (
                 id TEXT PRIMARY KEY CHECK (length(id) = 36),
                 kind TEXT NOT NULL
                     CHECK (kind IN ('email', 'email_reply', 'jira_comment', 'jira_issue',
                                     'switchboard_task', 'switchboard_message')),
                 content TEXT NOT NULL CHECK (json_valid(content)),
                 -- The email a reply answers. Its thread is fixed when it is drafted.
                 source_id TEXT REFERENCES email_message_links(id) ON DELETE CASCADE,
                 drafted_by TEXT NOT NULL,
                 drafted_at INTEGER NOT NULL,
                 state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN
                     ('waiting', 'sending', 'refused', 'uncertain', 'sent', 'saved', 'dropped')),
                 error TEXT,
                 revision INTEGER NOT NULL DEFAULT 1,
                 finished_at INTEGER,
                 ticket_key TEXT,
                 CHECK ((kind = 'email_reply') = (source_id IS NOT NULL))
             );
             INSERT INTO outgoing_drafts (
                 id, kind, content, source_id, drafted_by, drafted_at, state, error, revision,
                 finished_at, ticket_key
             ) SELECT id, kind, content, source_id, drafted_by, drafted_at, state, error,
                      revision, finished_at, ticket_key
               FROM outgoing_drafts_v285;
             DROP TABLE outgoing_drafts_v285;
             CREATE INDEX outgoing_drafts_by_state ON outgoing_drafts(state, drafted_at);",
        )?;
    }
    transaction.pragma_update(None, "user_version", version)
}

const OWED: &str = "('waiting', 'sending', 'refused', 'uncertain')";

/// One Needs you item each. Pushed under kinds that already exist, as a
/// drafted Jira reply is: a kind of its own would rebuild the table of pushes.
pub(crate) fn needs_you(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let mut statement = transaction.prepare(&format!(
        "SELECT id, kind LIKE 'email%', drafted_at FROM outgoing_drafts WHERE state IN {OWED}"
    ))?;
    let rows = statement.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok(NeedsYouSubject {
            kind: if row.get(1)? {
                "email_reply"
            } else {
                "jira_resolution"
            },
            subject_key: format!("outgoing:{id}"),
            created_at: row.get(2)?,
            urgency: "normal".to_owned(),
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn read_drafts(
    connection: &rusqlite::Connection,
    only: Option<&str>,
) -> Result<Vec<OutgoingDraft>, TaskStoreError> {
    let mut statement = connection.prepare(&format!(
        "SELECT draft.id, worker.name, draft.content, draft.state, draft.error, draft.revision,
                draft.drafted_at, source.integration_id, source.message_id,
                source.internet_message_id, source.sender_name, source.sender_address,
                source.received_at, task.title,
                (SELECT title FROM tasks WHERE draft.kind = 'switchboard_task'
                     AND id = json_extract(draft.content, '$.task_id'))
         FROM outgoing_drafts draft
         LEFT JOIN worker_profiles worker ON worker.id = draft.drafted_by
         LEFT JOIN email_message_links source ON source.id = draft.source_id
         LEFT JOIN tasks task ON task.id = source.task_id
         WHERE draft.state IN {OWED} AND (?1 IS NULL OR draft.id = ?1)
         ORDER BY draft.drafted_at, draft.id"
    ))?;
    let rows = statement
        .query_map([only], |row| {
            let thread = match row.get::<_, Option<String>>(7)? {
                Some(integration_id) => Some(OutgoingThread {
                    integration_id,
                    message_id: row.get(8)?,
                    internet_message_id: row.get(9)?,
                    sender_name: row.get(10)?,
                    sender_address: row.get(11)?,
                    received_at: row.get(12)?,
                    task_title: row.get(13)?,
                }),
                None => None,
            };
            Ok((
                row.get::<_, String>(2)?,
                OutgoingDraft {
                    id: row.get(0)?,
                    worker_name: row.get(1)?,
                    // Read below: a content column that is not ours is an
                    // integrity failure, not a database error.
                    content: OutgoingContent::JiraComment {
                        issue_key: String::new(),
                        body: String::new(),
                        staff_only: false,
                    },
                    thread,
                    for_task: row.get(14)?,
                    state: row.get(3)?,
                    error: row.get(4)?,
                    revision: row.get(5)?,
                    drafted_at: row.get(6)?,
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(content, draft)| {
            Ok(OutgoingDraft {
                content: decode(&content)?,
                ..draft
            })
        })
        .collect()
}

fn decode(content: &str) -> Result<OutgoingContent, TaskStoreError> {
    serde_json::from_str(content)
        .map_err(|_| TaskStoreError::IntegrityFailure("an outgoing draft cannot be read".into()))
}

fn encode(content: &OutgoingContent) -> Result<String, TaskStoreError> {
    serde_json::to_string(content)
        .map_err(|_| TaskStoreError::IntegrityFailure("an outgoing draft cannot be kept".into()))
}

impl TaskStore {
    /// Records what a worker drafted, or replaces a draft nobody has pressed
    /// yet: its own, or another worker's when the operator asks this one
    /// (ADR 0348). A switchboard draft is changed by its author only, because
    /// what may go there is checked against who wrote it. Returns the id.
    ///
    /// # Errors
    /// `InvalidOutgoingDraft` with what is wrong; `TaskHasNoEmailThread` for a
    /// reply on a task with no email; `OutgoingDraftNotWaiting` when `replaces`
    /// is not a waiting draft this worker may change; a persistence error.
    pub fn draft_outgoing(
        &self,
        worker_id: WorkerId,
        content: OutgoingContent,
        replaces: Option<&str>,
        now: i64,
    ) -> Result<String, TaskStoreError> {
        let content = content.checked()?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        transaction.execute(
            "DELETE FROM outgoing_drafts WHERE finished_at < ?1",
            [now - KEEP_FINISHED_SECONDS],
        )?;
        let source = match &content {
            OutgoingContent::EmailReply { task_id, .. } => Some(
                transaction
                    .query_row(
                        "SELECT link.id FROM email_message_links link
                         JOIN tasks task ON task.id = link.task_id
                         WHERE link.task_id = ?1 AND task.removed_at IS NULL
                         ORDER BY link.received_at DESC, link.id DESC LIMIT 1",
                        [task_id.to_string()],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                    .ok_or(TaskStoreError::TaskHasNoEmailThread)?,
            ),
            _ => None,
        };
        let id = if let Some(id) = replaces {
            let changed = transaction.execute(
                "UPDATE outgoing_drafts
                 SET kind = ?3, content = ?4, source_id = ?5, drafted_by = ?2,
                     -- Always later, so an open card shows the new words.
                     drafted_at = MAX(?6, drafted_at + 1),
                     state = 'waiting', error = NULL, revision = revision + 1
                 WHERE id = ?1 AND state IN ('waiting', 'refused')
                   AND (drafted_by = ?2 OR kind NOT LIKE 'switchboard%')",
                params![
                    id,
                    worker_id.to_string(),
                    content.kind(),
                    encode(&content)?,
                    source,
                    now
                ],
            )?;
            if changed == 0 {
                return Err(TaskStoreError::OutgoingDraftNotWaiting);
            }
            id.to_owned()
        } else {
            let waiting: i64 = transaction.query_row(
                &format!("SELECT COUNT(*) FROM outgoing_drafts WHERE state IN {OWED}"),
                [],
                |row| row.get(0),
            )?;
            if waiting >= MAX_WAITING {
                return Err(invalid(
                    "50 drafts already wait for the operator; they send or drop some first",
                ));
            }
            let id = uuid::Uuid::now_v7().to_string();
            transaction.execute(
                "INSERT INTO outgoing_drafts (id, kind, content, source_id, drafted_by, drafted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    content.kind(),
                    encode(&content)?,
                    source,
                    worker_id.to_string(),
                    now
                ],
            )?;
            id
        };
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(id)
    }

    /// Drafts on their cards, oldest first: the rows the Needs you count reads.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn outgoing_drafts_awaiting(&self) -> Result<Vec<OutgoingDraft>, TaskStoreError> {
        read_drafts(&*self.connection()?, None)
    }

    /// A worker's own drafts and what became of each, newest first. A finished
    /// one is here for as long as its row is kept.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn outgoing_drafts_by(
        &self,
        worker_id: WorkerId,
        limit: usize,
    ) -> Result<Vec<OutgoingRecord>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT content, id, state, error, ticket_key, drafted_at, finished_at
             FROM outgoing_drafts WHERE drafted_by = ?1
             ORDER BY drafted_at DESC, id DESC LIMIT ?2",
        )?;
        let mut rows = statement.query(params![
            worker_id.to_string(),
            i64::try_from(limit).unwrap_or(i64::MAX)
        ])?;
        let mut records = Vec::new();
        while let Some(row) = rows.next()? {
            records.push(OutgoingRecord {
                content: decode(&row.get::<_, String>(0)?)?,
                id: row.get(1)?,
                state: row.get(2)?,
                error: row.get(3)?,
                ticket_key: row.get(4)?,
                drafted_at: row.get(5)?,
                finished_at: row.get(6)?,
            });
        }
        Ok(records)
    }

    /// The operator's press: keeps their edit and marks the draft as going
    /// out, before anything does. A reply keeps the thread it was drafted for.
    ///
    /// # Errors
    /// `OutgoingDraftNotWaiting` when it is going out, finished, or changed
    /// since `revision` was shown; `InvalidOutgoingDraft`; a persistence error.
    pub fn press_outgoing_draft(
        &self,
        id: &str,
        revision: i64,
        edited: OutgoingContent,
    ) -> Result<OutgoingDraft, TaskStoreError> {
        let edited = edited.checked()?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let drafted = read_drafts(&transaction, Some(id))?
            .pop()
            .ok_or(TaskStoreError::OutgoingDraftNotWaiting)?;
        let same = match (&drafted.content, &edited) {
            (
                OutgoingContent::EmailReply { task_id: was, .. },
                OutgoingContent::EmailReply { task_id: is, .. },
            ) => was == is,
            (
                OutgoingContent::SwitchboardTask { task_id: was, .. },
                OutgoingContent::SwitchboardTask { task_id: is, .. },
            ) => was == is,
            (was, is) => was.kind() == is.kind(),
        };
        if !same {
            return Err(invalid(
                "an edit cannot change what kind of draft this is, or the task it is for",
            ));
        }
        let pressed = transaction.execute(
            "UPDATE outgoing_drafts
             SET content = ?3, state = 'sending', error = NULL, revision = revision + 1
             WHERE id = ?1 AND revision = ?2 AND state IN ('waiting', 'refused', 'uncertain')",
            params![id, revision, encode(&edited)?],
        )?;
        if pressed == 0 {
            return Err(TaskStoreError::OutgoingDraftNotWaiting);
        }
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(OutgoingDraft {
            content: edited,
            state: "sending".to_owned(),
            error: None,
            revision: revision + 1,
            ..drafted
        })
    }

    /// Records what came of a press.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn finish_outgoing_draft(
        &self,
        id: &str,
        outcome: OutgoingOutcome<'_>,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let (state, error, ticket) = match outcome {
            OutgoingOutcome::Sent => ("sent", None, None),
            OutgoingOutcome::Posted(key) => ("sent", None, Some(key)),
            OutgoingOutcome::SavedAsDraft => ("saved", None, None),
            OutgoingOutcome::Refused(why) => ("refused", Some(why), None),
            OutgoingOutcome::Uncertain(why) => ("uncertain", Some(why), None),
        };
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let sent_reply: Option<(String, Option<String>)> = transaction
            .query_row(
                "SELECT source.task_id, worker.name FROM outgoing_drafts draft
                 JOIN email_message_links source ON source.id = draft.source_id
                 LEFT JOIN worker_profiles worker ON worker.id = draft.drafted_by
                 WHERE draft.id = ?1 AND draft.state = 'sending' AND ?2 IS NULL",
                params![id, error],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        transaction.execute(
            "UPDATE outgoing_drafts
             SET state = ?2, error = ?3, revision = revision + 1,
                 finished_at = CASE WHEN ?3 IS NULL THEN ?4 END, ticket_key = ?5
             WHERE id = ?1 AND state = 'sending'",
            params![id, state, error, now, ticket],
        )?;
        // A reply is part of its task's story; the others have no task.
        if let Some((task_id, worker)) = sent_reply {
            let did = if state == "sent" {
                "sent"
            } else {
                "saved in Outlook as a draft"
            };
            transaction.execute(
                "INSERT INTO task_activity (task_id, kind, note, actor_kind)
                 VALUES (?1, 'details_updated', ?2, 'operator')",
                params![
                    task_id,
                    format!(
                        "The operator {did} the email reply {} drafted when asked.",
                        worker.as_deref().unwrap_or("a worker")
                    )
                ],
            )?;
        }
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(())
    }

    /// The operator chose not to send it. False when there is nothing to drop:
    /// no such draft, or it is going out.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn drop_outgoing_draft(&self, id: &str, now: i64) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let dropped = transaction.execute(
            "UPDATE outgoing_drafts SET state = 'dropped', error = NULL, finished_at = ?2,
                    revision = revision + 1
             WHERE id = ?1 AND state IN ('waiting', 'refused', 'uncertain')",
            params![id, now],
        )?;
        if dropped == 1 {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(dropped == 1)
    }

    /// A send this Hive stopped in the middle of may have gone out.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn recover_outgoing_drafts(&self) -> Result<usize, TaskStoreError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "UPDATE outgoing_drafts SET state = 'uncertain', revision = revision + 1,
                    error = 'Swarm stopped while sending this'
             WHERE state = 'sending'",
            [],
        )?)
    }
}

#[cfg(test)]
#[path = "outgoing_drafts_tests.rs"]
mod tests;
