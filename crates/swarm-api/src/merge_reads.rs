//! When parked work merged, read from each workspace's own refs (ADR 0180).
//!
//! Swarm stores no merge time, and the stall alert needs one: a wait counted
//! from entering Awaiting Release alarms on work that has not merged yet,
//! which more than half of the measured stays had not.
//!
//! WHAT THIS WILL NOT DO:
//!
//! - **It never fetches.** It reads the refs the workspace already has. A
//!   stale ref only delays the row, and measured on this Hive a workspace's
//!   remote-tracking ref carried the merge within 15 minutes in 90% of stays.
//! - **It does not guess.** A workspace git cannot read, or a commit it cannot
//!   place, records nothing, so the next sweep asks again.
//! - **It sees a squash only through the commit that landed.** A squash
//!   leaves the branch commits off the default branch for good. A stay whose
//!   off-branch commits a recorded landed commit carries reads as merged, by
//!   the release sweep's own rule (`squash_carriers`, ADR 0251). A stay that
//!   recorded only its branch commits still reads as not merged.
//! - **It does not trust a deployment's words.** A stay is serving only when a
//!   production record names a commit git places after its merge (ADR 0216).
//!
//! The same refs move Review work whose merge landed after its handoff on to
//! Awaiting release (ADR 0226), with the same restraints: no fetch, no guess.
//! A squash counts there as it does here, when it landed after the last
//! handoff (ADR 0266); a rebase leaves the work in Review for Queen.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use swarm_domain::TaskCommitReport;
use swarm_persistence::{
    ReleaseWaitDeployment, ReleaseWaitMerge, ReviewLanding, ReviewMerge, ReviewMergeRead,
};

use crate::AppState;
use crate::released_tasks::squash_carriers;
use crate::runtime::git_output;

impl AppState {
    /// The release sweep: moves Review work whose merge landed on to Awaiting
    /// release (ADR 0226), records the parked work a pushed tag released, then
    /// when the work still parked merged, which the release-wait alert
    /// decides from (ADR 0180). One thread and one cadence, because all three
    /// read the same workspaces' refs. Merged work moves first, so a tag that
    /// already carries it releases it in the same pass.
    pub fn sweep_releases(&self) {
        self.move_merged_reviews();
        self.record_released_tasks();
        self.read_release_waits();
    }

    /// Moves each Review task handed off before its merge on to Awaiting
    /// release once its default branch holds every recorded commit, and marks
    /// merged documentation for the settle sweep (ADR 0226).
    ///
    /// Synchronous on purpose, like `record_released_tasks`: it runs git and
    /// holds a database connection, so its caller puts it on a blocking thread.
    pub fn move_merged_reviews(&self) {
        let Some(store) = self.task_store.as_ref() else {
            return;
        };
        let reads = match store.review_merge_reads() {
            Ok(reads) => reads,
            Err(error) => {
                tracing::warn!(%error, "could not list the Review work whose merge to read");
                return;
            }
        };
        let mut branches: HashMap<String, Option<String>> = HashMap::new();
        for read in reads {
            let workspace = Path::new(read.workspace.as_str());
            let branch = branches
                .entry(read.workspace.clone())
                .or_insert_with(|| default_branch(workspace))
                .clone();
            let Some(branch) = branch else {
                continue;
            };
            let landing = if all_merged(workspace, &branch, &read.off_default_branch) {
                ReviewLanding::Merged
            } else if squashed_after_handoff(workspace, &branch, &read) {
                ReviewLanding::Squashed
            } else {
                continue;
            };
            let named = branch.strip_prefix("refs/remotes/").unwrap_or(&branch);
            match store.record_review_merge(read.task_id, &read.off_default_branch, landing, named)
            {
                Ok(ReviewMerge::Parked) => {
                    tracing::info!(task = %read.task_id, "merged Review work now waits for its release");
                    self.control_room_notify.notify_waiters();
                }
                Ok(ReviewMerge::MarkedMerged) => {
                    tracing::info!(task = %read.task_id, "merged Review documentation is left to settle");
                    self.control_room_notify.notify_waiters();
                }
                Ok(ReviewMerge::Unchanged) => {}
                Err(error) => {
                    tracing::warn!(task = %read.task_id, %error, "could not record a Review task's merge");
                }
            }
        }
    }

    /// Reads the merge of every stay in Awaiting Release, and a bounded batch
    /// of ended ones, and records what git said.
    ///
    /// Synchronous on purpose, like `record_released_tasks`: it runs git and
    /// holds a database connection, so its caller puts it on a blocking thread.
    pub fn read_release_waits(&self) {
        let Some(store) = self.task_store.as_ref() else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let reads = match store.release_wait_reads(now) {
            Ok(reads) => reads,
            Err(error) => {
                tracing::warn!(%error, "could not list the stays whose merge to read");
                return;
            }
        };
        let mut branches: HashMap<String, Option<String>> = HashMap::new();
        let mut observed = Vec::with_capacity(reads.len());
        for read in reads {
            let workspace = Path::new(read.workspace.as_str());
            let branch = branches
                .entry(read.workspace.clone())
                .or_insert_with(|| default_branch(workspace))
                .clone();
            let Some(branch) = branch else {
                continue;
            };
            if let Some(merge) = merge_of_stay(workspace, &branch, &read.commits) {
                // Only a live stay can raise a row or a card, so only its
                // deployments are worth asking git about.
                let merge = if read.left_at.is_none() {
                    with_serving_deployment(workspace, merge, &read.deployments)
                } else {
                    merge
                };
                observed.push((read, merge));
            }
        }
        if let Err(error) = store.record_release_waits(&observed, now) {
            tracing::warn!(%error, "could not record when parked work merged");
        }
    }
}

/// The workspace's remote default branch: what `origin/HEAD` names, or
/// `origin/main` when that is not set.
pub(crate) fn default_branch(workspace: &Path) -> Option<String> {
    if let Some(head) = git_output(
        workspace,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .filter(|head| !head.is_empty())
    {
        return Some(head);
    }
    git_output(
        workspace,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "refs/remotes/origin/main",
        ],
    )
    .map(|_| "refs/remotes/origin/main".to_owned())
}

/// Where one commit stands against the default branch.
#[derive(Clone, Debug, Eq, PartialEq)]
enum CommitMerge {
    /// On the branch: the merge time and the commit that brought it.
    Merged(i64, String),
    /// Not on the branch.
    NotMerged,
}

/// When all of a stay's commits had merged, or that one has not. `None` when
/// git could not say.
///
/// A commit off the default branch has merged when a recorded commit on it
/// carries it as a squash (ADR 0251). The merge is then that commit's, which
/// is among the merges read here.
fn merge_of_stay(workspace: &Path, branch: &str, commits: &[String]) -> Option<ReleaseWaitMerge> {
    let merges = commits
        .iter()
        .map(|commit| merge_of_commit(workspace, branch, commit))
        .collect::<Option<Vec<_>>>()?;
    let landed = merges
        .iter()
        .map(|merge| matches!(merge, CommitMerge::Merged(..)))
        .collect::<Vec<_>>();
    if landed.contains(&false) {
        let shas = commits.iter().map(String::as_str).collect::<Vec<_>>();
        let carriers = squash_carriers(workspace, &shas, &landed);
        if landed
            .iter()
            .zip(&carriers)
            .any(|(landed, carrier)| !landed && carrier.is_none())
        {
            return Some(ReleaseWaitMerge::NotMerged);
        }
    }
    let mut latest: Option<(i64, String)> = None;
    for merge in merges {
        if let CommitMerge::Merged(merged_at, merge_commit) = merge
            && latest.as_ref().is_none_or(|(time, _)| merged_at > *time)
        {
            latest = Some((merged_at, merge_commit));
        }
    }
    let (merged_at, merge_commit) = latest?;
    Some(ReleaseWaitMerge::Merged {
        merged_at,
        merge_commit,
        served_by: None,
    })
}

/// The most commit names one deployment record is searched for.
const MAX_COMMITS_PER_DEPLOYMENT: usize = 4;

/// Names the production deployment that already carries a merged stay's
/// merge: the newest record naming a commit that the merge is part of
/// (ADR 0216).
///
/// A record's reference is free text, and its environment saying production
/// says where, not what. So a commit it names counts only when git places the
/// merge at or before it. A name git cannot read, such as a run number or
/// another repository's commit, counts for nothing.
fn with_serving_deployment(
    workspace: &Path,
    merge: ReleaseWaitMerge,
    deployments: &[ReleaseWaitDeployment],
) -> ReleaseWaitMerge {
    let ReleaseWaitMerge::Merged {
        merged_at,
        merge_commit,
        ..
    } = merge
    else {
        return merge;
    };
    let served_by = deployments
        .iter()
        .find(|deployment| {
            named_commits(&deployment.reference)
                .any(|named| is_ancestor(workspace, &merge_commit, named) == Some(true))
        })
        .map(|deployment| deployment.id.clone());
    ReleaseWaitMerge::Merged {
        merged_at,
        merge_commit,
        served_by,
    }
}

/// Whether git shows that the build a deployment `reference` names does not
/// hold all the work `report` recorded (ADR 0266).
///
/// This is the one case in which released work rightly goes on waiting. So it
/// answers true only when git can say so: the recorded work has merged, git
/// knows a commit the reference names, and that merge is in none of them. A
/// reference that names no build, or a merge git cannot see, is not that.
pub(crate) fn release_lacks_recorded_work(report: &TaskCommitReport, reference: &str) -> bool {
    let workspace = Path::new(report.workspace.as_str());
    let shas = report
        .commits
        .iter()
        .map(|commit| commit.sha.clone())
        .collect::<Vec<_>>();
    let Some(ReleaseWaitMerge::Merged { merge_commit, .. }) =
        default_branch(workspace).and_then(|branch| merge_of_stay(workspace, &branch, &shas))
    else {
        return false;
    };
    let held = named_commits(reference)
        .filter_map(|named| is_ancestor(workspace, &merge_commit, named))
        .collect::<Vec<_>>();
    !held.is_empty() && !held.contains(&true)
}

/// The commit names a reference carries: words of 7 to 40 hex digits. Hex
/// only, so none can be read as an option or a revision expression.
fn named_commits(reference: &str) -> impl Iterator<Item = &str> {
    reference
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| {
            (7..=40).contains(&word.len()) && word.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .take(MAX_COMMITS_PER_DEPLOYMENT)
}

/// When one commit reached the default branch, and the commit that brought it.
///
/// That is the first commit on the branch's first-parent line that contains
/// it: the merge commit of a merged pull request, or the commit itself when it
/// was pushed straight onto the line. Its committer time is the merge time.
///
/// `None` when git could not say.
fn merge_of_commit(workspace: &Path, branch: &str, commit: &str) -> Option<CommitMerge> {
    // A recorded commit is a hex name. Anything else could be read as an
    // option or a revision expression, and is not evidence of a merge.
    if !is_commit_name(commit) {
        return None;
    }
    if !is_ancestor(workspace, commit, branch)? {
        return Some(CommitMerge::NotMerged);
    }
    let line = git_output(
        workspace,
        &[
            "rev-list",
            "--first-parent",
            "--ancestry-path",
            &format!("{commit}..{branch}"),
        ],
    )?;
    // Newest first, so the last is the first on the line to contain it.
    let mut bringer = line
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(str::to_owned);
    if let Some(candidate) = bringer.as_deref() {
        // The commit was already on the line when its parent there contains
        // it: it was pushed onto the line rather than merged into it.
        let parents = git_output(workspace, &["show", "-s", "--format=%P", candidate])?;
        let on_line = match parents.split_whitespace().next() {
            Some(first_parent) => is_ancestor(workspace, commit, first_parent)?,
            None => false,
        };
        if on_line {
            bringer = None;
        }
    }
    let bringer = bringer.unwrap_or_else(|| commit.to_owned());
    let shown = git_output(workspace, &["show", "-s", "--format=%H %ct", &bringer])?;
    let (sha, time) = shown.split_once(' ')?;
    Some(CommitMerge::Merged(
        time.trim().parse().ok()?,
        sha.to_owned(),
    ))
}

/// Whether a squash that landed after the task's last handoff carries all of
/// its recorded work (ADR 0266).
///
/// ⚠️ THE TIME IS THE GUARD. A task can ship in parts: its first two pull
/// requests are merged and recorded, and it is handed off again for the GO on
/// a third, whose commits may not be recorded yet. Every commit it recorded has
/// landed, and moving it on would take the third out of Queen's sight. What
/// landed before the last handoff is not what that handoff asked about. Of 28
/// reviews with a landed commit on 2026-12-12, this let 25 go and held the one
/// such task, with 2 that were handed off a minute after their merge.
fn squashed_after_handoff(workspace: &Path, branch: &str, read: &ReviewMergeRead) -> bool {
    let commits = read
        .off_default_branch
        .iter()
        .chain(&read.on_default_branch)
        .cloned()
        .collect::<Vec<_>>();
    matches!(
        merge_of_stay(workspace, branch, &commits),
        Some(ReleaseWaitMerge::Merged { merged_at, .. }) if merged_at >= read.handed_off_at
    )
}

/// Whether `name` is a commit name: 7 to 64 hex digits, so it cannot be read
/// as an option or a revision expression.
fn is_commit_name(name: &str) -> bool {
    (7..=64).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `branch` holds every one of `commits` now. False the moment git
/// cannot say, or a name is not a commit name: neither is a merge.
fn all_merged(workspace: &Path, branch: &str, commits: &[String]) -> bool {
    !commits.is_empty()
        && commits.iter().all(|commit| {
            is_commit_name(commit) && is_ancestor(workspace, commit, branch) == Some(true)
        })
}

/// Whether `ancestor` is an ancestor of `descendant`. `None` when git failed.
fn is_ancestor(workspace: &Path, ancestor: &str, descendant: &str) -> Option<bool> {
    let status = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .output()
        .ok()?
        .status;
    match status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use swarm_persistence::{ReleaseWaitDeployment, ReleaseWaitMerge};

    use super::{
        CommitMerge, default_branch, merge_of_commit, merge_of_stay, with_serving_deployment,
    };

    /// A real repository with a real remote, because every answer here is a
    /// fact about what git says. A stub would only repeat this author's
    /// expectations of git back to them.
    struct Repository {
        _root: tempfile::TempDir,
        checkout: PathBuf,
    }

    impl Repository {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let remote = root.path().join("remote.git");
            let checkout = root.path().join("checkout");
            run(
                root.path(),
                &[
                    "init",
                    "--quiet",
                    "--bare",
                    "-b",
                    "main",
                    remote.to_str().unwrap(),
                ],
            );
            run(
                root.path(),
                &["init", "--quiet", "-b", "main", checkout.to_str().unwrap()],
            );
            let repository = Self {
                _root: root,
                checkout,
            };
            repository.git(&["config", "user.email", "test@example.test"]);
            repository.git(&["config", "user.name", "Test"]);
            repository.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
            repository.commit("base", 1_000);
            repository.git(&["push", "--quiet", "origin", "main"]);
            repository
        }

        fn git(&self, arguments: &[&str]) -> String {
            run(&self.checkout, arguments)
        }

        fn git_at(&self, arguments: &[&str], time: i64) -> String {
            let date = format!("@{time} +0000");
            let output = Command::new("git")
                .arg("-C")
                .arg(&self.checkout)
                .args(arguments)
                .env("GIT_COMMITTER_DATE", &date)
                .env("GIT_AUTHOR_DATE", &date)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        }

        fn commit(&self, message: &str, time: i64) -> String {
            std::fs::write(self.checkout.join(message), message).unwrap();
            self.git(&["add", message]);
            self.git_at(&["commit", "--quiet", "-m", message], time);
            self.git(&["rev-parse", "HEAD"])
        }

        fn path(&self) -> &Path {
            &self.checkout
        }
    }

    fn run(directory: &Path, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(directory)
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A stay is served only by a production record naming a commit git
    /// places at or after its merge (ADR 0216). Measured 2026-12-07: one task's
    /// merge reached production in later deploys whose records named only the
    /// commits deployed, and it raised a release card eight times in a day.
    #[test]
    fn production_serves_a_merge_only_through_a_commit_that_carries_it() {
        let repository = Repository::new();
        repository.git(&["checkout", "--quiet", "-b", "feature"]);
        let head = repository.commit("work", 2_000);
        repository.git(&["checkout", "--quiet", "main"]);
        repository.git_at(
            &["merge", "--quiet", "--no-ff", "-m", "merge", "feature"],
            3_000,
        );
        let merge = repository.git(&["rev-parse", "HEAD"]);
        let later = repository.commit("later", 4_000);
        repository.git(&["checkout", "--quiet", "-b", "older", &format!("{merge}~1")]);
        let before = repository.commit("before", 2_500);
        repository.git(&["checkout", "--quiet", "main"]);

        let served_by = |references: &[&str]| {
            let deployments = references
                .iter()
                .enumerate()
                .map(|(index, reference)| ReleaseWaitDeployment {
                    id: format!("deployment-{index}"),
                    reference: (*reference).to_owned(),
                })
                .collect::<Vec<_>>();
            match with_serving_deployment(
                repository.path(),
                ReleaseWaitMerge::Merged {
                    merged_at: 3_000,
                    merge_commit: merge.clone(),
                    served_by: None,
                },
                &deployments,
            ) {
                ReleaseWaitMerge::Merged { served_by, .. } => served_by,
                ReleaseWaitMerge::NotMerged => panic!("a merged stay stays merged"),
            }
        };

        // A later deploy carries it, named in full or abbreviated, among other
        // words; so does a record naming the merge itself.
        assert_eq!(
            served_by(&[&format!(
                "swap 12345678901 serves main {later} (carries #9)"
            )]),
            Some("deployment-0".to_owned())
        );
        assert_eq!(
            served_by(&[&format!("main {}", &later[..8])]),
            Some("deployment-0".to_owned())
        );
        assert_eq!(
            served_by(&["release-9", &format!("#9, merged as {merge}")]),
            Some("deployment-1".to_owned()),
            "the first record that carries it"
        );
        // Never through a commit before the merge, the pull request's own head,
        // a commit beside it, a name git cannot place, or words alone.
        for reference in [
            format!("main {before}"),
            format!("pull request head {head}"),
            "main 0123456789abcdef0123456789abcdef01234567".to_owned(),
            "production, run 47919211716".to_owned(),
            "release-9".to_owned(),
        ] {
            assert_eq!(served_by(&[&reference]), None, "{reference}");
        }
        assert_eq!(
            with_serving_deployment(
                repository.path(),
                ReleaseWaitMerge::NotMerged,
                &[ReleaseWaitDeployment {
                    id: "deployment-0".to_owned(),
                    reference: format!("main {later}"),
                }],
            ),
            ReleaseWaitMerge::NotMerged,
            "work that has not merged is never served"
        );
    }

    #[test]
    fn a_merged_pull_request_is_dated_by_its_merge_commit() {
        let repository = Repository::new();
        repository.git(&["checkout", "--quiet", "-b", "feature"]);
        let work = repository.commit("work", 2_000);
        repository.git(&["checkout", "--quiet", "main"]);
        repository.commit("meanwhile", 2_500);
        repository.git_at(
            &["merge", "--quiet", "--no-ff", "-m", "merge", "feature"],
            3_000,
        );
        let merge = repository.git(&["rev-parse", "HEAD"]);
        repository.commit("after", 4_000);
        repository.git(&["push", "--quiet", "origin", "main"]);
        repository.git(&["fetch", "--quiet", "origin"]);

        let branch = default_branch(repository.path()).unwrap();
        assert_eq!(branch, "refs/remotes/origin/main");
        assert_eq!(
            merge_of_commit(repository.path(), &branch, &work[..12]),
            Some(CommitMerge::Merged(3_000, merge)),
            "the merge, not the commit's own time or a later commit's"
        );
    }

    #[test]
    fn a_commit_pushed_onto_the_line_is_dated_by_itself() {
        let repository = Repository::new();
        let direct = repository.commit("direct", 2_000);
        repository.commit("after", 3_000);
        repository.git(&["push", "--quiet", "origin", "main"]);
        let branch = default_branch(repository.path()).unwrap();
        assert_eq!(
            merge_of_commit(repository.path(), &branch, &direct),
            Some(CommitMerge::Merged(2_000, direct.clone()))
        );
        let tip = repository.git(&["rev-parse", "HEAD"]);
        assert_eq!(
            merge_of_commit(repository.path(), &branch, &tip),
            Some(CommitMerge::Merged(3_000, tip)),
            "the branch tip itself"
        );
    }

    #[test]
    fn work_the_remote_branch_does_not_carry_is_not_merged() {
        let repository = Repository::new();
        let first = repository.commit("first", 2_000);
        let branch = default_branch(repository.path()).unwrap();
        assert_eq!(
            merge_of_commit(repository.path(), &branch, &first),
            Some(CommitMerge::NotMerged)
        );
        repository.git(&["push", "--quiet", "origin", "main"]);
        let later = repository.commit("later", 3_000);
        assert_eq!(
            merge_of_stay(repository.path(), &branch, &[first.clone(), later]),
            Some(ReleaseWaitMerge::NotMerged),
            "one commit not on the branch means the stay has not merged"
        );
        assert_eq!(
            merge_of_stay(repository.path(), &branch, std::slice::from_ref(&first)),
            Some(ReleaseWaitMerge::Merged {
                merged_at: 2_000,
                merge_commit: first,
                served_by: None,
            })
        );
    }

    /// A worker records its branch commits at handoff and the squash after the
    /// merge (ADR 0251). On 2026-12-11, 43 of one repository's 46 live stays
    /// read as not merged that way, 42 of them with their squash recorded.
    #[test]
    fn a_squash_merged_stay_is_merged_through_its_recorded_squash() {
        let repository = Repository::new();
        repository.git(&["checkout", "--quiet", "-b", "feature"]);
        let first = repository.commit("first", 2_000);
        let second = repository.commit("second", 2_100);
        repository.git(&["checkout", "--quiet", "main"]);
        repository.commit("meanwhile", 2_500);
        repository.git(&["merge", "--quiet", "--squash", "feature"]);
        repository.git_at(&["commit", "--quiet", "-m", "squash"], 3_000);
        let squash = repository.git(&["rev-parse", "HEAD"]);
        repository.commit("after", 4_000);
        repository.git(&["push", "--quiet", "origin", "main"]);
        let branch = default_branch(repository.path()).unwrap();

        assert_eq!(
            merge_of_stay(
                repository.path(),
                &branch,
                &[first.clone(), second.clone(), squash.clone()]
            ),
            Some(ReleaseWaitMerge::Merged {
                merged_at: 3_000,
                merge_commit: squash.clone(),
                served_by: None,
            }),
            "dated by the squash that landed, not by the branch commits"
        );
        assert_eq!(
            merge_of_stay(repository.path(), &branch, &[first.clone(), second.clone()]),
            Some(ReleaseWaitMerge::NotMerged),
            "with no landed commit recorded, nothing on the branch carries them"
        );

        // Pushed to the branch after the squash: it never reached main.
        repository.git(&["checkout", "--quiet", "feature"]);
        let late = repository.commit("late", 5_000);
        repository.git(&["checkout", "--quiet", "main"]);
        assert_eq!(
            merge_of_stay(repository.path(), &branch, &[first, second, late, squash]),
            Some(ReleaseWaitMerge::NotMerged),
            "a branch commit the squash did not carry holds the stay back"
        );
    }

    #[test]
    fn what_git_cannot_read_records_nothing() {
        let repository = Repository::new();
        let branch = default_branch(repository.path()).unwrap();
        assert_eq!(merge_of_commit(repository.path(), &branch, "--all"), None);
        assert_eq!(merge_of_commit(repository.path(), &branch, "HEAD~1"), None);
        assert_eq!(
            merge_of_commit(repository.path(), &branch, "0123456789abcdef0123"),
            None,
            "an unknown commit is not a commit that has not merged"
        );
        let nowhere = tempfile::tempdir().unwrap();
        assert_eq!(default_branch(nowhere.path()), None);
    }

    /// A Review task handed off with the commit of `branch_name`, made in
    /// `repository` and not yet on its default branch.
    fn review_of_branch(
        store: &swarm_persistence::TaskStore,
        repository: &Repository,
        branch_name: &str,
    ) -> swarm_domain::TaskId {
        use swarm_domain::{
            CommitRepositoryState, CommitVerdict, ProviderKind, TaskCommit, TaskState,
            WorkerSessionId,
        };
        repository.git(&["switch", "--quiet", "-c", branch_name, "main"]);
        let sha = repository.commit(branch_name, 2_000);
        repository.git(&["switch", "--quiet", "main"]);
        let workspace = repository.path().to_str().unwrap();
        let worker = store
            .create_worker(branch_name, ProviderKind::ClaudeCode, workspace, false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store.create_task(branch_name, workspace).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        let commit = TaskCommit {
            sha,
            verdict: CommitVerdict::Present,
            subject: branch_name.to_owned(),
            changed_paths: vec![format!("src/{branch_name}.rs")],
            found_in: None,
            on_default_branch: Some(false),
        };
        store
            .record_task_commits(
                task.id,
                workspace,
                CommitRepositoryState::Read,
                &[commit],
                2_000,
            )
            .unwrap();
        store
            .transition_task_with_note(task.id, TaskState::Review, "Ready for review.")
            .unwrap();
        task.id
    }

    /// A task whose pull request was squashed moves on once the squash is on
    /// the remote default branch, through the worker's own record of it. One
    /// handed off again after its squash asks about something else, so it
    /// stays in Review (ADR 0266).
    #[test]
    fn a_squash_after_the_handoff_moves_review_work_on_and_one_before_it_does_not() {
        use swarm_domain::{CommitRepositoryState, TaskState};
        let repository = Repository::new();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let shipped = review_of_branch(&store, &repository, "export");
        let asks_again = review_of_branch(&store, &repository, "menu");
        let state = crate::AppState::default().with_task_store(store.clone());
        let handed_off_at = store
            .review_merge_reads()
            .unwrap()
            .into_iter()
            .map(|read| read.handed_off_at)
            .max()
            .unwrap();

        for (task, branch, merged_at) in [
            (shipped, "export", handed_off_at + 60),
            (asks_again, "menu", handed_off_at - 3_600),
        ] {
            repository.git(&["merge", "--quiet", "--squash", branch]);
            repository.git_at(&["commit", "--quiet", "-m", "squash"], merged_at);
            let squash = repository.git(&["rev-parse", "HEAD"]);
            let report = store.task_commit_report(task).unwrap().unwrap();
            let mut commits = report.commits;
            let mut landed = commits[0].clone();
            landed.sha = squash;
            landed.on_default_branch = Some(true);
            commits.push(landed);
            store
                .record_task_commits(
                    task,
                    repository.path().to_str().unwrap(),
                    CommitRepositoryState::Read,
                    &commits,
                    merged_at,
                )
                .unwrap();
        }
        state.move_merged_reviews();
        assert_eq!(
            store.get_task(shipped).unwrap().state,
            TaskState::Review,
            "squashed on this machine only"
        );

        repository.git(&["push", "--quiet", "origin", "main"]);
        state.move_merged_reviews();
        assert_eq!(
            store.get_task(shipped).unwrap().state,
            TaskState::AwaitingRelease
        );
        assert_eq!(
            store.get_task(asks_again).unwrap().state,
            TaskState::Review,
            "it was handed off after that squash landed"
        );
    }

    /// The one partial record that still leaves accepted work waiting: git
    /// shows the build it names does not hold the recorded merge (ADR 0266).
    #[test]
    fn a_build_lacks_recorded_work_only_when_git_shows_it() {
        use swarm_domain::{CommitRepositoryState, CommitVerdict, TaskCommit, TaskCommitReport};
        let repository = Repository::new();
        let before = repository.commit("before", 2_000);
        let work = repository.commit("work", 3_000);
        let after = repository.commit("after", 4_000);
        repository.git(&["push", "--quiet", "origin", "main"]);
        let local = repository.commit("not pushed", 5_000);
        let report = |sha: &str| TaskCommitReport {
            task_id: swarm_domain::TaskId::new(),
            workspace: repository.path().to_str().unwrap().to_owned(),
            repository_state: CommitRepositoryState::Read,
            commits: vec![TaskCommit {
                sha: sha.to_owned(),
                verdict: CommitVerdict::Present,
                subject: "work".into(),
                changed_paths: vec!["src/work.rs".into()],
                found_in: None,
                on_default_branch: Some(true),
            }],
            reported_at: 4_500,
        };
        let lacks = |reference: &str| super::release_lacks_recorded_work(&report(&work), reference);

        assert!(lacks(&format!("main {before}")), "a build before the merge");
        assert!(!lacks(&format!("main {after}")), "a build that carries it");
        assert!(
            !lacks(&format!("was {before}, now {after}")),
            "one of the commits it names carries it"
        );
        for silent in [
            "run 47919211716",
            "main 0123456789abcdef0123456789abcdef01234567",
        ] {
            assert!(!lacks(silent), "nothing git can place: {silent}");
        }
        assert!(
            !super::release_lacks_recorded_work(&report(&local), &format!("main {before}")),
            "work that has not merged is not shown missing from a build"
        );
    }

    /// Review work moves on when a merge carrying its commits reaches the
    /// remote default branch, and not before. A squash nobody recorded carries
    /// none of them, so its task stays in Review for Queen (ADR 0226).
    #[test]
    fn review_work_moves_on_once_its_merge_reaches_the_remote_default_branch() {
        use swarm_domain::TaskState;
        let repository = Repository::new();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let merged = review_of_branch(&store, &repository, "export");
        let squashed = review_of_branch(&store, &repository, "menu");
        let state = crate::AppState::default().with_task_store(store.clone());

        state.move_merged_reviews();
        assert_eq!(store.get_task(merged).unwrap().state, TaskState::Review);

        repository.git(&[
            "merge",
            "--quiet",
            "--no-ff",
            "-m",
            "Merge export",
            "export",
        ]);
        state.move_merged_reviews();
        assert_eq!(
            store.get_task(merged).unwrap().state,
            TaskState::Review,
            "merged on this machine only"
        );

        repository.git(&["merge", "--quiet", "--squash", "menu"]);
        repository.git(&["commit", "--quiet", "-m", "Squash menu"]);
        repository.git(&["push", "--quiet", "origin", "main"]);
        state.move_merged_reviews();
        assert_eq!(
            store.get_task(merged).unwrap().state,
            TaskState::AwaitingRelease
        );
        assert_eq!(store.get_task(squashed).unwrap().state, TaskState::Review);
    }
}
