//! Queen's GO lets one exact merge or deploy command run once (ADR 0203).
//!
//! Queen's release instruction (ADR 0131) is enough authority for a worker to
//! merge or deploy reviewed work, but Claude's auto mode could still refuse
//! the command, and every refusal became a command card the operator
//! answered. When Queen's message names the exact command, Swarm records it
//! here with the message, and the worker's grant mod lets that text run once
//! in the session that was live when she sent it, exactly as a granted card
//! would (ADR 0129). No card is raised.
//!
//! Only two shapes are accepted, read token by token: a merge of one pull
//! request at its exact head, and a `gh workflow run`. A deploy whose
//! workflow swaps a production slot or migrates a database still goes
//! through a card; Queen's guidance says so, because nothing in the command
//! text shows it.

use rusqlite::{OptionalExtension, params};
use swarm_domain::{TaskId, WorkerId, WorkerMessagePurpose};

use crate::{TaskMessage, TaskStore, TaskStoreError};

/// The longest command Queen's GO may allow.
pub const MAX_GO_COMMAND_BYTES: usize = 1_000;

/// What a command allowed on Queen's GO does.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoCommandKind {
    /// `gh pr merge` of one pull request at its exact head.
    Merge,
    /// `gh workflow run` of one named workflow.
    Deploy,
}

impl GoCommandKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Deploy => "deploy",
        }
    }
}

/// A command Queen's GO cannot allow, and what to send instead.
const NOT_EXACT: &str = "write the command on one line, its words separated by single spaces, with no quotes, variables or other shell characters, so Swarm can match it exactly";
const NOT_A_RELEASE: &str = "only `gh pr merge` or `gh workflow run` can be allowed on a GO; the worker files a command card for anything else";
const MERGE_NEEDS_HEAD: &str = "a merge allowed on a GO names one pull request by number, one of --merge, --squash or --rebase, and its exact head with --match-head-commit and the head's full 40-character SHA";
const MERGE_FLAGS: &str = "a merge allowed on a GO takes only --merge, --squash or --rebase, --match-head-commit, --repo and --delete-branch; --admin and --auto are never allowed";
const DEPLOY_FLAGS: &str = "a deploy allowed on a GO names its workflow first and takes only --ref, --repo and -f or -F fields written key=value";

/// A named releaser hears from Queen in plain messages only (ADR 0180).
const NOT_THE_RELEASER: &str = "a GO with allow_command goes only to the task's assignee, and that worker is only named to release it; send it without allow_command, and it asks with a command card if its permission checks stop it";

/// Reads the command Queen's GO names, or says why it cannot be allowed.
///
/// # Errors
/// Returns `GoCommandRefused` with the reason, written for Queen.
pub fn go_command_kind(command: &str) -> Result<GoCommandKind, TaskStoreError> {
    let refuse = |why: &'static str| TaskStoreError::GoCommandRefused { why };
    let plain =
        |character: char| character.is_ascii_alphanumeric() || "._-/=:@,+".contains(character);
    if command.is_empty()
        || command.len() > MAX_GO_COMMAND_BYTES
        || !command
            .chars()
            .all(|character| character == ' ' || plain(character))
    {
        return Err(refuse(NOT_EXACT));
    }
    let words: Vec<&str> = command.split(' ').collect();
    if words.iter().any(|word| word.is_empty()) {
        return Err(refuse(NOT_EXACT));
    }
    match words.as_slice() {
        ["gh", "pr", "merge", rest @ ..] => read_merge(rest).map(|()| GoCommandKind::Merge),
        ["gh", "workflow", "run", rest @ ..] => read_deploy(rest).map(|()| GoCommandKind::Deploy),
        _ => Err(refuse(NOT_A_RELEASE)),
    }
}

fn is_repository(word: &str) -> bool {
    let mut parts = word.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(owner), Some(name), None) if !owner.is_empty() && !name.is_empty()
    )
}

fn read_merge(words: &[&str]) -> Result<(), TaskStoreError> {
    let refuse = |why: &'static str| TaskStoreError::GoCommandRefused { why };
    let (mut number, mut head, mut methods) = (false, false, 0);
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match *word {
            "--merge" | "--squash" | "--rebase" | "-m" | "-s" | "-r" => methods += 1,
            "--delete-branch" | "-d" => {}
            "--match-head-commit" => {
                let sha = words.next().ok_or_else(|| refuse(MERGE_NEEDS_HEAD))?;
                if head
                    || sha.len() != 40
                    || !sha
                        .chars()
                        .all(|character| matches!(character, '0'..='9' | 'a'..='f'))
                {
                    return Err(refuse(MERGE_NEEDS_HEAD));
                }
                head = true;
            }
            "--repo" | "-R" => {
                if !words
                    .next()
                    .is_some_and(|repository| is_repository(repository))
                {
                    return Err(refuse(MERGE_FLAGS));
                }
            }
            flag if flag.starts_with('-') => return Err(refuse(MERGE_FLAGS)),
            pull_request => {
                if number
                    || !pull_request
                        .chars()
                        .all(|character| character.is_ascii_digit())
                {
                    return Err(refuse(MERGE_NEEDS_HEAD));
                }
                number = true;
            }
        }
    }
    if number && head && methods == 1 {
        Ok(())
    } else {
        Err(refuse(MERGE_NEEDS_HEAD))
    }
}

fn read_deploy(words: &[&str]) -> Result<(), TaskStoreError> {
    let refuse = |why: &'static str| TaskStoreError::GoCommandRefused { why };
    let Some((workflow, rest)) = words.split_first() else {
        return Err(refuse(DEPLOY_FLAGS));
    };
    if workflow.starts_with('-') {
        return Err(refuse(DEPLOY_FLAGS));
    }
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        let valid = match *word {
            "--ref" | "-r" => words
                .next()
                .is_some_and(|reference| !reference.starts_with('-')),
            "--repo" | "-R" => words
                .next()
                .is_some_and(|repository| is_repository(repository)),
            "-f" | "--raw-field" | "-F" | "--field" => words.next().is_some_and(|field| {
                field
                    .split_once('=')
                    .is_some_and(|(key, _)| !key.is_empty())
            }),
            _ => false,
        };
        if !valid {
            return Err(refuse(DEPLOY_FLAGS));
        }
    }
    Ok(())
}

/// The sentence Swarm adds to Queen's message, so the worker reads exactly
/// what it may run and that it runs once.
fn allowance_sentence(command: &str) -> String {
    format!(
        "SWARM ALLOWS THIS COMMAND ONCE IN THIS SESSION, with no command card: {command}\nRun exactly that text when the task is ready for it. Any other text, or a second run, goes through your permission checks as usual."
    )
}

/// Queen's GO commands, one per message (ADR 0203).
pub(crate) fn migrate_queen_go_commands(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS queen_go_commands (
             message_id TEXT PRIMARY KEY REFERENCES task_messages(id) ON DELETE CASCADE,
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id),
             session_id TEXT NOT NULL,
             command TEXT NOT NULL,
             kind TEXT NOT NULL CHECK (kind IN ('merge', 'deploy')),
             created_at INTEGER NOT NULL,
             consumed_at INTEGER
         );
         CREATE INDEX IF NOT EXISTS queen_go_commands_live
             ON queen_go_commands(worker_id) WHERE consumed_at IS NULL;",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

impl TaskStore {
    /// Queen's message to a task's worker that also lets it run one exact
    /// merge or deploy command once, in its current session, with no command
    /// card (ADR 0203). The message and the allowance are written together,
    /// so neither exists without the other.
    ///
    /// Refused while the operator does not let Queen grant command cards
    /// (ADR 0158), and for a worker with no open session: nothing could run
    /// the command, and a later session would inherit a permission it was
    /// never given.
    ///
    /// # Errors
    /// Returns `GoCommandRefused` for a command shape Swarm cannot allow,
    /// `QueenGoNeedsQueenGrants`, `QueenGoWorkerNotRunning`, or the refusals
    /// and failures of an ordinary message to the task's worker.
    pub fn send_queen_go(
        &self,
        task_id: TaskId,
        worker_id: WorkerId,
        body: &str,
        command: &str,
        now: i64,
    ) -> Result<(TaskMessage, GoCommandKind), TaskStoreError> {
        let kind = go_command_kind(command)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if !crate::queen_grants::enabled(&transaction)? {
            return Err(TaskStoreError::QueenGoNeedsQueenGrants);
        }
        let session: Option<String> = transaction
            .query_row(
                "SELECT session_id FROM worker_sessions WHERE worker_id = ?1 AND ended_at IS NULL",
                [worker_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let session = session.ok_or(TaskStoreError::QueenGoWorkerNotRunning)?;
        let assignee: Option<String> = transaction
            .query_row(
                "SELECT assigned_worker_id FROM tasks WHERE id = ?1",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if assignee != Some(worker_id.to_string())
            && crate::release_waits::is_named_releaser(&transaction, task_id, worker_id)?
        {
            return Err(TaskStoreError::GoCommandRefused {
                why: NOT_THE_RELEASER,
            });
        }
        let body = format!("{body}\n\n{}", allowance_sentence(command));
        let message = Self::insert_queen_worker_message(
            &transaction,
            task_id,
            worker_id,
            WorkerMessagePurpose::AssignedTask,
            &body,
            Some(true),
            now,
        )?;
        transaction.execute(
            "INSERT INTO queen_go_commands (
                 message_id, task_id, worker_id, session_id, command, kind, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                message.id,
                task_id.to_string(),
                worker_id.to_string(),
                session,
                command,
                kind.as_str(),
                now
            ],
        )?;
        transaction.commit()?;
        Ok((message, kind))
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ProviderKind, TaskState, WorkerSessionId};

    use super::*;
    use crate::CommandGrantSource;

    const MERGE: &str =
        "gh pr merge 207 --merge --match-head-commit 48118de230481b96d1b39b134e4c2c5cfb947866";

    struct Hive {
        store: TaskStore,
        worker: WorkerId,
        session: WorkerSessionId,
        task: TaskId,
    }

    fn hive() -> Hive {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap().id;
        store
            .bind_worker_session(queen, WorkerSessionId::new())
            .unwrap();
        let worker = store
            .create_worker(
                "Shop",
                ProviderKind::ClaudeCode,
                "/workspace/shop",
                false,
                1,
            )
            .unwrap()
            .id;
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker, session).unwrap();
        let task = store
            .create_task("Release the shop", "/workspace/shop")
            .unwrap()
            .id;
        store.transition_task(task, TaskState::Ready).unwrap();
        store.assign_task(task, session).unwrap();
        store.set_queen_grants(true, 1).unwrap();
        Hive {
            store,
            worker,
            session,
            task,
        }
    }

    /// Only a merge at an exact head and a named workflow run, written so the
    /// text can be matched exactly.
    #[test]
    fn a_go_allows_only_an_exact_merge_or_a_workflow_run() {
        let sha = "48118de230481b96d1b39b134e4c2c5cfb947866";
        let squash = format!(
            "gh pr merge 12 --squash --delete-branch --repo owner/app --match-head-commit {sha}"
        );
        for (command, kind) in [
            (MERGE, GoCommandKind::Merge),
            (squash.as_str(), GoCommandKind::Merge),
            ("gh workflow run deploy.yml", GoCommandKind::Deploy),
            (
                "gh workflow run deploy.yml --ref main -f environment=production --repo owner/app",
                GoCommandKind::Deploy,
            ),
        ] {
            assert_eq!(go_command_kind(command).unwrap(), kind, "{command}");
        }
        let refused = [
            String::new(),
            "gh pr merge 207 --merge".to_owned(),
            "gh pr merge 207 --merge --match-head-commit 48118de2".to_owned(),
            format!("gh pr merge 207 --merge --admin --match-head-commit {sha}"),
            format!("gh pr merge 207 --merge --auto --match-head-commit {sha}"),
            format!("gh pr merge 207 --match-head-commit {sha}"),
            format!("gh pr merge 207 --merge --squash --match-head-commit {sha}"),
            format!("gh pr merge 207 208 --merge --match-head-commit {sha}"),
            format!("gh pr merge 207 --merge --match-head-commit {sha} && rm -rf /"),
            format!("gh pr merge 207  --merge --match-head-commit {sha}"),
            format!(
                "gh pr merge 207 --merge --match-head-commit {}",
                sha.to_uppercase()
            ),
            "gh workflow run".to_owned(),
            "gh workflow run --ref main deploy.yml".to_owned(),
            "gh workflow run deploy.yml --json".to_owned(),
            "gh workflow run deploy.yml -f reason='a release'".to_owned(),
            "gh workflow run deploy.yml -f =x".to_owned(),
            "gh release create v1.0.0".to_owned(),
            "./scripts/release.sh".to_owned(),
            "gh workflow run deploy.yml\nrm -rf /".to_owned(),
        ];
        for command in refused {
            assert!(
                matches!(
                    go_command_kind(&command),
                    Err(TaskStoreError::GoCommandRefused { .. })
                ),
                "{command}"
            );
        }
    }

    /// Queen's GO records her message and its command together, and the
    /// command runs once, in that session, without a card. It is never the
    /// operator's own decision (ADR 0179).
    #[test]
    fn queens_go_lets_its_command_run_once_in_that_session() {
        let hive = hive();
        let (message, kind) = hive
            .store
            .send_queen_go(hive.task, hive.worker, "Reviewed. Go ahead.", MERGE, 10)
            .unwrap();
        assert_eq!(kind, GoCommandKind::Merge);
        assert!(
            message
                .body
                .starts_with("Reviewed. Go ahead.\n\nSWARM ALLOWS THIS COMMAND ONCE")
        );
        assert!(message.body.contains(MERGE));
        assert_eq!(hive.store.task_messages(hive.task).unwrap().len(), 1);

        assert_eq!(
            hive.store
                .live_operator_command_grant(hive.worker, MERGE)
                .unwrap(),
            None,
            "Queen's GO is not the operator's decision"
        );
        assert_eq!(
            hive.store
                .live_command_grant(hive.worker, "gh pr merge 207 --merge")
                .unwrap(),
            None,
            "only the exact text"
        );
        let grant = hive
            .store
            .live_command_grant(hive.worker, MERGE)
            .unwrap()
            .unwrap();
        assert_eq!(
            grant.source,
            CommandGrantSource::QueenGo(message.id.clone())
        );
        assert_eq!(grant.script, None);
        assert!(hive.store.spend_command_grant(&grant.source).unwrap());
        assert!(
            !hive.store.spend_command_grant(&grant.source).unwrap(),
            "once"
        );
        assert_eq!(
            hive.store.live_command_grant(hive.worker, MERGE).unwrap(),
            None
        );
    }

    /// A GO allows nothing while Queen may not grant command cards, for a
    /// worker with no session, or for anyone but the task's worker, and then
    /// records no message either.
    #[test]
    fn a_go_allows_nothing_queen_could_not_grant() {
        let hive = hive();
        hive.store.set_queen_grants(false, 2).unwrap();
        assert!(matches!(
            hive.store
                .send_queen_go(hive.task, hive.worker, "Go ahead.", MERGE, 10),
            Err(TaskStoreError::QueenGoNeedsQueenGrants)
        ));
        hive.store.set_queen_grants(true, 3).unwrap();

        let other = hive
            .store
            .create_worker(
                "Other",
                ProviderKind::ClaudeCode,
                "/workspace/other",
                false,
                1,
            )
            .unwrap()
            .id;
        assert!(matches!(
            hive.store
                .send_queen_go(hive.task, other, "Go ahead.", MERGE, 10),
            Err(TaskStoreError::QueenGoWorkerNotRunning)
        ));
        hive.store
            .bind_worker_session(other, WorkerSessionId::new())
            .unwrap();
        assert!(matches!(
            hive.store
                .send_queen_go(hive.task, other, "Go ahead.", MERGE, 10),
            Err(TaskStoreError::QueenMessageRecipientNotAssigned)
        ));
        assert!(matches!(
            hive.store
                .send_queen_go(hive.task, hive.worker, "Go ahead.", "gh pr merge 207", 10),
            Err(TaskStoreError::GoCommandRefused { .. })
        ));
        assert!(hive.store.task_messages(hive.task).unwrap().is_empty());
        assert_eq!(
            hive.store.live_command_grant(hive.worker, MERGE).unwrap(),
            None
        );
    }

    /// A GO's command ends with the session it named and with its task.
    #[test]
    fn a_go_command_ends_with_its_session_or_its_task() {
        let first = hive();
        first
            .store
            .send_queen_go(first.task, first.worker, "Go ahead.", MERGE, 10)
            .unwrap();
        assert!(first.store.release_worker_session(first.session).unwrap());
        first
            .store
            .bind_worker_session(first.worker, WorkerSessionId::new())
            .unwrap();
        assert_eq!(
            first.store.live_command_grant(first.worker, MERGE).unwrap(),
            None,
            "a later session does not inherit it"
        );

        let second = hive();
        second
            .store
            .send_queen_go(second.task, second.worker, "Go ahead.", MERGE, 10)
            .unwrap();
        second
            .store
            .transition_task(second.task, TaskState::Abandoned)
            .unwrap();
        assert_eq!(
            second
                .store
                .live_command_grant(second.worker, MERGE)
                .unwrap(),
            None
        );
    }

    fn clock() -> i64 {
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap()
    }

    /// Hands the fixture's task in for review, dated 100 seconds ago, so a GO
    /// sent now falls after it and a later hand-in after the GO. Swarm dates
    /// a move by the clock, in whole seconds.
    fn in_review(hive: &Hive) {
        hive.store
            .transition_task(hive.task, TaskState::Active)
            .unwrap();
        hive.store
            .transition_task(hive.task, TaskState::Review)
            .unwrap();
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = occurred_at - 100 WHERE task_id = ?1",
                [hive.task.to_string()],
            )
            .unwrap();
    }

    /// Whether the Review is Queen's, read the four ways that must agree:
    /// its next move, what wakes her, her limit, and the "reviewed work
    /// without evidence" alarm.
    fn queens(hive: &Hive, now: i64) -> bool {
        let owner = hive.store.get_task(hive.task).unwrap().next_move_owner;
        // The store has one connection; it is released before the next call.
        let (woken, late) = {
            let connection = hive.store.connection().unwrap();
            (
                crate::queen_conductor::queen_wake_task_ids(&connection, now)
                    .unwrap()
                    .contains(&hive.task.to_string()),
                crate::queen_limits::late_queen_work(&connection, now + 86_400)
                    .unwrap()
                    .iter()
                    .any(|work| work.task_id == hive.task),
            )
        };
        for candidate in hive
            .store
            .reviewed_work_without_evidence_candidates(now + 86_400, 60)
            .unwrap()
        {
            hive.store
                .record_reviewed_work_without_evidence_attention(&candidate, now + 86_400, 60)
                .unwrap();
        }
        let alarmed = hive
            .store
            .current_coordinator_attention(now + 86_400)
            .unwrap()
            .iter()
            .any(|attention| {
                attention.kind == "reviewed_work_without_evidence_attention"
                    && attention.task_id == Some(hive.task)
            });
        let hers = owner == swarm_domain::NextMoveOwner::Queen;
        assert_eq!(
            (woken, late, alarmed),
            (hers, hers, hers),
            "her wake, her limit and the alarm agree with the next move ({owner:?})"
        );
        hers
    }

    /// ⚠️ AN APPROVED REVIEW STAYED HERS (ADR 0254). After her GO the merge
    /// and its report are the worker's, yet the Review named her. On
    /// 2026-12-11, 109 of her runs finished incomplete over a Review she had
    /// approved whose merge had not run, since a Review takes no hold.
    #[test]
    fn her_go_hands_a_review_to_its_worker_until_it_reports() {
        let hive = hive();
        in_review(&hive);
        let now = clock();
        assert!(queens(&hive, now), "the premise: a Review is hers to judge");

        let (go, _) = hive
            .store
            .send_queen_go(hive.task, hive.worker, "GO, squash.", MERGE, now - 50)
            .unwrap();
        assert!(!queens(&hive, now), "her GO hands it to its worker");
        let claims = hive.store.claim_task_messages(now).unwrap();
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].message.message_id, go.id);
        hive.store
            .finish_task_message(&claims[0], crate::TaskMessageResult::Delivered, now)
            .unwrap();
        assert!(!queens(&hive, now), "and it stays the worker's once read");
        hive.store
            .message_queen_from_worker(hive.task, hive.worker, "Merged as abc123.", None, now - 40)
            .unwrap();
        assert!(queens(&hive, now), "the worker's report hands it back");

        hive.store
            .send_queen_go(hive.task, hive.worker, "GO again.", MERGE, now - 30)
            .unwrap();
        assert!(!queens(&hive, now), "a later GO hands it over again");
        in_review(&hive);
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = ?2
                 WHERE task_id = ?1 AND sequence = (SELECT MAX(sequence) FROM task_activity WHERE task_id = ?1)",
                rusqlite::params![hive.task.to_string(), now - 10],
            )
            .unwrap();
        assert!(
            queens(&hive, now),
            "handed in again after the GO, it is hers to judge again"
        );
    }

    /// Her GO counts only while it stands: the worker's answer to a return
    /// she sent after it, her withdrawal of an undelivered GO, or the task
    /// going to another worker makes the Review hers again (ADR 0254).
    #[test]
    fn her_go_stops_counting_when_answered_withdrawn_or_reassigned() {
        let answered = hive();
        in_review(&answered);
        let now = clock();
        answered
            .store
            .send_queen_go(answered.task, answered.worker, "GO.", MERGE, now - 50)
            .unwrap();
        let request = answered
            .store
            .return_review_to_worker(answered.task, "The head moved. Which one?", now - 40)
            .unwrap();
        assert!(!queens(&answered, now), "a return keeps it the worker's");
        answered
            .store
            .message_queen_from_worker(
                answered.task,
                answered.worker,
                "New head abc123, checks running.",
                Some(&request.id),
                now - 30,
            )
            .unwrap();
        assert!(
            queens(&answered, now),
            "the answer after her GO is hers to judge"
        );

        let withdrawn = hive();
        in_review(&withdrawn);
        let (go, _) = withdrawn
            .store
            .send_queen_go(withdrawn.task, withdrawn.worker, "GO.", MERGE, now - 50)
            .unwrap();
        assert!(!queens(&withdrawn, now));
        assert!(
            withdrawn
                .store
                .reconcile_task_message(&go.id, None, false, "Not yet: CI is red", now - 40)
                .unwrap()
        );
        assert!(queens(&withdrawn, now), "a withdrawn GO hands nothing over");

        let moved = hive();
        in_review(&moved);
        moved
            .store
            .send_queen_go(moved.task, moved.worker, "GO.", MERGE, now - 50)
            .unwrap();
        let other = moved
            .store
            .create_worker(
                "Shop 2",
                ProviderKind::ClaudeCode,
                "/workspace/shop",
                false,
                2,
            )
            .unwrap()
            .id;
        moved
            .store
            .bind_worker_session(other, WorkerSessionId::new())
            .unwrap();
        moved
            .store
            .assign_task_to_worker(moved.task, other)
            .unwrap();
        assert_eq!(
            moved.store.get_task(moved.task).unwrap().state,
            TaskState::Review
        );
        assert!(
            queens(&moved, now),
            "a GO to the worker it left is no GO to the one it went to"
        );
    }

    /// Queen's plain message to the fixture's worker.
    fn says(
        hive: &Hive,
        body: &str,
        needs_answer: Option<bool>,
        at: i64,
    ) -> Result<TaskMessage, TaskStoreError> {
        hive.store.send_queen_worker_message(
            hive.task,
            hive.worker,
            WorkerMessagePurpose::AssignedTask,
            body,
            needs_answer,
            at,
        )
    }

    /// ⚠️ A REQUEST LEFT THE REVIEW HERS (ADR 0269). She asked for a read-back
    /// in a message, the worker owed it, and the Review named her for the
    /// whole wait. So she says which messages need an answer, and one that
    /// does hands the Review over exactly as her GO does.
    #[test]
    fn a_message_that_needs_an_answer_hands_a_review_to_its_worker() {
        let hive = hive();
        in_review(&hive);
        let now = clock();

        assert!(matches!(
            says(&hive, "Read the 14 languages back.", None, now - 60),
            Err(TaskStoreError::QueenMessageAnswerUnsaid)
        ));
        assert!(
            hive.store.task_messages(hive.task).unwrap().is_empty(),
            "a message that does not say is not sent"
        );

        let news = says(&hive, "The card ran. FYI.", Some(false), now - 55).unwrap();
        assert!(!news.needs_answer);
        assert!(queens(&hive, now), "news leaves the Review hers");

        let ask = says(&hive, "Read them back.", Some(true), now - 50).unwrap();
        assert!(ask.needs_answer);
        assert!(!queens(&hive, now), "the read-back is the worker's to make");
        says(&hive, "Also: the card is closed.", Some(false), now - 45).unwrap();
        assert!(!queens(&hive, now), "news after it does not take it back");

        hive.store
            .message_queen_from_worker(hive.task, hive.worker, "All 14 match.", None, now - 40)
            .unwrap();
        assert!(queens(&hive, now), "the worker's answer hands it back");
        assert_eq!(
            hive.store
                .task_messages(hive.task)
                .unwrap()
                .iter()
                .map(|message| message.needs_answer)
                .collect::<Vec<_>>(),
            [false, true, false, false],
            "and the history says which message needed one"
        );
    }

    /// Only a Review asks her to say. Other work already names who moves it,
    /// and a second opinion from Scout is no move on the task.
    #[test]
    fn only_a_review_asks_whether_a_message_needs_an_answer() {
        let hive = hive();
        let now = clock();
        hive.store
            .transition_task(hive.task, TaskState::Active)
            .unwrap();
        assert!(
            !says(&hive, "How far are you?", None, now)
                .unwrap()
                .needs_answer
        );
        hive.store
            .transition_task(hive.task, TaskState::Review)
            .unwrap();
        hive.store
            .transition_task(hive.task, TaskState::AwaitingRelease)
            .unwrap();
        assert!(
            !says(&hive, "Ship it tonight.", None, now)
                .unwrap()
                .needs_answer
        );
    }

    /// ⚠️ NOTHING FOLLOWED A WORKER THAT WENT QUIET ON HER GO (ADR 0269). The
    /// alarm read only reviews she had handed back, so on 2026-12-12 a merged
    /// Review named its worker for five hours and raised nothing.
    #[test]
    fn the_alarm_follows_a_worker_quiet_on_her_message() {
        let hive = hive();
        in_review(&hive);
        let now = clock();
        let quiet = |at: i64| hive.store.stale_owned_work_candidates(at, 0).unwrap();
        assert!(
            quiet(now + 86_400).is_empty(),
            "a Review of hers is not the worker's"
        );

        let (go, _) = hive
            .store
            .send_queen_go(hive.task, hive.worker, "GO, squash.", MERGE, now)
            .unwrap();
        assert!(
            quiet(now + 86_400).is_empty(),
            "a message still waiting to be delivered is not the worker's silence"
        );
        let claims = hive.store.claim_task_messages(now + 600).unwrap();
        hive.store
            .finish_task_message(&claims[0], crate::TaskMessageResult::Delivered, now + 600)
            .unwrap();
        let due = now + 600 + 30 * 60;
        assert!(
            quiet(due - 1).is_empty(),
            "half an hour from when it arrived, for checks still running"
        );
        let candidates = quiet(due);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].task_id, hive.task);
        assert_eq!(candidates[0].review_request_id.as_deref(), Some(&*go.id));
        assert!(
            hive.store
                .record_stale_owned_work_attention(
                    &candidates[0],
                    due,
                    0,
                    crate::BackgroundWorkReading::NoneVisible
                )
                .unwrap()
        );
        let alarmed = || {
            hive.store
                .current_coordinator_attention(due)
                .unwrap()
                .iter()
                .any(|row| row.kind == "stale_owned_work_attention")
        };
        assert!(alarmed(), "Queen sees the worker that stopped");
        assert!(quiet(due).is_empty(), "once for each message");

        hive.store
            .message_queen_from_worker(hive.task, hive.worker, "Merged.", None, due)
            .unwrap();
        assert!(!alarmed(), "and the answer clears it");
        assert!(quiet(due + 86_400).is_empty());
    }

    /// Her two hours on a Review start when the worker answers, not when she
    /// asked. Counted from her question, a Review answered later than that was
    /// past her limit the moment it came back.
    #[test]
    fn her_limit_starts_at_the_answer() {
        let hive = hive();
        in_review(&hive);
        let now = clock();
        says(&hive, "Read them back.", Some(true), now).unwrap();
        let answered = now + 5 * 3_600;
        hive.store
            .message_queen_from_worker(hive.task, hive.worker, "All match.", None, answered)
            .unwrap();
        hive.store
            .message_queen_from_worker(hive.task, hive.worker, "Any news?", None, answered + 60)
            .unwrap();
        let connection = hive.store.connection().unwrap();
        let late = crate::queen_limits::late_queen_work(&connection, now + 86_400).unwrap();
        assert_eq!(late.len(), 1);
        assert_eq!(late[0].untouched_since, answered, "the first answer");
    }

    /// A GO already out when this step runs keeps its Review its worker's, and
    /// no other message is read as a request.
    #[test]
    fn the_schema_step_counts_every_go_already_sent() {
        let hive = hive();
        in_review(&hive);
        let now = clock();
        says(&hive, "The card ran.", Some(false), now - 60).unwrap();
        hive.store
            .send_queen_go(hive.task, hive.worker, "GO.", MERGE, now - 50)
            .unwrap();
        {
            let mut connection = hive.store.connection().unwrap();
            connection
                .execute_batch("ALTER TABLE task_messages DROP COLUMN needs_answer;")
                .unwrap();
            let transaction = connection.transaction().unwrap();
            crate::messages::migrate_message_answers(&transaction, 262).unwrap();
            transaction.commit().unwrap();
        }
        assert_eq!(
            hive.store
                .task_messages(hive.task)
                .unwrap()
                .iter()
                .map(|message| message.needs_answer)
                .collect::<Vec<_>>(),
            [false, true]
        );
        assert!(!queens(&hive, now));
    }
}
