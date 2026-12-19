//! Started work waiting behind a busy worker goes to a free one (ADR 0315).
//!
//! The store names the started work that has waited long enough behind a busy
//! holder and binds nothing to it. This reads git in the holder's folder for
//! each, and returns to shared work the ones whose recorded commits are all on
//! a remote branch, whether or not a sibling is free now (ADR 0321). The
//! delivery pass ranks them with the rest of the shared work and hands them to
//! whoever comes to rest first.
//!
//! WHAT THIS WILL NOT DO:
//!
//! - **It never fetches.** Fetching writes to another worker's checkout while
//!   it works. A push moves the remote branch in the pushing checkout anyway.
//! - **It does not guess.** A commit git cannot place, or a local branch
//!   holding one whose tip is on no remote branch, keeps the task with its
//!   holder. The next pass asks again.
//! - **It does not hold shutdown.** It is a background service, which shutdown
//!   joins, so a pass is bounded: [`MAX_TASKS_PER_PASS`] tasks, every git call
//!   capped at five seconds, and no task started once it has run
//!   [`PASS_BUDGET`].

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::AppState;
use crate::workers::{default_branch, git};

/// The most tasks one pass reads git for. A few wait at a time: over seven
/// days, 249 waits of 99 minutes on average.
const MAX_TASKS_PER_PASS: usize = 10;

/// How long a pass starts new tasks for.
const PASS_BUDGET: Duration = Duration::from_secs(60);

impl AppState {
    /// One pass: hands on every started task waiting behind a busy holder
    /// whose recorded commits git shows pushed (ADR 0315).
    pub async fn hand_on_waiting_started_work(&self) {
        let Some(store) = self.task_store.as_ref() else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let waiting = match store.started_work_waiting_on_busy_holders(now) {
            Ok(waiting) => waiting,
            Err(error) => {
                tracing::warn!(%error, "could not list started work waiting behind a busy worker");
                return;
            }
        };
        let began = Instant::now();
        let mut moved = 0;
        for work in waiting.into_iter().take(MAX_TASKS_PER_PASS) {
            if began.elapsed() >= PASS_BUDGET {
                break;
            }
            let Some(branches) = pushed_branches(&work.workspace, &work.commits).await else {
                tracing::debug!(task = %work.task_id, "started work waits for its holder: git does not show its commits pushed");
                continue;
            };
            match store.hand_on_started_work(work.task_id, work.holder_id, &branches, now) {
                Ok(true) => {
                    moved += 1;
                    tracing::info!(
                        task = %work.task_id,
                        from = %work.holder_name,
                        ?branches,
                        "started work waiting behind a busy worker went back to shared work"
                    );
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(task = %work.task_id, %error, "could not hand on started work");
                }
            }
        }
        if moved > 0 {
            self.control_room_notify.notify_waiters();
            // A worker already resting is offered it now, not on the next tick.
            self.coordination_wakeup.notify_one();
        }
    }
}

/// The remote branches that hold the task's work, in short form, or `None`
/// when git cannot show every commit pushed.
///
/// Each local branch holding a recorded commit must have its tip on a remote
/// branch, so later work on it is pushed too. A commit on no local branch
/// must be on a remote branch itself. What the default branch already holds
/// is pushed and not named: the worker taking it has that branch.
pub(crate) async fn pushed_branches(workspace: &str, commits: &[String]) -> Option<Vec<String>> {
    let default = default_branch(workspace).await;
    let mut named = BTreeSet::new();
    for sha in commits {
        let local = refs_holding(workspace, sha, "refs/heads").await?;
        let tips = if local.is_empty() {
            vec![sha.clone()]
        } else {
            local
        };
        for tip in tips {
            let remote = refs_holding(workspace, &tip, "refs/remotes").await?;
            if remote.is_empty() {
                return None;
            }
            if default
                .as_ref()
                .is_some_and(|branch| remote.contains(branch))
            {
                continue;
            }
            // The remote branch of the same name where there is one; a commit
            // on no local branch names every remote branch that holds it.
            let same = tip
                .strip_prefix("refs/heads/")
                .and_then(|short| remote.iter().find(|branch| branch_named(branch, short)));
            match same {
                Some(branch) => {
                    named.insert(short_name(branch));
                }
                None => named.extend(remote.iter().map(|branch| short_name(branch))),
            }
        }
    }
    Some(named.into_iter().collect())
}

/// The refs under `prefix` whose history holds `commit`, by full name, without
/// a remote's `HEAD`. `None` when git cannot say, such as for a commit it does
/// not have, or within its five seconds.
async fn refs_holding(workspace: &str, commit: &str, prefix: &str) -> Option<Vec<String>> {
    let listed = git(
        workspace,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "--contains",
            commit,
            prefix,
        ],
    )
    .await?;
    Some(
        listed
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.ends_with("/HEAD"))
            .map(str::to_owned)
            .collect(),
    )
}

/// Whether the remote-tracking ref `branch` is some remote's `short`.
fn branch_named(branch: &str, short: &str) -> bool {
    branch
        .strip_prefix("refs/remotes/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, name)| name == short)
}

fn short_name(branch: &str) -> String {
    branch
        .strip_prefix("refs/remotes/")
        .unwrap_or(branch)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::pushed_branches;

    /// A real repository with a real remote: whether work is pushed is a
    /// fact git states, and a stub would only repeat what this author expects.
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
            repository.commit("base");
            repository.git(&["push", "--quiet", "origin", "main"]);
            repository
        }

        fn git(&self, arguments: &[&str]) -> String {
            run(&self.checkout, arguments)
        }

        fn commit(&self, name: &str) -> String {
            std::fs::write(self.checkout.join(name), name).unwrap();
            self.git(&["add", name]);
            self.git(&["commit", "--quiet", "-m", name]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn path(&self) -> &str {
            self.checkout.to_str().unwrap()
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

    /// ADR 0315: a branch whose tip is on the remote is pushed, and named.
    #[tokio::test]
    async fn a_pushed_branch_is_named_and_unpushed_work_is_not_pushed() {
        let repository = Repository::new();
        repository.git(&["switch", "--quiet", "-c", "feat/petal"]);
        let recorded = repository.commit("half");
        assert_eq!(
            pushed_branches(repository.path(), std::slice::from_ref(&recorded)).await,
            None,
            "committed, never pushed"
        );

        repository.git(&["push", "--quiet", "origin", "feat/petal"]);
        assert_eq!(
            pushed_branches(repository.path(), std::slice::from_ref(&recorded)).await,
            Some(vec!["origin/feat/petal".to_owned()])
        );

        // Later work on that branch, unrecorded and unpushed, keeps it too.
        repository.commit("more");
        assert_eq!(
            pushed_branches(repository.path(), std::slice::from_ref(&recorded)).await,
            None,
            "the branch's tip is not on the remote"
        );
        repository.git(&["push", "--quiet", "origin", "feat/petal"]);
        assert_eq!(
            pushed_branches(repository.path(), std::slice::from_ref(&recorded)).await,
            Some(vec!["origin/feat/petal".to_owned()])
        );

        assert_eq!(
            pushed_branches(
                repository.path(),
                &["0123456789abcdef0123456789abcdef01234567".to_owned()]
            )
            .await,
            None,
            "a commit git does not have"
        );
    }

    /// Work already on the default branch is pushed, and names nothing to
    /// fetch: the worker taking it has that branch.
    #[tokio::test]
    async fn work_on_the_default_branch_is_pushed_and_names_no_branch() {
        let repository = Repository::new();
        let recorded = repository.commit("merged");
        repository.git(&["push", "--quiet", "origin", "main"]);
        assert_eq!(
            pushed_branches(repository.path(), &[recorded]).await,
            Some(Vec::new())
        );
    }
}
