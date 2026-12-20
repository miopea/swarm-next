//! Where started work was pushed, read when Queen returns it to shared work
//! (ADR 0316), so that the worker that takes it can fetch it.
//!
//! - **It never fetches.** Fetching writes to another worker's checkout while
//!   it works. A push moves the remote branch in the pushing checkout anyway.
//! - **It does not guess.** A commit git cannot place, or a local branch
//!   holding one whose tip is on no remote branch, is not pushed work.

use std::collections::BTreeSet;

use crate::workers::{default_branch, git};

/// The remote branches that hold the task's work, in short form, or `None`
/// when git cannot show every commit pushed.
///
/// A recorded commit the remote default branch already holds is pushed, and
/// not named: the worker taking it has that branch. Every branch cut from the
/// default branch since holds it too, and none of them is the task's work, so
/// none is read.
///
/// For any other commit, each local branch holding it must have its tip on a
/// remote branch, so later work on it is pushed too. A commit on no local
/// branch must be on a remote branch itself.
pub(crate) async fn pushed_branches(workspace: &str, commits: &[String]) -> Option<Vec<String>> {
    let default = default_branch(workspace).await;
    let mut named = BTreeSet::new();
    for sha in commits {
        if let Some(branch) = &default
            && refs_holding(workspace, sha, "refs/remotes")
                .await?
                .contains(branch)
        {
            continue;
        }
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

    /// A branch whose tip is on the remote is pushed, and named.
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
            pushed_branches(repository.path(), std::slice::from_ref(&recorded)).await,
            Some(Vec::new())
        );

        // Dec 20: two merged tasks could not be returned, because 38 other
        // tasks' branches cut from main since held their commits and were
        // ahead of their upstream or had none.
        repository.git(&["switch", "--quiet", "-c", "feat/someone-else"]);
        repository.commit("their unpushed work");
        repository.git(&["switch", "--quiet", "main"]);
        assert_eq!(
            pushed_branches(repository.path(), std::slice::from_ref(&recorded)).await,
            Some(Vec::new()),
            "another task's branch holding merged work is not this task's work"
        );
    }
}
