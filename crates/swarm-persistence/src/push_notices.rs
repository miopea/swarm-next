//! What a notification says, and which answers it may carry (ADR 0360).
//!
//! Read when a notification is sent, not when it is queued, so a retry says
//! what is true then. Never a command, its script, evidence or a secret: those
//! stay on the card.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};
use swarm_domain::{DecisionQuestion, DecisionRequestId};

use crate::{
    TaskStore, TaskStoreError,
    decisions::{GRANT_COMMAND_ACTION, OPERATOR_ANSWER_HEADER},
};

/// The most choices a notification lists. More than this and only the card
/// can show them.
const MAX_LISTED_CHOICES: usize = 6;

/// One thing waiting for the operator, in the words a notification uses.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PushNotice {
    /// The worker it is about, when there is one.
    pub worker: Option<String>,
    pub headline: String,
    /// What is asked, or the summary when the headline already asks it.
    pub detail: String,
    /// The summary beside a question, dropped first when space runs out.
    pub context: String,
    pub answer: PushAnswer,
}

/// How a notification may be answered where it stands.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum PushAnswer {
    /// Only on the card.
    #[default]
    Open,
    /// One of the card's own choices, and the operator's own words when
    /// `words` allows them.
    Choices { labels: Vec<String>, words: bool },
    /// Allow the command, or say something else about it.
    Command,
}

/// What the operator pressed or typed on a notification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PushReply {
    Choice(String),
    Words(String),
}

/// The same answer in the shape the card itself records.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PushResolution {
    Action(String),
    Answers {
        answers: BTreeMap<String, Vec<String>>,
        questions: Vec<DecisionQuestion>,
    },
}

struct Card {
    worker: String,
    kind: String,
    title: String,
    summary: String,
    actions: Vec<String>,
    questions: Vec<DecisionQuestion>,
    command: bool,
}

impl Card {
    fn read(
        connection: &Connection,
        id: DecisionRequestId,
    ) -> Result<Option<(Self, String)>, TaskStoreError> {
        let row = connection
            .query_row(
                "SELECT w.name, d.kind, d.title, d.summary, d.allowed_actions, d.questions,
                        d.requested_command IS NOT NULL, d.state
                 FROM decision_requests d
                 JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
                 JOIN worker_profiles w ON w.id = d.requesting_worker_id
                 WHERE d.id = ?1",
                [id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, bool>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()?;
        let Some((worker, kind, title, summary, actions, questions, command, state)) = row else {
            return Ok(None);
        };
        let damaged =
            |error: serde_json::Error| TaskStoreError::IntegrityFailure(error.to_string());
        Ok(Some((
            Self {
                worker,
                kind,
                title,
                summary,
                actions: serde_json::from_str(&actions).map_err(damaged)?,
                questions: serde_json::from_str(&questions).map_err(damaged)?,
                command,
            },
            state,
        )))
    }

    fn answer(&self) -> PushAnswer {
        // An order binds Queen in exact words, and the card shows both the
        // operator's and the ones to be kept. A notification cannot.
        if self
            .actions
            .iter()
            .any(|action| action == swarm_domain::RECORD_ORDER_ACTION)
        {
            return PushAnswer::Open;
        }
        if self.command {
            return PushAnswer::Command;
        }
        let labels = match self.questions.as_slice() {
            [] => self.actions.clone(),
            [question] if !question.multi_select => question.options.clone(),
            _ => return PushAnswer::Open,
        };
        if labels.len() > MAX_LISTED_CHOICES {
            return PushAnswer::Open;
        }
        // Nobody should type a password into a notification, so a card about
        // one takes its own choices and no typed reply.
        let words = self.kind != "credentials";
        if labels.is_empty() && !words {
            return PushAnswer::Open;
        }
        PushAnswer::Choices { labels, words }
    }

    fn notice(self) -> PushNotice {
        let answer = self.answer();
        let (detail, context) = match self.questions.as_slice() {
            [] => (self.summary, String::new()),
            [question] => (question.question.clone(), self.summary),
            several => (format!("{} questions.", several.len()), self.summary),
        };
        PushNotice {
            worker: Some(self.worker),
            headline: self.title,
            detail,
            context,
            answer,
        }
    }

    /// Turns a press or typed words into what the card records, refusing a
    /// choice the card does not offer.
    fn resolution(self, reply: PushReply) -> Result<PushResolution, TaskStoreError> {
        let (labels, words) = match self.answer() {
            PushAnswer::Open => return Err(TaskStoreError::InvalidDecisionResolution),
            PushAnswer::Command => (vec![GRANT_COMMAND_ACTION.to_owned()], true),
            PushAnswer::Choices { labels, words } => (labels, words),
        };
        let given = match reply {
            PushReply::Choice(label) => {
                if !labels.contains(&label) {
                    return Err(TaskStoreError::InvalidDecisionResolution);
                }
                label
            }
            PushReply::Words(text) => {
                let text = text.trim();
                if !words || text.is_empty() {
                    return Err(TaskStoreError::InvalidDecisionResolution);
                }
                // A command is allowed by its button alone, never by words
                // that happen to match it.
                if self.command {
                    return Ok(in_words(text));
                }
                numbered(&labels, text).unwrap_or_else(|| text.to_owned())
            }
        };
        if let [question] = self.questions.as_slice() {
            return Ok(PushResolution::Answers {
                answers: BTreeMap::from([(question.header.clone(), vec![given])]),
                questions: self.questions,
            });
        }
        if labels.contains(&given) {
            return Ok(PushResolution::Action(given));
        }
        Ok(in_words(&given))
    }
}

fn in_words(text: &str) -> PushResolution {
    PushResolution::Answers {
        answers: BTreeMap::from([(OPERATOR_ANSWER_HEADER.to_owned(), vec![text.to_owned()])]),
        questions: Vec::new(),
    }
}

/// The choice a typed reply names: its own label first, then its number in the
/// list. The notification numbers choices only when there are three or more,
/// so a number means a place in the list only then.
fn numbered(labels: &[String], text: &str) -> Option<String> {
    if let Some(label) = labels.iter().find(|label| label.eq_ignore_ascii_case(text)) {
        return Some(label.clone());
    }
    if labels.len() < 3 {
        return None;
    }
    let place: usize = text.trim_end_matches('.').parse().ok()?;
    labels.get(place.checked_sub(1)?).cloned()
}

impl TaskStore {
    /// What an answer given on a notification records on its card.
    ///
    /// Reads only. The caller records it the way the card's own page does, and
    /// that checks again that the card still waits.
    ///
    /// # Errors
    /// Refuses an unknown or settled card, one a notification cannot answer,
    /// and a choice the card does not offer.
    pub fn push_resolution(
        &self,
        id: DecisionRequestId,
        reply: PushReply,
    ) -> Result<PushResolution, TaskStoreError> {
        let connection = self.connection()?;
        let (card, state) = Card::read(&connection, id)?.ok_or(TaskStoreError::DecisionNotFound)?;
        if state != "pending" {
            return Err(TaskStoreError::DecisionAlreadyResolved);
        }
        card.resolution(reply)
    }
}

/// What to say about one item in Needs you, by the key it is queued under.
pub(crate) fn notice(
    connection: &Connection,
    kind: &str,
    subject_key: &str,
    decision_id: Option<DecisionRequestId>,
) -> Result<PushNotice, TaskStoreError> {
    if let Some(id) = decision_id {
        let Some((card, _)) = Card::read(connection, id)? else {
            return Ok(unnamed("A question is waiting for you."));
        };
        let mut notice = card.notice();
        // A worker's reply to the operator's own question is the news.
        if let Some((_, round)) = subject_key.split_once(":clarification:") {
            let reply: Option<String> = connection
                .query_row(
                    "SELECT reply FROM decision_clarifications WHERE id = ?1",
                    [round],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            if let Some(reply) = reply {
                notice.context = std::mem::replace(&mut notice.detail, format!("Reply: {reply}"));
            }
        }
        return Ok(notice);
    }
    let mut parts = subject_key.split(':');
    let source = parts.next().unwrap_or_default();
    let id = parts.next().unwrap_or_default();
    match source {
        "permission" => {
            let prompt: Option<(String, Option<String>)> = connection
                .query_row(
                    "SELECT w.name, p.tool FROM worker_profiles w
                     LEFT JOIN permission_prompts p ON p.worker_id = w.id
                     WHERE w.id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let (worker, tool) = prompt.unzip();
            Ok(PushNotice {
                worker,
                headline: "Stopped at a permission prompt".to_owned(),
                detail: tool.flatten().map_or_else(
                    || "It cannot go on until you answer.".to_owned(),
                    |tool| format!("It asks to use {tool}, and cannot go on until you answer."),
                ),
                ..PushNotice::default()
            })
        }
        "email-reply" => about_task(connection, id, "An email reply is waiting for you"),
        "jira-resolution" => {
            about_task(connection, id, "A Jira ticket is waiting for you to close")
        }
        "jira-reply" => about_task(connection, id, "A Jira reply is waiting for you"),
        "github-review" => about_task(connection, id, "A GitHub review is waiting for you"),
        "queen-late" => about_task(connection, id, "Queen has not moved this on"),
        "outgoing" => outgoing(connection, id),
        "held-deliveries" => Ok(unnamed("A message to a worker could not be delivered.")),
        "queen-automation" => Ok(PushNotice {
            worker: Some("Queen".to_owned()),
            headline: "Queen stopped part way".to_owned(),
            detail: "Her last review did not finish cleanly and needs a look.".to_owned(),
            ..PushNotice::default()
        }),
        "assist" => Ok(unnamed("Another Hive is asking for your help.")),
        _ => Ok(unnamed(match kind {
            "email_reply" => "An email is waiting for you.",
            "jira_resolution" => "A Jira ticket is waiting for you.",
            _ => "Something is waiting for you.",
        })),
    }
}

pub(crate) fn unnamed(detail: &str) -> PushNotice {
    PushNotice {
        headline: "Your Hive needs you".to_owned(),
        detail: detail.to_owned(),
        ..PushNotice::default()
    }
}

fn about_task(
    connection: &Connection,
    task_id: &str,
    headline: &str,
) -> Result<PushNotice, TaskStoreError> {
    let (title, worker) = connection
        .query_row(
            "SELECT t.title, w.name FROM tasks t
             LEFT JOIN worker_profiles w ON w.id = t.assigned_worker_id WHERE t.id = ?1",
            params![task_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?
        .unwrap_or_default();
    Ok(PushNotice {
        worker,
        headline: headline.to_owned(),
        detail: title,
        ..PushNotice::default()
    })
}

/// A message a worker wrote for the operator to send. Its subject and ticket,
/// never its text or who it goes to.
fn outgoing(connection: &Connection, id: &str) -> Result<PushNotice, TaskStoreError> {
    let draft: Option<(Option<String>, String, Option<String>)> = connection
        .query_row(
            "SELECT w.name, d.kind,
                    COALESCE(json_extract(d.content, '$.subject'),
                             json_extract(d.content, '$.summary'),
                             json_extract(d.content, '$.issue_key'),
                             (SELECT title FROM tasks
                              WHERE id = json_extract(d.content, '$.task_id')))
             FROM outgoing_drafts d LEFT JOIN worker_profiles w ON w.id = d.drafted_by
             WHERE d.id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((worker, kind, about)) = draft else {
        return Ok(unnamed("A message is waiting for you to send."));
    };
    Ok(PushNotice {
        worker,
        headline: match kind.as_str() {
            "email" | "email_reply" => "An email is ready for you to send",
            "jira_comment" => "A Jira comment is ready for you to post",
            "jira_issue" => "A Jira ticket is ready for you to create",
            _ => "A switchboard message is ready for you to send",
        }
        .to_owned(),
        detail: about.unwrap_or_default(),
        ..PushNotice::default()
    })
}

#[cfg(test)]
#[path = "push_notices_tests.rs"]
mod tests;
