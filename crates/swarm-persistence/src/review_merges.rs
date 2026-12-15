//! Review work whose merge landed moves on by itself (ADR 0226).
//!
//! Finished work waits in Review for Queen's GO, and the merge that follows
//! accepts it (ADR 0224). Until now Queen then moved it to Awaiting release by
//! hand: 368 of her 1,026 such moves in the 30 days to 2026-12-08 were work
//! whose commits merged after the handoff. Swarm now makes that move.
//!
//! WHAT THIS WILL NOT DO:
//!
//! - **Only work handed off before its merge.** At least one recorded commit
//!   must have been off the default branch when it was reported. Work pushed
//!   straight onto the default branch was merged before anyone reviewed it, so
//!   its merge accepts nothing, and moving it stays Queen's.
//! - **Only when every recorded commit is on the default branch now.** The
//!   caller asks git. A squash leaves the recorded commits off it, so it counts
//!   only through a recorded commit that landed and carries their change, and
//!   only when that landed after the last handoff (ADR 0266). A rebase, or a
//!   squash nobody recorded, stays in Review for Queen: the safe direction.
//! - **Not while a review answer or a message to the worker is owed.** The
//!   move would cancel either, so the next pass looks again.
//! - **Documentation is not parked.** Its commits are marked as on the default
//!   branch, and the settle sweep completes it as nothing to deploy, as it does
//!   documentation merged before its report (ADR 0189). Squashed documentation
//!   is left to Queen: completing it would drop what it still owes, such as a
//!   write of the values it holds.

use rusqlite::{OptionalExtension as _, params};
use swarm_domain::{CommitSettlement, TaskActivityActor, TaskId, TaskState, commit_settlement};

use crate::{TaskStore, TaskStoreError};

/// The most Review tasks one pass reads, newest handoff first.
pub const MAX_REVIEW_MERGE_READS: usize = 64;

/// A Review task whose merge may have landed: its workspace, when it was last
/// handed off, and its recorded commits by whether its default branch held
/// them when they were reported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReviewMergeRead {
    pub task_id: TaskId,
    pub workspace: String,
    pub handed_off_at: i64,
    pub off_default_branch: Vec<String>,
    pub on_default_branch: Vec<String>,
}

/// How a Review task's merge landed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewLanding {
    /// The default branch holds each recorded commit.
    Merged,
    /// It holds a recorded squash that carries them.
    Squashed,
}

/// What recording a landed merge did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewMerge {
    /// Built code, now waiting in Awaiting release for its release.
    Parked,
    /// Documentation, marked as merged for the settle sweep to complete.
    MarkedMerged,
    /// Nothing: the task moved on, a commit is still off the default branch,
    /// or something it owes holds it until the next pass.
    Unchanged,
}

impl TaskStore {
    /// Review tasks handed off before their merge, whose merge to read.
    ///
    /// Only tasks whose every recorded commit was found and placed: a commit
    /// git could not place makes the merge unknowable, and the task stays
    /// Queen's.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn review_merge_reads(&self) -> Result<Vec<ReviewMergeRead>, TaskStoreError> {
        let connection = self.connection()?;
        let tasks = connection
            .prepare(
                "SELECT task.id, report.workspace,
                        COALESCE((SELECT max(handed.occurred_at) FROM task_activity handed
                                  WHERE handed.task_id = task.id AND handed.to_state = 'review'
                                    AND handed.kind = 'state_changed'), task.updated_at)
                 FROM tasks task
                 JOIN task_commit_reports report
                   ON report.task_id = task.id AND report.repository_state = 'read'
                 WHERE task.state = 'review' AND task.removed_at IS NULL
                   AND EXISTS (SELECT 1 FROM task_commits c
                               WHERE c.task_id = task.id AND c.on_default_branch = 0)
                   AND NOT EXISTS (SELECT 1 FROM task_commits c
                                   WHERE c.task_id = task.id
                                     AND (c.verdict != 'present' OR c.on_default_branch IS NULL))
                 ORDER BY report.reported_at DESC, task.id LIMIT ?1",
            )?
            .query_map(
                [i64::try_from(MAX_REVIEW_MERGE_READS).unwrap_or(i64::MAX)],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let mut reads = Vec::with_capacity(tasks.len());
        for (task_id, workspace, handed_off_at) in tasks {
            let Ok(task_id) = task_id.parse::<TaskId>() else {
                continue;
            };
            let commits = |on_default_branch: bool| {
                connection
                    .prepare(
                        "SELECT sha FROM task_commits
                         WHERE task_id = ?1 AND on_default_branch = ?2 ORDER BY sha",
                    )?
                    .query_map(params![task_id.to_string(), on_default_branch], |row| {
                        row.get::<_, String>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()
            };
            let off_default_branch = commits(false)?;
            let on_default_branch = commits(true)?;
            reads.push(ReviewMergeRead {
                task_id,
                workspace,
                handed_off_at,
                off_default_branch,
                on_default_branch,
            });
        }
        Ok(reads)
    }

    /// Records that `merged`, commits a Review task's default branch did not
    /// hold when they were reported, have landed on it now (ADR 0226), as
    /// themselves or in a squash (ADR 0266).
    ///
    /// When that leaves every recorded commit on the default branch, built code
    /// moves to Awaiting release, and documentation is marked as merged for the
    /// settle sweep. Otherwise nothing is written.
    ///
    /// # Errors
    /// Returns a persistence error, or a transition refusal other than the
    /// ones that wait for the next pass.
    pub fn record_review_merge(
        &self,
        task_id: TaskId,
        merged: &[String],
        landing: ReviewLanding,
        branch: &str,
    ) -> Result<ReviewMerge, TaskStoreError> {
        let Some(mut report) = self.task_commit_report(task_id)? else {
            return Ok(ReviewMerge::Unchanged);
        };
        for commit in &mut report.commits {
            if merged.contains(&commit.sha) {
                commit.on_default_branch = Some(true);
            }
        }
        if report.commits.is_empty()
            || report
                .commits
                .iter()
                .any(|commit| commit.on_default_branch != Some(true))
        {
            return Ok(ReviewMerge::Unchanged);
        }
        // A squash carries what the branch commits hold, so what landed says
        // what was built. A commit that only joined main onto the branch
        // reports no paths, and would leave the whole report unestablished.
        if landing == ReviewLanding::Squashed {
            report
                .commits
                .retain(|commit| !merged.contains(&commit.sha));
        }
        match commit_settlement(Some(&report)) {
            CommitSettlement::BuiltCode => {
                let note = match landing {
                    ReviewLanding::Merged => format!(
                        "Merged: every commit recorded for this task is now on {branch}, so it \
                         waits for its release (ADR 0226)."
                    ),
                    ReviewLanding::Squashed => format!(
                        "Merged: a squash on {branch} carries every commit recorded for this \
                         task, so it waits for its release (ADR 0266)."
                    ),
                };
                match self.transition_task_guarded(
                    task_id,
                    TaskState::AwaitingRelease,
                    &note,
                    None,
                    &TaskActivityActor::system(),
                    true,
                ) {
                    Ok(_) => Ok(ReviewMerge::Parked),
                    Err(
                        TaskStoreError::ReviewAnswerRequired
                        | TaskStoreError::MessageOwedToAssignee
                        | TaskStoreError::NotFound
                        | TaskStoreError::InvalidTransition { .. }
                        | TaskStoreError::TaskPrerequisite(
                            swarm_domain::TaskPrerequisiteError::Unresolved,
                        ),
                    ) => Ok(ReviewMerge::Unchanged),
                    Err(error) => Err(error),
                }
            }
            CommitSettlement::DocumentationOnly if landing == ReviewLanding::Squashed => {
                Ok(ReviewMerge::Unchanged)
            }
            CommitSettlement::DocumentationOnly => {
                let mut connection = self.connection()?;
                let transaction = connection.transaction()?;
                let in_review = transaction
                    .query_row(
                        "SELECT 1 FROM tasks WHERE id = ?1 AND state = 'review' AND removed_at IS NULL",
                        [task_id.to_string()],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if !in_review {
                    return Ok(ReviewMerge::Unchanged);
                }
                for sha in merged {
                    transaction.execute(
                        "UPDATE task_commits SET on_default_branch = 1
                         WHERE task_id = ?1 AND sha = ?2 AND on_default_branch = 0",
                        params![task_id.to_string(), sha],
                    )?;
                }
                transaction.commit()?;
                Ok(ReviewMerge::MarkedMerged)
            }
            CommitSettlement::NothingBuilt
            | CommitSettlement::DocumentationOffDefaultBranch
            | CommitSettlement::NotReported
            | CommitSettlement::Unestablished => Ok(ReviewMerge::Unchanged),
        }
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, NextMoveOwner, ProviderKind, TaskCommit, TaskId,
        TaskState, WorkerMessagePurpose, WorkerSessionId,
    };

    use super::{ReviewLanding, ReviewMerge};
    use crate::{MessageEnd, TaskStore};

    const CODE: &str = "1111111111111111111111111111111111111111";
    const MORE: &str = "2222222222222222222222222222222222222222";
    const JOIN: &str = "3333333333333333333333333333333333333333";

    fn commit(sha: &str, path: &str, on_default_branch: Option<bool>) -> TaskCommit {
        TaskCommit {
            sha: sha.to_owned(),
            verdict: CommitVerdict::Present,
            subject: "feat: the export page".into(),
            changed_paths: vec![path.to_owned()],
            found_in: None,
            on_default_branch,
        }
    }

    /// A worker's task handed off to Review with `commits` reported.
    fn in_review(commits: &[TaskCommit]) -> (TaskStore, TaskId) {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker("Builder", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store.create_task("The export page", "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store
            .record_task_commits(
                task.id,
                "/workspace",
                CommitRepositoryState::Read,
                commits,
                1_000,
            )
            .unwrap();
        store
            .transition_task_with_note(task.id, TaskState::Review, "Ready for review: PR #12.")
            .unwrap();
        (store, task.id)
    }

    fn read_ids(store: &TaskStore) -> Vec<TaskId> {
        store
            .review_merge_reads()
            .unwrap()
            .into_iter()
            .map(|read| read.task_id)
            .collect()
    }

    #[test]
    fn review_work_merged_after_its_handoff_waits_for_its_release() {
        let (store, task) = in_review(&[
            commit(CODE, "crates/app/src/export.rs", Some(false)),
            commit(MORE, "docs/export.md", Some(true)),
        ]);
        let reads = store.review_merge_reads().unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].task_id, task);
        assert_eq!(reads[0].workspace, "/workspace");
        assert_eq!(reads[0].off_default_branch, [CODE]);

        let moved = store
            .record_review_merge(
                task,
                &[CODE.to_owned()],
                ReviewLanding::Merged,
                "refs/remotes/origin/main",
            )
            .unwrap();
        assert_eq!(moved, ReviewMerge::Parked);
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::AwaitingRelease
        );
        assert!(read_ids(&store).is_empty(), "read once, then left alone");
    }

    /// Work pushed onto the default branch was merged before anyone reviewed
    /// it, and a commit still off it, or one git could not place, leaves the
    /// merge unknown: each stays Queen's.
    #[test]
    fn only_a_merge_that_landed_after_the_handoff_moves_review_work() {
        let (store, _) = in_review(&[commit(CODE, "crates/app/src/export.rs", Some(true))]);
        assert!(read_ids(&store).is_empty(), "pushed before review");

        let (store, task) = in_review(&[
            commit(CODE, "crates/app/src/export.rs", Some(false)),
            commit(MORE, "crates/app/src/menu.rs", Some(false)),
        ]);
        let moved = store
            .record_review_merge(
                task,
                &[CODE.to_owned()],
                ReviewLanding::Merged,
                "refs/remotes/origin/main",
            )
            .unwrap();
        assert_eq!(moved, ReviewMerge::Unchanged);
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Review);
        assert_eq!(read_ids(&store), [task], "asked again next pass");

        let mut unplaced = commit(MORE, "crates/app/src/menu.rs", None);
        unplaced.verdict = CommitVerdict::Unreachable;
        let (store, _) = in_review(&[
            commit(CODE, "crates/app/src/export.rs", Some(false)),
            unplaced,
        ]);
        assert!(read_ids(&store).is_empty(), "a commit git could not place");
    }

    /// Documentation merged after its handoff is finished with nothing to
    /// deploy, as documentation merged before its report is (ADR 0189).
    #[test]
    fn documentation_merged_after_its_handoff_is_completed_by_the_settle_sweep() {
        let (store, task) = in_review(&[commit(CODE, "docs/export.md", Some(false))]);
        assert!(
            store
                .settle_reviewed_work_without_deployment_page(2_000, None)
                .unwrap()
                .closed
                .is_empty(),
            "not before its merge"
        );
        let marked = store
            .record_review_merge(
                task,
                &[CODE.to_owned()],
                ReviewLanding::Merged,
                "refs/remotes/origin/main",
            )
            .unwrap();
        assert_eq!(marked, ReviewMerge::MarkedMerged);
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Review);
        assert_eq!(
            store
                .settle_reviewed_work_without_deployment_page(2_000, None)
                .unwrap()
                .closed,
            [task]
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Completed);
    }

    /// A squash counts as the merge of the code it carries (ADR 0266). Of
    /// documentation it does not: completing it would close over what the
    /// documentation still owes, such as a write of the values it holds.
    #[test]
    fn squashed_code_moves_on_and_squashed_documentation_stays_queens() {
        // The branch was joined with main once: a merge reports no paths.
        let mut join = commit(JOIN, "", Some(false));
        join.changed_paths.clear();
        let (store, task) = in_review(&[
            commit(CODE, "crates/app/src/export.rs", Some(false)),
            join.clone(),
            commit(MORE, "crates/app/src/export.rs", Some(true)),
        ]);
        let read = store.review_merge_reads().unwrap().remove(0);
        assert_eq!(read.off_default_branch, [CODE, JOIN]);
        assert_eq!(read.on_default_branch, [MORE], "the squash git is asked of");
        let handed_off_at: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT max(occurred_at) FROM task_activity
                 WHERE task_id = ?1 AND to_state = 'review'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(read.handed_off_at, handed_off_at);
        let squashed = |store: &TaskStore, task| {
            store
                .record_review_merge(
                    task,
                    &[CODE.to_owned(), JOIN.to_owned()],
                    ReviewLanding::Squashed,
                    "refs/remotes/origin/main",
                )
                .unwrap()
        };
        assert_eq!(squashed(&store, task), ReviewMerge::Parked);
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::AwaitingRelease
        );

        let (store, task) = in_review(&[
            commit(CODE, "docs/export.md", Some(false)),
            join,
            commit(MORE, "docs/export.md", Some(true)),
        ]);
        assert_eq!(squashed(&store, task), ReviewMerge::Unchanged);
        assert!(
            store
                .settle_reviewed_work_without_deployment_page(2_000, None)
                .unwrap()
                .closed
                .is_empty(),
            "nothing it recorded was marked merged"
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Review);
    }

    /// A move would cancel a message to the worker that it has not read, so
    /// the merge waits for the next pass (ADR 0150).
    #[test]
    fn a_message_owed_to_the_worker_holds_the_move_for_the_next_pass() {
        let (store, task) = in_review(&[commit(CODE, "crates/app/src/export.rs", Some(false))]);
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        store
            .send_task_message(
                task,
                MessageEnd::queen(),
                MessageEnd::worker(worker),
                "One question about the export page before I look.",
                1_500,
            )
            .unwrap();
        let held = store
            .record_review_merge(
                task,
                &[CODE.to_owned()],
                ReviewLanding::Merged,
                "refs/remotes/origin/main",
            )
            .unwrap();
        assert_eq!(held, ReviewMerge::Unchanged);
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Review);
        assert_eq!(read_ids(&store), [task]);
    }

    /// ADR 0297: Queen handed the review back, then sent a GO that needs an
    /// answer, and the worker answered the GO without naming the hand-back.
    /// Her GO replaced the hand-back, so the move is hers again and the merge
    /// moves the work on.
    #[test]
    fn a_hand_back_her_go_replaced_does_not_hold_merged_work() {
        let (store, task) = in_review(&[commit(CODE, "crates/app/src/export.rs", Some(false))]);
        let worker = store.get_task(task).unwrap().assigned_worker_id.unwrap();
        let session = WorkerSessionId::new();
        // Her question counts from the task's last entry to Review, which
        // the fixture stamps with the clock.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .cast_signed();
        let merge = |store: &TaskStore| {
            store
                .record_review_merge(
                    task,
                    &[CODE.to_owned()],
                    ReviewLanding::Merged,
                    "refs/remotes/origin/main",
                )
                .unwrap()
        };
        let hand_back = store
            .return_review_to_worker(task, "Hold the merge until the release.", now + 100)
            .unwrap();
        store
            .mark_task_message_delivered(&hand_back.id, session, now + 101)
            .unwrap();
        store
            .message_queen_from_worker(task, worker, "Holding, as asked.", None, now + 200)
            .unwrap();
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Worker,
            "a message that names nothing does not answer her hand-back"
        );
        assert_eq!(merge(&store), ReviewMerge::Unchanged);

        let go = store
            .send_queen_worker_message(
                task,
                worker,
                WorkerMessagePurpose::AssignedTask,
                "GO for PR #12.",
                Some(true),
                now + 300,
            )
            .unwrap();
        store
            .mark_task_message_delivered(&go.id, session, now + 301)
            .unwrap();
        assert_eq!(
            store.get_task(task).unwrap().next_move_owner,
            NextMoveOwner::Worker,
            "it owes the GO"
        );
        assert_eq!(
            merge(&store),
            ReviewMerge::Unchanged,
            "nothing settles on the worker's silence"
        );

        store
            .message_queen_from_worker(task, worker, "PR #12 merged.", None, now + 400)
            .unwrap();
        let answered = store.get_task(task).unwrap();
        assert_eq!(answered.next_move_owner, NextMoveOwner::Queen);
        assert!(answered.review_request_id.is_none(), "the GO replaced it");
        assert_eq!(merge(&store), ReviewMerge::Parked);
        assert_eq!(
            store.get_task(task).unwrap().state,
            TaskState::AwaitingRelease
        );
    }
}
