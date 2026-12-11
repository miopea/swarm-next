//! A release closes the tickets it carried.
//!
//! ⚠️ THE STEP THIS REPLACES WAS ALWAYS GOING TO BE SKIPPED. The release
//! procedure ends with "record deployment evidence against any task this release
//! closes", nothing checked that it happened, and it was missed across several
//! releases -- most visibly on 2026-09-11, when the operator asked why three
//! tickets sat in Awaiting Release and two of them had been in people's hands
//! since v1.7.1 the day before.
//!
//! Awaiting Release completes ITSELF on a deployment record. So the missing
//! piece was never a state machine or a new tool to remember; it was that
//! nothing computed the answer `git tag --contains` already holds.
//!
//! WHAT THIS WILL NOT DO, and each restraint has a reason:
//!
//! - **Only Awaiting Release.** A deployment recorded against work still in
//!   Review does not close it -- that work has not been accepted yet -- and a
//!   sweep reaching into Review would be asserting acceptance nobody gave.
//! - **Only when the tag carries EVERY recorded commit.** Half-shipped work
//!   stays where a reader expects to find it. A branch commit a squash
//!   replaced counts as carried when the tag holds that squash and the two
//!   changes match (`carry_squashed_commits`); the record names it apart.
//! - **Only when the tagged commit is on a remote branch.** A tag that exists
//!   solely on this machine is not a release; it is somebody's afternoon.
//! - **It never says "running".** A tag proves the work was released. Whether a
//!   given machine is running it is a different claim needing a different check,
//!   and the reference says so in as many words.

use std::path::Path;
use std::process::Command;

use swarm_application::{
    is_release_tag, release_carrying_every_commit, release_deployment_reference,
};
use swarm_domain::{TaskCommit, TaskCommitReport};

use crate::AppState;
use crate::runtime::{git_output, patch_ids};

/// Where an automatic record says the work is.
///
/// DELIBERATELY NOT "production". Every deployment on this board written by a
/// person names a place they looked at and a version they read back. This one
/// looked at a tag. Reusing their word would make the two indistinguishable in
/// a list, and the weaker evidence would inherit the stronger reputation.
const RELEASE_ENVIRONMENT: &str = "release";

impl AppState {
    /// Records deployments for parked work that a tag now carries.
    ///
    /// Safe to run repeatedly: `record_task_deployment` is keyed on
    /// (task, environment, reference) and returns the earlier receipt rather
    /// than writing a second one. That matters more than it looks -- a task
    /// whose prerequisites are unresolved stays in Awaiting Release after a
    /// correct record, so this WILL see it again, and is supposed to.
    ///
    /// Synchronous on purpose: every call it makes blocks -- rusqlite and a git
    /// subprocess -- so it belongs on a blocking thread rather than pretending
    /// to yield. Its caller puts it on one.
    pub fn record_released_tasks(&self) {
        let Some(store) = self.task_store.as_ref() else {
            return;
        };
        let reports = match store.awaiting_release_commit_reports() {
            Ok(reports) => reports,
            Err(error) => {
                tracing::warn!(%error, "could not read work parked in Awaiting Release");
                return;
            }
        };
        let now = chrono::Utc::now().timestamp();
        for report in reports {
            let Some(Carried { tag, squashed }) = release_carrying(&report) else {
                continue;
            };
            let shas = report
                .commits
                .iter()
                .map(|commit| commit.sha.clone())
                .collect::<Vec<_>>();
            let reference = release_deployment_reference(&tag, &shas, &squashed, &report.workspace);
            match store.record_task_deployment(report.task_id, RELEASE_ENVIRONMENT, &reference, now)
            {
                Ok(_) => {
                    tracing::info!(task = %report.task_id, %tag, "a release carried this task");
                    self.control_room_notify.notify_waiters();
                }
                Err(error) => {
                    tracing::warn!(task = %report.task_id, %tag, %error, "a released task could not be recorded");
                }
            }
        }
    }
}

/// The release that carries all of a task's work.
#[derive(Debug, Eq, PartialEq)]
struct Carried {
    tag: String,
    /// Recorded branch commits no tag holds, which the release carries through
    /// the squash that replaced them on the default branch.
    squashed: Vec<String>,
}

/// The tag that carries all of this task's work, if one does.
///
/// Answers `None` the moment anything is unreadable. A workspace that has moved,
/// a commit that was rebased away, a git that failed -- none of those are
/// evidence of a release, and the cost of being wrong here is a ticket closed
/// against a release that does not contain it.
fn release_carrying(report: &TaskCommitReport) -> Option<Carried> {
    let workspace = Path::new(report.workspace.as_str());
    let mut tags_by_commit = Vec::with_capacity(report.commits.len());
    for commit in &report.commits {
        // Version order, so the first common tag is the release the work FIRST
        // reached people in rather than whichever one git happened to list.
        //
        // A RECORDED SHA NEEDS NO SHAPE CHECK, and this used to have one. The
        // worry was that `git tag --contains` has no `--` terminator, so a
        // stored value beginning with a dash would be read as an option. It is
        // not: `--contains` consumes the next argument as its VALUE. Measured
        // 2026-09-11 against git in this workspace -- `--sort=creatordate`,
        // `--merged`, `-n` and `-v1.8.0` each exit 129 with "malformed object
        // name", which arrives here as no output and therefore no release.
        // The guard was deleted rather than kept with a corrected comment: it
        // refused exactly what git refuses, and an ablation could not tell the
        // two apart.
        let listed = git_output(
            workspace,
            &["tag", "--sort=v:refname", "--contains", &commit.sha],
        )?;
        tags_by_commit.push(
            listed
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        );
    }
    let squashed = carry_squashed_commits(workspace, &report.commits, &mut tags_by_commit);
    let tag = release_carrying_every_commit(&tags_by_commit)?;
    is_pushed(workspace, &tag).then_some(Carried { tag, squashed })
}

/// The most recorded commits whose squash one pass reads.
///
/// A branch commit that has not landed is read against every recorded commit
/// beneath it and every squash, one diff each, every five minutes while the
/// task stays parked. Past this, the every-commit rule alone answers, and the
/// task waits as it always did.
const MAX_SQUASH_READ_COMMITS: usize = 16;

/// A recorded branch commit whose change from `base` is a landed squash's.
struct CarriedTip {
    tip: usize,
    base: String,
    squash: usize,
}

/// Lends a squash's tags to the recorded branch commits it replaced, and names
/// them. Which commits a squash replaced is `squash_carriers`, with a commit
/// that a release tag holds counted as landed. Only release tags split the
/// commits, so one held by a package tag alone is still read.
fn carry_squashed_commits(
    workspace: &Path,
    commits: &[TaskCommit],
    tags_by_commit: &mut [Vec<String>],
) -> Vec<String> {
    let shas = commits
        .iter()
        .map(|commit| commit.sha.as_str())
        .collect::<Vec<_>>();
    let released = tags_by_commit
        .iter()
        .map(|tags| tags.iter().any(|tag| is_release_tag(tag)))
        .collect::<Vec<_>>();
    let mut squashed = Vec::new();
    for (commit, squash) in squash_carriers(workspace, &shas, &released)
        .into_iter()
        .enumerate()
    {
        let Some(squash) = squash else {
            continue;
        };
        // Its squash's own tags, never another lent list: only released
        // commits are squashes, and only unreleased ones are written here.
        let lent = tags_by_commit[squash].clone();
        tags_by_commit[commit] = lent;
        squashed.push(shas[commit].to_owned());
    }
    squashed
}

/// For each recorded commit that has not landed, the recorded commit that has
/// landed and carries it as a squash; `None` for every other.
///
/// "Landed" is the caller's: held by a release tag for the release sweep, on
/// the default branch for the merge read (ADR 0251). One rule decides both,
/// so a squash cannot read as released and not merged.
///
/// ⚠️ A SQUASH LEAVES THE BRANCH COMMITS OFF THE DEFAULT BRANCH FOR GOOD. A
/// worker records its branch commits at handoff and the squash after the
/// merge, and `git tag --contains` will never list a release for the branch
/// commits. So the task waited for ever: on 2026-12-09, 16 of 46 parked tasks
/// recorded both, and one released in v1.32.1 had to be recorded by hand.
///
/// A commit that has not landed is carried by a recorded commit that has,
/// `squash`, when a recorded `tip` changed from some `base` exactly what
/// `squash` changed, and the commit lies between them: it is `tip` or an
/// ancestor of it, and not `base` or an ancestor of that. Two bases are read:
///
/// - `merge-base squash tip`, where the branch left the default branch;
/// - just before each recorded commit under `tip`. A branch cut from another
///   branch that was itself squashed has a merge-base below that other
///   branch's work, which the squash does not carry. The commit v1.32.1 left
///   waiting was one: its own change matched its squash, and its change since
///   the merge-base held a release's 3 more files.
///
/// Changes compare by `git patch-id --stable` read with NO CONTEXT LINES
/// (`-U0`): main moving between the branch's last join and the squash changes
/// the lines around a hunk and nothing else, and with context one such squash
/// of 4 identical files read as different. The reload guard compares squashes
/// the same way (`deployed_changes_squashed_upstream`), with context.
///
/// Fails closed. A branch commit the squash did not carry, pushed after it or
/// left under it, is not carried, and neither is any commit git cannot read.
/// It writes nothing to the workspace: every read is a diff or an ancestry.
pub(crate) fn squash_carriers(
    workspace: &Path,
    shas: &[&str],
    landed: &[bool],
) -> Vec<Option<usize>> {
    let mut carriers = vec![None; shas.len()];
    if shas.len() > MAX_SQUASH_READ_COMMITS || landed.len() != shas.len() {
        return carriers;
    }
    let (unlanded, squashes): (Vec<usize>, Vec<usize>) =
        (0..shas.len()).partition(|&index| !landed[index]);
    // Before any diff: a task with nothing to carry, or nothing to carry it,
    // costs no git process while it stays parked.
    if unlanded.is_empty() || squashes.is_empty() {
        return carriers;
    }
    let squash_changes = squashes
        .iter()
        .filter_map(|&squash| {
            let sha = shas[squash];
            change_id(workspace, &format!("{sha}^"), sha).map(|id| (squash, id))
        })
        .collect::<Vec<_>>();
    if squash_changes.is_empty() {
        return carriers;
    }
    let is_ancestor = |older: &str, newer: &str| ancestry(workspace, older, newer) == Some(true);
    let mut carried = Vec::new();
    for &tip in &unlanded {
        let tip_sha = shas[tip];
        let mut bases = unlanded
            .iter()
            .map(|&start| shas[start])
            .filter(|&start| start == tip_sha || is_ancestor(start, tip_sha))
            .map(|start| format!("{start}^"))
            .collect::<Vec<_>>();
        bases.extend(squash_changes.iter().filter_map(|(squash, _)| {
            git_output(workspace, &["merge-base", shas[*squash], tip_sha])
        }));
        for base in bases {
            let Some(change) = change_id(workspace, &base, tip_sha) else {
                continue;
            };
            if let Some((squash, _)) = squash_changes.iter().find(|(_, id)| *id == change) {
                carried.push(CarriedTip {
                    tip,
                    base,
                    squash: *squash,
                });
            }
        }
    }
    for &commit in &unlanded {
        let sha = shas[commit];
        carriers[commit] = carried
            .iter()
            .find(|carried| {
                // Below the base only on git's own "no": a failed read carries
                // nothing.
                (carried.tip == commit || is_ancestor(sha, shas[carried.tip]))
                    && ancestry(workspace, sha, &carried.base) == Some(false)
            })
            .map(|carried| carried.squash);
    }
    carriers
}

/// Whether `older` is `newer` or one of its ancestors, or `None` when git
/// cannot say.
///
/// ⚠️ NOT `git_output(...).is_some()`. `merge-base --is-ancestor` answers no
/// with exit 1 and fails with 128, and that reads both as `None`. Where a "no"
/// lends a release, a failed read would lend it too.
fn ancestry(workspace: &Path, older: &str, newer: &str) -> Option<bool> {
    let output = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(["merge-base", "--is-ancestor", older, newer])
        .output()
        .ok()?;
    match output.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

/// The patch id of everything `to` changed since `from`, read with no context
/// lines. `None` when git fails or the change is empty.
fn change_id(workspace: &Path, from: &str, to: &str) -> Option<String> {
    patch_ids(workspace, &["diff", "-U0", from, to])
        .and_then(|listing| listing.split_whitespace().next().map(ToOwned::to_owned))
}

/// Whether the tagged commit has left this machine.
///
/// ANY remote branch, not origin/main, for the same reason
/// `development_source_status` asks it that way: the property is whether this
/// survives losing the machine. Remote-tracking refs can be stale, which can
/// only withhold a record that is due -- the safe direction.
///
/// The ref is spelled in full so a tag name can never be read as an option.
fn is_pushed(workspace: &Path, tag: &str) -> bool {
    git_output(
        workspace,
        &[
            "branch",
            "--remotes",
            "--contains",
            &format!("refs/tags/{tag}"),
        ],
    )
    .is_some_and(|branches| !branches.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use swarm_domain::{
        CommitRepositoryState, CommitVerdict, TaskCommit, TaskCommitReport, TaskId,
    };

    use super::{Carried, ancestry, release_carrying};

    /// A real repository, because the question is what git says.
    ///
    /// ⚠️ A MOCK WOULD BE WORTHLESS HERE. Everything this function decides is a
    /// fact about `git tag --contains` and `git branch --remotes --contains` --
    /// which tags they list, in what order, and what they do with a commit no
    /// ref reaches. A fixture returning strings would only be testing the
    /// strings this author expected git to produce.
    struct Repository {
        _root: tempfile::TempDir,
        checkout: std::path::PathBuf,
    }

    impl Repository {
        fn git(&self, arguments: &[&str]) -> String {
            let output = Command::new("git")
                .arg("-C")
                .arg(&self.checkout)
                .args(arguments)
                .output()
                .expect("git runs");
            assert!(
                output.status.success(),
                "git {arguments:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        }

        fn commit(&self, message: &str) -> String {
            self.commit_file("file", message, message)
        }

        fn commit_file(&self, path: &str, contents: &str, message: &str) -> String {
            std::fs::write(self.checkout.join(path), contents).unwrap();
            self.git(&["add", path]);
            self.git(&["commit", "--quiet", "-m", message]);
            self.git(&["rev-parse", "--short=12", "HEAD"])
        }

        /// Squashes `branch` onto `main` as one new commit, as a squash merge
        /// on GitHub does, and answers that commit.
        fn squash_onto_main(&self, branch: &str) -> String {
            self.git(&["switch", "--quiet", "main"]);
            self.git(&["merge", "--squash", "--quiet", branch]);
            self.git(&["commit", "--quiet", "-m", "squash"]);
            self.git(&["rev-parse", "--short=12", "HEAD"])
        }

        fn release(&self, tag: &str) {
            self.git(&["switch", "--quiet", "main"]);
            self.git(&["tag", tag]);
            self.git(&["push", "--quiet", "origin", "main", "--tags"]);
            self.git(&["fetch", "--quiet", "origin"]);
        }
    }

    fn carried_tag(report: &TaskCommitReport) -> Option<String> {
        release_carrying(report).map(|carried| carried.tag)
    }

    /// Eight lines, so a change on line 3 sits inside line 6's diff context.
    fn notes(line_three: &str, line_six: &str) -> String {
        format!("1\n2\n{line_three}\n4\n5\n{line_six}\n7\n8\n")
    }

    /// A checkout with an `origin` it can actually push to, so "is this pushed"
    /// is answered by a remote-tracking ref rather than by a stub.
    fn repository() -> Repository {
        let root = tempfile::tempdir().unwrap();
        let origin = root.path().join("origin.git");
        let checkout = root.path().join("checkout");
        Command::new("git")
            .args(["init", "--quiet", "--bare", "--initial-branch=main"])
            .arg(&origin)
            .status()
            .expect("git runs");
        Command::new("git")
            .args(["init", "--quiet", "--initial-branch=main"])
            .arg(&checkout)
            .status()
            .expect("git runs");
        let repository = Repository {
            _root: root,
            checkout,
        };
        repository.git(&["config", "user.email", "test@example.invalid"]);
        repository.git(&["config", "user.name", "test"]);
        repository.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
        repository
    }

    fn report(checkout: &Path, shas: &[&str]) -> TaskCommitReport {
        TaskCommitReport {
            task_id: TaskId::new(),
            workspace: checkout.to_string_lossy().into_owned(),
            repository_state: CommitRepositoryState::Read,
            reported_at: 1_000,
            commits: shas
                .iter()
                .map(|sha| TaskCommit {
                    sha: (*sha).to_owned(),
                    verdict: CommitVerdict::Present,
                    subject: String::new(),
                    changed_paths: Vec::new(),
                    found_in: None,
                    on_default_branch: Some(true),
                })
                .collect(),
        }
    }

    /// THE CASE BEHIND IT: a worker records its branch commits at handoff and
    /// the squash after the merge. No tag will ever hold the branch commits, so
    /// the task waited in Awaiting Release for ever.
    #[test]
    fn branch_commits_a_squash_replaced_are_released_with_their_squash() {
        let repository = repository();
        repository.commit_file("notes", &notes("3", "6"), "base");
        repository.git(&["switch", "--quiet", "-c", "feature"]);
        let first = repository.commit_file("notes", &notes("3", "6 changed"), "first");
        let second = repository.commit_file("added", "new\n", "second");
        // Main moves after the branch left it, inside the branch hunk's context
        // but not in it: the squash then differs from the branch only there.
        repository.git(&["switch", "--quiet", "main"]);
        repository.commit_file("notes", &notes("3 moved", "6"), "main moves");
        let squash = repository.squash_onto_main("feature");
        let recorded = report(&repository.checkout, &[&first, &second, &squash]);

        assert_eq!(
            release_carrying(&recorded),
            None,
            "no release holds the squash yet"
        );

        repository.release("v1.0.0");
        assert_eq!(
            release_carrying(&recorded),
            Some(Carried {
                tag: "v1.0.0".to_owned(),
                squashed: vec![first, second],
            })
        );
    }

    #[test]
    fn a_branch_commit_its_squash_did_not_carry_still_waits() {
        let repository = repository();
        repository.commit_file("notes", &notes("3", "6"), "base");
        repository.git(&["switch", "--quiet", "-c", "feature"]);
        let merged = repository.commit_file("notes", &notes("3", "6 changed"), "merged");
        let squash = repository.squash_onto_main("feature");
        // Pushed to the branch after the squash: it never reached main.
        repository.git(&["switch", "--quiet", "feature"]);
        let late = repository.commit_file("added", "late\n", "late");
        repository.release("v1.0.0");

        assert_eq!(
            release_carrying(&report(&repository.checkout, &[&merged, &late, &squash])),
            None,
            "the late commit is in no release"
        );
        assert_eq!(
            release_carrying(&report(&repository.checkout, &[&merged, &squash])),
            Some(Carried {
                tag: "v1.0.0".to_owned(),
                squashed: vec![merged],
            }),
            "and without it the squash carries the rest"
        );
    }

    /// THE COMMIT v1.32.1 LEFT WAITING: cut from a release branch that main
    /// took as its own squash. Its merge-base with its squash is below that
    /// branch's work, so only its own change matches.
    #[test]
    fn a_branch_cut_from_a_squashed_branch_is_released_with_its_own_squash() {
        let repository = repository();
        repository.commit_file("notes", &notes("3", "6"), "base");
        repository.git(&["switch", "--quiet", "-c", "earlier"]);
        repository.commit_file("version", "2\n", "earlier work");
        repository.git(&["switch", "--quiet", "-c", "feature"]);
        let feature = repository.commit_file("notes", &notes("3", "6 changed"), "feature");
        repository.squash_onto_main("earlier");
        let squash = repository.squash_onto_main("feature");
        repository.release("v1.0.0");

        assert_eq!(
            release_carrying(&report(&repository.checkout, &[&feature, &squash])),
            Some(Carried {
                tag: "v1.0.0".to_owned(),
                squashed: vec![feature],
            })
        );
    }

    #[test]
    fn a_recorded_commit_below_what_the_squash_carried_still_waits() {
        let repository = repository();
        repository.commit_file("notes", &notes("3", "6"), "base");
        repository.git(&["switch", "--quiet", "-c", "feature"]);
        let below = repository.commit_file("notes", &notes("3", "6 changed"), "below");
        let carried = repository.commit_file("added", "new\n", "carried");
        // Main takes only the second commit's change.
        repository.git(&["switch", "--quiet", "main"]);
        repository.git(&["cherry-pick", &carried]);
        let squash = repository.git(&["rev-parse", "--short=12", "HEAD"]);
        repository.release("v1.0.0");

        assert_eq!(
            release_carrying(&report(&repository.checkout, &[&below, &carried, &squash])),
            None,
            "the first commit's change is in no release"
        );
        assert_eq!(
            release_carrying(&report(&repository.checkout, &[&carried, &squash])),
            Some(Carried {
                tag: "v1.0.0".to_owned(),
                squashed: vec![carried],
            })
        );
    }

    /// A package tag holds commits without releasing them (ADR 0213), so it
    /// must not stop a branch commit borrowing its squash's release.
    #[test]
    fn a_branch_commit_under_a_package_tag_is_still_carried_by_its_squash() {
        let repository = repository();
        repository.commit_file("notes", &notes("3", "6"), "base");
        repository.git(&["switch", "--quiet", "-c", "feature"]);
        let feature = repository.commit_file("notes", &notes("3", "6 changed"), "feature");
        repository.git(&["tag", "ui-v0.1.0"]);
        let squash = repository.squash_onto_main("feature");
        repository.release("v1.0.0");

        assert_eq!(
            release_carrying(&report(&repository.checkout, &[&feature, &squash])),
            Some(Carried {
                tag: "v1.0.0".to_owned(),
                squashed: vec![feature],
            })
        );
    }

    #[test]
    fn the_release_that_first_carried_every_commit_is_the_one_reported() {
        let repository = repository();
        let first = repository.commit("first");
        let second = repository.commit("second");
        repository.git(&["tag", "v1.7.1"]);
        repository.commit("third");
        repository.git(&["tag", "v1.8.0"]);
        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);

        assert_eq!(
            carried_tag(&report(&repository.checkout, &[&first, &second])).as_deref(),
            Some("v1.7.1"),
            "v1.7.1 carries both, and it shipped first"
        );
    }

    #[test]
    fn work_split_across_two_releases_waits_for_the_one_carrying_all_of_it() {
        let repository = repository();
        let early = repository.commit("early");
        repository.git(&["tag", "v1.7.1"]);
        let late = repository.commit("late");
        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);

        // The later commit is in no tag at all yet, so nothing carries the task.
        assert_eq!(
            carried_tag(&report(&repository.checkout, &[&early, &late])),
            None
        );

        repository.git(&["tag", "v1.8.0"]);
        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);
        assert_eq!(
            carried_tag(&report(&repository.checkout, &[&early, &late])).as_deref(),
            Some("v1.8.0")
        );
    }

    #[test]
    fn a_tag_that_never_left_this_machine_is_not_a_release() {
        // THE FAILURE THIS PREVENTS: somebody tags locally to try something, and
        // the board reports work as released that nobody outside this room can
        // install. Tagged is not shipped.
        let repository = repository();
        let only = repository.commit("only");
        repository.git(&["tag", "v9.9.9"]);

        assert_eq!(
            carried_tag(&report(&repository.checkout, &[&only])),
            None,
            "an unpushed tag must not close anything"
        );

        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);
        assert_eq!(
            carried_tag(&report(&repository.checkout, &[&only])).as_deref(),
            Some("v9.9.9"),
            "and pushing it is exactly what changes the answer"
        );
    }

    /// What `git tag --contains` lists is not all releases: a package publish
    /// tags the same commits (ADR 0213).
    #[test]
    fn a_pushed_package_tag_is_not_a_release() {
        let repository = repository();
        let only = repository.commit("only");
        repository.git(&["tag", "ui-v0.92.0"]);
        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);

        assert_eq!(
            carried_tag(&report(&repository.checkout, &[&only])),
            None,
            "a package tag must not close app work"
        );

        repository.git(&["tag", "v6.3.0"]);
        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);
        assert_eq!(
            carried_tag(&report(&repository.checkout, &[&only])).as_deref(),
            Some("v6.3.0")
        );
    }

    #[test]
    fn a_task_that_built_nothing_is_never_carried_by_a_release() {
        let repository = repository();
        repository.commit("only");
        repository.git(&["tag", "v1.0.0"]);
        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);

        assert_eq!(carried_tag(&report(&repository.checkout, &[])), None);
    }

    /// A stored SHA git cannot resolve reports no release, not every release.
    ///
    /// Covers the dash-leading case specifically, which is the one that would
    /// matter if `--contains` ever took its argument as an option instead of a
    /// value. It does not -- git exits 129 with "malformed object name" -- so
    /// this asserts the behaviour rather than a guard of ours, and it is here to
    /// notice if that ever changes.
    #[test]
    fn a_stored_sha_git_cannot_resolve_carries_nothing() {
        let repository = repository();
        repository.commit("only");
        repository.git(&["tag", "v1.0.0"]);
        repository.git(&["push", "--quiet", "origin", "main", "--tags"]);
        repository.git(&["fetch", "--quiet", "origin"]);

        for stored in ["--sort=creatordate", "-v1.0.0", "not-a-sha", ""] {
            assert_eq!(
                carried_tag(&report(&repository.checkout, &[stored])),
                None,
                "{stored:?} must carry nothing"
            );
        }
    }

    #[test]
    fn a_workspace_that_is_not_a_repository_carries_nothing() {
        let elsewhere = tempfile::tempdir().unwrap();
        assert_eq!(carried_tag(&report(elsewhere.path(), &["246e98ba"])), None);
    }

    /// A "no" from git lends a release below a squash's base, so a failed read
    /// must never look like one.
    #[test]
    fn ancestry_tells_a_no_from_a_failed_read() {
        let repository = repository();
        let root = repository.commit("root");
        let first = repository.commit("first");
        let second = repository.commit("second");
        let checkout = repository.checkout.as_path();

        assert_eq!(ancestry(checkout, &first, &second), Some(true));
        assert_eq!(ancestry(checkout, &second, &first), Some(false));
        assert_eq!(
            ancestry(checkout, &format!("{first}^"), &second),
            Some(true)
        );
        // A base just before a root commit names nothing, so git cannot say.
        assert_eq!(ancestry(checkout, &first, &format!("{root}^")), None);
        assert_eq!(ancestry(checkout, &"0".repeat(40), &second), None);
        let elsewhere = tempfile::tempdir().unwrap();
        assert_eq!(ancestry(elsewhere.path(), &first, &second), None);
    }
}
