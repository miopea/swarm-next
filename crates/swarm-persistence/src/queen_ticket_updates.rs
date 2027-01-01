//! Plain facts Queen posts on a ticket herself (ADR 0258).
//!
//! A worker drafts the reply and the operator posts it (ADR 0177). While the
//! operator lets her, Queen may post one that only says the work is done, says
//! it is deployed, or asks for missing information. She names which, and Swarm
//! checks the fact on the task before anything is queued. She posts the
//! worker's words as she read them: she cannot edit them.
//!
//! ⚠️ SWARM CHECKS THE FACT, NOT THE WORDING. That the words commit to
//! nothing, refuse nothing and apologise for nothing is Queen's to read.

use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde::{Deserialize, Serialize};
use swarm_domain::{ControlRoomEventKind, TaskId, TaskState, WorkerId};

use crate::{PostedJiraReply, TaskStore, TaskStoreError, insert_control_room_event};

/// What a ticket update Queen posts may say.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketUpdateKind {
    Done,
    Deployed,
    NeedsInformation,
}

impl TicketUpdateKind {
    /// Every kind, as the tool names them.
    pub const NAMES: [&str; 3] = ["done", "deployed", "needs_information"];
    const ALL: [Self; 3] = [Self::Done, Self::Deployed, Self::NeedsInformation];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Done => Self::NAMES[0],
            Self::Deployed => Self::NAMES[1],
            Self::NeedsInformation => Self::NAMES[2],
        }
    }
}

impl FromStr for TicketUpdateKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == value)
            .ok_or(())
    }
}

/// A drafted reply nobody has posted, and what Queen could post it as.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TicketReplyDraft {
    pub task_id: TaskId,
    pub issue_key: String,
    pub title: String,
    pub task_state: TaskState,
    /// What would be posted, unedited.
    pub body: String,
    /// Names this draft: a post carries it, so a reply drafted again since it
    /// was read is never posted unread.
    pub drafted_at: i64,
    /// The kinds whose fact holds now. Empty leaves it to the operator.
    pub postable_as: Vec<TicketUpdateKind>,
}

/// The facts on a task that an update may state.
struct Facts {
    state: TaskState,
    in_production: bool,
    /// The ticket's fix goes on in tasks that are not live (ADR 0347).
    fix_to_come: bool,
    asks: bool,
    words: usize,
}

/// A plain fact is short. A longer reply explains, and how much to explain is
/// the operator's to decide (ADR 0349).
const MAX_FACT_WORDS: usize = 100;

impl Facts {
    const fn closed(&self) -> bool {
        matches!(self.state, TaskState::Completed | TaskState::Abandoned)
    }
}

pub(crate) fn migrate_queen_ticket_updates(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS queen_ticket_update_settings (
             singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
             enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
             updated_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS queen_ticket_updates (
             comment_id TEXT PRIMARY KEY,
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             kind TEXT NOT NULL CHECK (kind IN ('done', 'deployed', 'needs_information')),
             checked TEXT NOT NULL,
             posted_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS queen_ticket_updates_by_time
             ON queen_ticket_updates(posted_at);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// Whether the operator lets Queen post these.
pub(crate) fn enabled(connection: &Connection) -> rusqlite::Result<bool> {
    connection
        .query_row(
            "SELECT enabled FROM queen_ticket_update_settings WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map(|stored| stored.unwrap_or(false))
}

/// Why `kind` does not hold of these facts, or `None` when it does.
const fn refusal(kind: TicketUpdateKind, facts: &Facts) -> Option<&'static str> {
    if facts.words > MAX_FACT_WORDS {
        return Some(
            "it is longer than 100 words, so it explains more than a plain fact and the operator \
             reads it first",
        );
    }
    match kind {
        TicketUpdateKind::Done if !matches!(facts.state, TaskState::Completed) => {
            Some("a \"done\" update needs the task completed, and it is not")
        }
        TicketUpdateKind::Done if facts.fix_to_come => {
            Some("a \"done\" update needs the ticket's fix live, and tasks that carry it are open")
        }
        TicketUpdateKind::Deployed if !facts.in_production => Some(
            "a \"deployed\" update needs a production deployment recorded on the task, and \
             there is none",
        ),
        TicketUpdateKind::NeedsInformation if facts.closed() => Some(
            "a \"needs_information\" update asks for what open work is waiting on, and this \
             task is closed",
        ),
        TicketUpdateKind::NeedsInformation if !facts.asks => Some(
            "a \"needs_information\" update asks a question, and this reply has no question in it",
        ),
        _ => None,
    }
}

fn facts(connection: &Connection, task: TaskId, body: &str) -> Result<Facts, TaskStoreError> {
    let state: String = connection.query_row(
        "SELECT state FROM tasks WHERE id = ?1",
        [task.to_string()],
        |row| row.get(0),
    )?;
    let environments = connection
        .prepare("SELECT environment FROM task_deployments WHERE task_id = ?1")?
        .query_map([task.to_string()], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Facts {
        state: TaskState::from_str(&state)
            .map_err(|_| TaskStoreError::IntegrityFailure("task state".to_owned()))?,
        in_production: environments
            .iter()
            .any(|environment| swarm_domain::deployment_names_production(environment)),
        fix_to_come: !crate::ticket_work::open_work(connection, task)?.is_empty(),
        asks: body.contains('?'),
        words: body.split_whitespace().count(),
    })
}

/// What Queen could post this draft as now: nothing while the operator does
/// not let her.
pub(crate) fn postable_as(
    connection: &Connection,
    task: TaskId,
    body: &str,
) -> Result<Vec<TicketUpdateKind>, TaskStoreError> {
    if !enabled(connection)? {
        return Ok(Vec::new());
    }
    let facts = facts(connection, task, body)?;
    Ok(TicketUpdateKind::ALL
        .into_iter()
        .filter(|kind| refusal(*kind, &facts).is_none())
        .collect())
}

fn refused(why: &str) -> TaskStoreError {
    TaskStoreError::QueenSource(format!(
        "{why}. Leave the reply to the operator, who has it in Needs you (ADR 0258)"
    ))
}

impl TaskStore {
    /// Whether the operator lets Queen post factual ticket updates.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn queen_ticket_updates(&self) -> Result<bool, TaskStoreError> {
        Ok(enabled(&*self.connection()?)?)
    }

    /// The operator letting Queen post factual ticket updates, or taking it
    /// back. Returns the choice as stored.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn set_queen_ticket_updates(
        &self,
        enabled_now: bool,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if enabled(&transaction)? != enabled_now {
            transaction.execute(
                "INSERT INTO queen_ticket_update_settings (singleton, enabled, updated_at)
                 VALUES (1, ?1, ?2)
                 ON CONFLICT(singleton) DO UPDATE SET
                     enabled = excluded.enabled, updated_at = excluded.updated_at",
                params![enabled_now, now],
            )?;
            insert_control_room_event(&transaction, ControlRoomEventKind::RuntimeChanged)?;
            // The operator's card says whether Queen may post its reply.
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        let stored = enabled(&transaction)?;
        transaction.commit()?;
        Ok(stored)
    }

    /// The drafted replies nobody has posted, oldest first, with what Queen
    /// could post each as.
    ///
    /// # Errors
    /// Returns persistence failures.
    pub fn ticket_reply_drafts(&self) -> Result<Vec<TicketReplyDraft>, TaskStoreError> {
        self.jira_replies_awaiting()?
            .into_iter()
            .filter(|reply| reply.posted.is_none())
            .map(|reply| {
                let task = self.get_task(reply.task_id)?;
                Ok(TicketReplyDraft {
                    task_id: reply.task_id,
                    issue_key: reply.issue_key,
                    title: reply.title,
                    task_state: task.state,
                    body: reply.body,
                    drafted_at: reply.drafted_at,
                    postable_as: reply.queen_may_post_as,
                })
            })
            .collect()
    }

    /// Queen posts a drafted reply as a plain fact: the worker's words, queued
    /// as a Jira comment. `checked` is what she read that shows the fact.
    ///
    /// A resolution held for the operator (ADR 0120) stays held: this posts a
    /// reply and resolves nothing they were asked about.
    ///
    /// # Errors
    /// `QueenSource` names why the reply is not hers to post;
    /// `JiraReplyNotDrafted` when nothing is drafted or the operator already
    /// pressed; persistence failures.
    pub fn post_ticket_update(
        &self,
        queen: WorkerId,
        task_id: TaskId,
        kind: TicketUpdateKind,
        drafted_at: i64,
        checked: &str,
        now: i64,
    ) -> Result<PostedJiraReply, TaskStoreError> {
        let checked = checked.trim();
        if checked.is_empty() || checked.len() > crate::queen_grants::MAX_QUEEN_GRANT_NOTE_BYTES {
            return Err(refused(
                "Say in \"checked\" what you read that shows this, in at most 2,000 bytes",
            ));
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        crate::queen_grants::require_queen(&transaction, queen)?;
        if !enabled(&transaction)? {
            return Err(refused(
                "The operator's \"Queen posts ticket updates\" setting is off, so every reply \
                 is theirs to post",
            ));
        }
        let draft = transaction
            .query_row(
                "SELECT draft.body, draft.drafted_at, link.issue_key
                 FROM jira_reply_drafts draft
                 JOIN tasks task ON task.id = draft.task_id AND task.removed_at IS NULL
                 JOIN jira_issue_links link ON link.task_id = draft.task_id
                 WHERE draft.task_id = ?1 AND draft.posted_at IS NULL",
                [task_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((body, current, issue_key)) = draft else {
            return Err(TaskStoreError::JiraReplyNotDrafted);
        };
        if current != drafted_at {
            return Err(refused(
                "The worker drafted this reply again since you read it. Read it with \
                 swarm_list_ticket_replies before you post it",
            ));
        }
        if let Some(why) = refusal(kind, &facts(&transaction, task_id, &body)?) {
            return Err(refused(&format!("Not posted: {why}")));
        }
        let posted = crate::jira_replies::queue_reply(
            &transaction,
            task_id,
            &body,
            false,
            false,
            None,
            now,
        )?;
        transaction.execute(
            "INSERT INTO queen_ticket_updates (comment_id, task_id, kind, checked, posted_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                posted.comment_id,
                task_id.to_string(),
                kind.as_str(),
                checked,
                now
            ],
        )?;
        transaction.execute(
            "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
             VALUES (?1, 'details_updated', ?2, 'worker', ?3)",
            params![
                task_id.to_string(),
                format!(
                    "Queen posted the reply drafted for {issue_key} as a \"{}\" update. Checked: \
                     {checked}",
                    kind.as_str()
                ),
                queen.to_string(),
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(posted)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ProviderKind, Task, TaskState, WorkerId};

    use super::TicketUpdateKind;
    use crate::jira::tests::{settle_as_the_coordinator, support_ticket_in_review};
    use crate::{TaskStore, TaskStoreError};

    const REPLY: &str = "The export now includes every column. You can run it again.";

    struct Hive {
        store: TaskStore,
        queen: WorkerId,
        worker: WorkerId,
        task: Task,
    }

    /// A ticket in Review whose worker has drafted `reply`, on a project that
    /// asks the operator before resolving when `confirm` is set.
    fn hive(confirm: bool, reply: &str) -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let (_, task) = support_ticket_in_review(&store, confirm);
        let queen = store.ensure_queen("/workspace/queen").unwrap().id;
        let worker = store
            .create_worker(
                "Ledger",
                ProviderKind::ClaudeCode,
                "/workspace/ledger",
                false,
                1,
            )
            .unwrap()
            .id;
        store
            .draft_jira_reply(worker, task.id, reply, 1_500)
            .unwrap();
        store.set_queen_ticket_updates(true, 1_000).unwrap();
        Hive {
            store,
            queen,
            worker,
            task,
        }
    }

    fn post(hive: &Hive, kind: TicketUpdateKind) -> Result<String, TaskStoreError> {
        hive.store
            .post_ticket_update(
                hive.queen,
                hive.task.id,
                kind,
                1_500,
                "Read the evidence.",
                1_600,
            )
            .map(|posted| posted.comment_id)
    }

    fn why(result: Result<String, TaskStoreError>) -> String {
        match result.unwrap_err() {
            TaskStoreError::QueenSource(why) => why,
            other => panic!("refused as Queen's: {other:?}"),
        }
    }

    fn waiting_comments(hive: &Hive) -> Vec<String> {
        hive.store
            .claim_jira_comments(2_000_000_000)
            .unwrap()
            .into_iter()
            .map(|comment| comment.body)
            .collect()
    }

    fn deploy(hive: &Hive, environment: &str) {
        hive.store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_deployments
                     (id, task_id, environment, reference, deployed_at, recorded_at,
                      delivers_whole_task, approved_by_operator_id)
                 VALUES (?1, ?2, ?1, 'v1', 1, 1, 0, (SELECT id FROM operators LIMIT 1))",
                [environment.to_owned(), hive.task.id.to_string()],
            )
            .unwrap();
    }

    /// ADR 0349: Queen posted some 190 words on IS-11153 as a plain fact, and the
    /// operator would have cut it.
    #[test]
    fn a_long_reply_is_the_operators_to_read_first() {
        let hive = hive(true, &"word ".repeat(super::MAX_FACT_WORDS + 1));
        settle_as_the_coordinator(&hive.store, &hive.task);
        assert!(why(post(&hive, TicketUpdateKind::Done)).contains("longer than 100 words"));
        assert!(waiting_comments(&hive).is_empty());
        assert!(
            hive.store.jira_replies_awaiting().unwrap()[0]
                .queen_may_post_as
                .is_empty()
        );
    }

    #[test]
    fn done_is_posted_only_once_the_task_is_completed() {
        let hive = hive(true, REPLY);
        assert!(why(post(&hive, TicketUpdateKind::Done)).contains("needs the task completed"));
        assert!(waiting_comments(&hive).is_empty(), "nothing was queued");

        settle_as_the_coordinator(&hive.store, &hive.task);
        post(&hive, TicketUpdateKind::Done).unwrap();
        assert_eq!(waiting_comments(&hive), [REPLY], "the worker's words");
        assert_eq!(
            hive.store
                .jira_transition_state_for_task(hive.task.id)
                .unwrap()
                .as_deref(),
            Some("held"),
            "the resolution the operator was asked about is still theirs"
        );
        let note = hive
            .store
            .list_task_activity(hive.task.id, 50)
            .unwrap()
            .events
            .into_iter()
            .find(|event| event.note.contains("Queen posted the reply"))
            .expect("the post is on the record");
        assert!(note.note.contains("\"done\"") && note.note.contains("Read the evidence."));
        assert_eq!(note.actor_id.as_deref(), Some(&*hive.queen.to_string()));
        assert!(matches!(
            post(&hive, TicketUpdateKind::Done),
            Err(TaskStoreError::JiraReplyNotDrafted)
        ));
    }

    #[test]
    fn deployed_needs_a_production_deployment() {
        let hive = hive(false, REPLY);
        deploy(&hive, "staging");
        assert!(why(post(&hive, TicketUpdateKind::Deployed)).contains("production deployment"));
        deploy(&hive, "production");
        post(&hive, TicketUpdateKind::Deployed).unwrap();
    }

    #[test]
    fn needing_information_asks_a_question_about_open_work() {
        let statement = hive(false, REPLY);
        assert!(
            why(post(&statement, TicketUpdateKind::NeedsInformation)).contains("has no question")
        );
        let question = hive(false, "Which browser shows this?");
        post(&question, TicketUpdateKind::NeedsInformation).unwrap();
        let closed = hive(false, "Which browser shows this?");
        settle_as_the_coordinator(&closed.store, &closed.task);
        assert!(why(post(&closed, TicketUpdateKind::NeedsInformation)).contains("closed"));
    }

    #[test]
    fn queen_posts_only_what_she_read_and_only_while_the_operator_lets_her() {
        let hive = hive(false, "Which browser shows this?");
        let kind = TicketUpdateKind::NeedsInformation;
        assert!(matches!(
            hive.store.post_ticket_update(
                hive.worker,
                hive.task.id,
                kind,
                1_500,
                "Read it.",
                1_600
            ),
            Err(TaskStoreError::QueenGrantRefused(_))
        ));
        assert!(
            why(hive
                .store
                .post_ticket_update(hive.queen, hive.task.id, kind, 1_500, "  ", 1_600)
                .map(|posted| posted.comment_id))
            .contains("what you read")
        );
        hive.store
            .draft_jira_reply(hive.worker, hive.task.id, "Is this still wrong?", 1_550)
            .unwrap();
        assert!(why(post(&hive, kind)).contains("drafted this reply again"));
        hive.store.set_queen_ticket_updates(false, 1_560).unwrap();
        assert!(why(post(&hive, kind)).contains("setting is off"));
        assert!(waiting_comments(&hive).is_empty());
    }

    /// The operator's press is theirs: once made, Queen posts nothing beside
    /// it, even when Jira refused it and the card is asking them again.
    #[test]
    fn a_reply_the_operator_pressed_stays_theirs() {
        let hive = hive(false, "Which browser shows this?");
        let pressed = hive
            .store
            .post_jira_reply(hive.task.id, "Which browser?", false, 1_550)
            .unwrap()
            .comment_id;
        hive.store.claim_jira_comments(2_000_000_000).unwrap();
        hive.store
            .fail_jira_comment(&pressed, 1_560, false, "jira_rejected")
            .unwrap();
        assert!(matches!(
            post(&hive, TicketUpdateKind::NeedsInformation),
            Err(TaskStoreError::JiraReplyNotDrafted)
        ));
        assert!(hive.store.ticket_reply_drafts().unwrap().is_empty());
    }

    #[test]
    fn the_list_says_what_each_draft_could_be_posted_as() {
        let hive = hive(false, "It is fixed. Does it work for you?");
        let kinds = || {
            hive.store.ticket_reply_drafts().unwrap()[0]
                .postable_as
                .clone()
        };
        assert_eq!(kinds(), [TicketUpdateKind::NeedsInformation]);
        assert_eq!(
            hive.store.jira_replies_awaiting().unwrap()[0].queen_may_post_as,
            [TicketUpdateKind::NeedsInformation],
            "the operator's card reads the same"
        );
        settle_as_the_coordinator(&hive.store, &hive.task);
        assert_eq!(kinds(), [TicketUpdateKind::Done]);
        deploy(&hive, "production");
        assert_eq!(
            kinds(),
            [TicketUpdateKind::Done, TicketUpdateKind::Deployed]
        );
        hive.store.set_queen_ticket_updates(false, 1_700).unwrap();
        assert!(kinds().is_empty(), "nothing is hers while it is off");
        assert_eq!(
            hive.store.get_task(hive.task.id).unwrap().state,
            TaskState::Completed
        );
    }
}
