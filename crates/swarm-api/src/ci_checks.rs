//! Reads CI for the check gate (ADR 0115), through git and the machine's own
//! `gh` login.
//!
//! The operator ruled on 2026-10-13 (decision 01a1378c) that a Hive reads CI
//! with "Its gh CLI login": the login that already reaches the operator's
//! private repositories, with nothing new for Swarm to hold. So this asks `gh
//! api` and stores nothing it was given.
//!
//! What counts as passing, and what the gate does with it, are domain rules
//! (`swarm_domain::classify_on_branch`, `gate_verdict`). This only finds the commits
//! CI ran on and reads what it said.

use std::path::Path;

use swarm_domain::{
    CheckRunReading, CiObservation, CiOutcome, StatusReading, classify_on_branch, combine_outcomes,
    commits_digest, no_checks_outcome, unanswered_cancellations,
};

use crate::AppState;
use crate::runtime::git_output;

/// How many pushed commits after a tip are tried when the tip itself has no
/// checks. CI usually runs only on the last commit of a push.
const DESCENDANTS_TRIED: usize = 20;
/// How many tasks one pass reads CI for.
const TASKS_PER_PASS: usize = 10;
/// How long one pass may keep starting tasks, so it ends soon after, whatever
/// GitHub is doing.
const PASS_SECONDS: u64 = 60;

/// CI as GitHub reports it for one commit.
pub(crate) trait CheckReader {
    /// The commit's check runs and statuses, or why they could not be read,
    /// in the operator's words.
    fn read(
        &self,
        repository: &str,
        sha: &str,
    ) -> Result<(Vec<CheckRunReading>, Vec<StatusReading>), String>;

    /// The checks `branch` requires, by rule set or branch protection. Empty
    /// when it requires none, and when that cannot be read, so every check
    /// counts then (ADR 0285).
    fn required(&self, repository: &str, branch: &str) -> Vec<String>;
}

/// Reads through `gh api`, as the machine's logged-in GitHub user.
pub(crate) struct GhCli;

impl GhCli {
    fn api<T: serde::de::DeserializeOwned>(path: &str, jq: &str) -> Result<T, String> {
        crate::gh_cli::gh_api(path, jq).map_err(|failure| failure.describe())
    }
}

impl CheckReader for GhCli {
    fn read(
        &self,
        repository: &str,
        sha: &str,
    ) -> Result<(Vec<CheckRunReading>, Vec<StatusReading>), String> {
        let listed: Vec<ListedRun> = Self::api(
            &format!("repos/{repository}/commits/{sha}/check-runs?per_page=100"),
            "[.check_runs[] | {id, name, status, conclusion, suite: .check_suite.id}]",
        )?;
        // ⚠️ A FAILED READ OF THE WORKFLOWS IS UNREADABLE CI, which says why,
        // not runs by name alone, where one workflow's pass could hide
        // another's failure without a word.
        let workflows: Vec<WorkflowRun> = Self::api(
            &format!("repos/{repository}/actions/runs?head_sha={sha}&per_page=100"),
            "[.workflow_runs[] | {suite: .check_suite_id, path}]",
        )?;
        let runs = with_workflows(listed, &workflows);
        let statuses = Self::api(
            &format!("repos/{repository}/commits/{sha}/status"),
            "[.statuses[] | {context, state}]",
        )?;
        Ok((runs, statuses))
    }

    fn required(&self, repository: &str, branch: &str) -> Vec<String> {
        // ⚠️ A FAILED READ IS NO REQUIREMENT, not a pass: every check counts.
        // Branch protection answers only an administrator, and 404 alike for
        // "none" and "not yours to see".
        let ruled: Vec<String> = Self::api(
            &format!("repos/{repository}/rules/branches/{branch}"),
            "[.[] | select(.type == \"required_status_checks\") | .parameters.required_status_checks[].context]",
        )
        .unwrap_or_default();
        let protected: Vec<String> = Self::api(
            &format!("repos/{repository}/branches/{branch}/protection/required_status_checks"),
            "[.contexts[]?, .checks[]?.context]",
        )
        .unwrap_or_default();
        let mut required = [ruled, protected].concat();
        required.sort();
        required.dedup();
        required
    }
}

/// One check run as GitHub lists it, with the check suite that holds it.
#[derive(serde::Deserialize)]
struct ListedRun {
    id: u64,
    name: String,
    status: String,
    conclusion: Option<String>,
    suite: Option<u64>,
}

/// One GitHub Actions workflow run: the check suite it made, and its file.
#[derive(serde::Deserialize)]
struct WorkflowRun {
    suite: u64,
    path: String,
}

/// Each run with the workflow whose run made its check suite (ADR 0285). A
/// run whose suite no workflow made, such as another app's, has none.
fn with_workflows(listed: Vec<ListedRun>, workflows: &[WorkflowRun]) -> Vec<CheckRunReading> {
    listed
        .into_iter()
        .map(|run| CheckRunReading {
            workflow: workflows
                .iter()
                .find(|workflow| Some(workflow.suite) == run.suite)
                .map(|workflow| workflow.path.clone()),
            id: run.id,
            name: run.name,
            status: run.status,
            conclusion: run.conclusion,
        })
        .collect()
}

/// `owner/name` for a GitHub remote, or `None` for anything else.
pub(crate) fn github_repository(remote: &str) -> Option<String> {
    let path = remote
        .strip_prefix("git@github.com:")
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))
        .or_else(|| remote.strip_prefix("https://github.com/"))?;
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let (owner, name) = path.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains('/'))
        .then(|| format!("{owner}/{name}"))
}

/// Reads CI for one task's recorded commits in `workspace`.
pub(crate) fn observe_ci(
    workspace: &Path,
    commits: &[String],
    reader: &dyn CheckReader,
    now: i64,
) -> CiObservation {
    let mut judged = Vec::new();
    let outcome = judge(workspace, commits, reader, now, &mut judged);
    CiObservation {
        commits: commits_digest(commits),
        judged,
        outcome,
        observed_at: now,
    }
}

fn judge(
    workspace: &Path,
    commits: &[String],
    reader: &dyn CheckReader,
    now: i64,
    judged: &mut Vec<String>,
) -> CiOutcome {
    let unreadable = |why: &str| CiOutcome::Unreadable {
        why: why.to_owned(),
    };
    let Some(repository) = git_output(workspace, &["remote", "get-url", "origin"])
        .and_then(|remote| github_repository(&remote))
    else {
        return unreadable("this repository has no GitHub remote named origin");
    };
    let mut full = Vec::new();
    for sha in commits {
        let Some(resolved) = git_output(
            workspace,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{sha}^{{commit}}"),
            ],
        ) else {
            return unreadable(&format!("commit {sha} is not in this repository"));
        };
        full.push(resolved);
    }
    // The tips of the work: commits no other recorded commit builds on.
    let tips: Vec<&String> = full
        .iter()
        .filter(|candidate| {
            !full.iter().any(|other| {
                other != *candidate
                    && git_output(
                        workspace,
                        &["merge-base", "--is-ancestor", candidate, other],
                    )
                    .is_some()
            })
        })
        .collect();
    let mut outcomes = Vec::new();
    for tip in tips {
        outcomes.push(judge_tip(workspace, &repository, tip, reader, now, judged));
    }
    combine_outcomes(outcomes)
}

fn judge_tip(
    workspace: &Path,
    repository: &str,
    tip: &str,
    reader: &dyn CheckReader,
    now: i64,
    judged: &mut Vec<String>,
) -> CiOutcome {
    let Some(branch) = pushed_branch(workspace, tip) else {
        judged.push(tip.to_owned());
        return CiOutcome::Pending {
            waiting: vec!["the push to GitHub".to_owned()],
        };
    };
    let after = git_output(
        workspace,
        &[
            "rev-list",
            "--reverse",
            "--ancestry-path",
            &format!("{tip}..{branch}"),
        ],
    )
    .unwrap_or_default();
    let candidates: Vec<String> = std::iter::once(tip.to_owned())
        .chain(after.lines().map(str::to_owned).take(DESCENDANTS_TRIED))
        .collect();
    let mut looked_at: usize = 0;
    for (place, candidate) in candidates.iter().enumerate() {
        match reader.read(repository, candidate) {
            Err(why) => {
                judged.push(candidate.clone());
                return CiOutcome::Unreadable { why };
            }
            Ok((runs, statuses)) if !runs.is_empty() || !statuses.is_empty() => {
                judged.push(candidate.clone());
                let later = answers_to_cancellations(
                    repository,
                    &runs,
                    &candidates[place + 1..],
                    reader,
                    judged,
                );
                let required = reader.required(
                    repository,
                    branch.strip_prefix("origin/").unwrap_or(&branch),
                );
                if let Some(outcome) = classify_on_branch(&runs, &statuses, &later, &required) {
                    return outcome;
                }
            }
            Ok(_) => {}
        }
        looked_at += 1;
    }
    judged.push(tip.to_owned());
    let made_at = git_output(workspace, &["show", "-s", "--format=%ct", tip])
        .and_then(|seconds| seconds.parse::<i64>().ok())
        .unwrap_or(0);
    no_checks_outcome(now - made_at, looked_at.saturating_sub(1))
}

/// The runs of the commits after a judged one, read while any of its cancelled
/// runs is unanswered, and no further (ADR 0285). A commit that cannot be read
/// ends the search: what stays unanswered holds, and the next pass reads again.
fn answers_to_cancellations(
    repository: &str,
    runs: &[CheckRunReading],
    after: &[String],
    reader: &dyn CheckReader,
    judged: &mut Vec<String>,
) -> Vec<Vec<CheckRunReading>> {
    let mut later = Vec::new();
    for commit in after {
        if unanswered_cancellations(runs, &later).is_empty() {
            break;
        }
        let Ok((next, _)) = reader.read(repository, commit) else {
            break;
        };
        if !next.is_empty() {
            judged.push(commit.clone());
        }
        later.push(next);
    }
    later
}

/// The remote-tracking branch carrying `sha`, preferring origin's default.
fn pushed_branch(workspace: &Path, sha: &str) -> Option<String> {
    let carrying = git_output(
        workspace,
        &[
            "branch",
            "--remotes",
            "--contains",
            sha,
            "--format=%(refname:short)",
        ],
    )?;
    let carrying: Vec<&str> = carrying
        .lines()
        .map(str::trim)
        .filter(|branch| {
            branch.starts_with("origin/") && *branch != "origin/HEAD" && *branch != "origin"
        })
        .collect();
    let default = git_output(
        workspace,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    );
    default
        .filter(|default| carrying.contains(&default.as_str()))
        .or_else(|| carrying.first().map(|branch| (*branch).to_owned()))
}

impl AppState {
    /// Reads CI for the tasks the check gate is waiting on, a bounded number
    /// per pass, and stores what it says.
    ///
    /// Synchronous on purpose, like the release sweep: git and `gh` are
    /// subprocesses and the store is rusqlite. Its caller puts it on a blocking
    /// thread.
    pub fn observe_task_ci(&self) {
        let Some(store) = self.task_store.as_ref() else {
            return;
        };
        let now = crate::unix_timestamp();
        let candidates = match store.ci_observation_candidates(now, TASKS_PER_PASS) {
            Ok(candidates) => candidates,
            Err(error) => {
                tracing::warn!(error = %error, "the check gate could not list work to read CI for");
                return;
            }
        };
        let started = std::time::Instant::now();
        for candidate in candidates {
            if started.elapsed() >= std::time::Duration::from_secs(PASS_SECONDS) {
                break;
            }
            let observed = observe_ci(
                Path::new(&candidate.workspace),
                &candidate.commits,
                &GhCli,
                now,
            );
            if let Err(error) = store.record_ci_observation(candidate.task_id, &observed) {
                tracing::warn!(error = %error, task_id = %candidate.task_id, "the check gate could not store a CI reading");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::process::Command;

    use super::*;

    struct Repository {
        _root: tempfile::TempDir,
        checkout: PathBuf,
    }

    impl Repository {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let checkout = root.path().join("checkout");
            Command::new("git")
                .args(["init", "--quiet", "--initial-branch=main"])
                .arg(&checkout)
                .status()
                .expect("git runs");
            let repository = Self {
                _root: root,
                checkout,
            };
            repository.git(&["config", "user.email", "test@example.invalid"]);
            repository.git(&["config", "user.name", "test"]);
            // Never contacted: a remote-tracking ref stands in for the push.
            repository.git(&["remote", "add", "origin", "git@github.com:acme/petal.git"]);
            repository
        }

        fn git(&self, arguments: &[&str]) -> String {
            git_output(&self.checkout, arguments).unwrap_or_default()
        }

        fn commit(&self, message: &str) -> String {
            std::fs::write(self.checkout.join("file"), message).unwrap();
            self.git(&["add", "file"]);
            self.git(&["commit", "--quiet", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn pushed_to(&self, sha: &str) {
            self.git(&["update-ref", "refs/remotes/origin/main", sha]);
        }
    }

    /// GitHub as a table: each commit's checks, or a reason it can't be read.
    #[derive(Default)]
    struct FakeGitHub {
        checks: HashMap<String, Vec<CheckRunReading>>,
        required: Vec<String>,
        failure: Option<String>,
        asked: RefCell<Vec<(String, String)>>,
    }

    impl CheckReader for FakeGitHub {
        fn read(
            &self,
            repository: &str,
            sha: &str,
        ) -> Result<(Vec<CheckRunReading>, Vec<StatusReading>), String> {
            self.asked
                .borrow_mut()
                .push((repository.to_owned(), sha.to_owned()));
            if let Some(why) = &self.failure {
                return Err(why.clone());
            }
            Ok((
                self.checks.get(sha).cloned().unwrap_or_default(),
                Vec::new(),
            ))
        }

        fn required(&self, _repository: &str, branch: &str) -> Vec<String> {
            assert_eq!(branch, "main", "asked by the branch's own name");
            self.required.clone()
        }
    }

    fn passed(name: &str) -> CheckRunReading {
        finished(name, "success")
    }

    fn finished(name: &str, conclusion: &str) -> CheckRunReading {
        CheckRunReading {
            id: 0,
            name: name.to_owned(),
            workflow: None,
            status: "completed".to_owned(),
            conclusion: Some(conclusion.to_owned()),
        }
    }

    /// The real thing, through this machine's gh login. Ignored by default:
    /// CI has no gh login, and a test that needs the network is not a unit
    /// test. Run with `--ignored` on a machine that has one.
    #[test]
    #[ignore = "reads real GitHub through this machine's gh login"]
    fn gh_cli_reads_this_repositorys_real_ci() {
        let (runs, _statuses) = GhCli
            .read(
                "miopea/swarm-next",
                "d9e716058daf6414266ae0e06857b9868fd7ce2d",
            )
            .expect("this machine's gh login reads swarm-next");
        assert_eq!(
            swarm_domain::classify_checks(&runs, &[]),
            Some(CiOutcome::Passed),
            "release 1.17.2's manifest commit passed all four checks: {runs:?}"
        );
        assert!(runs.iter().all(|run| run.id > 0), "{runs:?}");
        assert!(
            runs.iter().all(|run| run
                .workflow
                .as_deref()
                .is_some_and(|path| path.starts_with(".github/workflows/"))),
            "every one of these runs came from a workflow: {runs:?}"
        );
        let required = GhCli.required("miopea/swarm-next", "main");
        assert!(
            required.contains(&"rust".to_owned()) && required.contains(&"web".to_owned()),
            "main's branch protection requires rust and web: {required:?}"
        );
        assert_eq!(
            GhCli
                .read(
                    "miopea/no-such-repository-here",
                    "d9e716058daf6414266ae0e06857b9868fd7ce2d"
                )
                .err()
                .as_deref(),
            Some("this machine's gh login can't see that repository")
        );
    }

    /// GitHub names an Actions check run after its job alone, so each run is
    /// read with the workflow that made its check suite (ADR 0285).
    #[test]
    fn a_run_is_read_with_the_workflow_that_made_it() {
        let listed = |id, suite| ListedRun {
            id,
            name: "build".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("success".to_owned()),
            suite,
        };
        let workflows = [
            WorkflowRun {
                suite: 10,
                path: ".github/workflows/ios.yml".to_owned(),
            },
            WorkflowRun {
                suite: 20,
                path: ".github/workflows/android.yml".to_owned(),
            },
        ];
        let runs = with_workflows(
            vec![
                listed(1, Some(10)),
                listed(2, Some(20)),
                listed(3, Some(30)),
                listed(4, None),
            ],
            &workflows,
        );
        let read: Vec<_> = runs
            .iter()
            .map(|run| (run.id, run.workflow.as_deref()))
            .collect();
        assert_eq!(
            read,
            [
                (1, Some(".github/workflows/ios.yml")),
                (2, Some(".github/workflows/android.yml")),
                (3, None),
                (4, None),
            ]
        );
    }

    #[test]
    fn only_github_remotes_name_a_repository() {
        for remote in [
            "git@github.com:acme/petal.git",
            "ssh://git@github.com/acme/petal.git",
            "https://github.com/acme/petal",
            "https://github.com/acme/petal.git/",
        ] {
            assert_eq!(
                github_repository(remote).as_deref(),
                Some("acme/petal"),
                "{remote}"
            );
        }
        for remote in [
            "git@gitlab.com:acme/petal.git",
            "/srv/git/petal.git",
            "https://github.com/acme",
        ] {
            assert_eq!(github_repository(remote), None, "{remote}");
        }
    }

    /// ⚠️ CI USUALLY RUNS ONLY ON THE LAST COMMIT OF A PUSH. A task whose own
    /// commit was not that one is judged by the first pushed commit after it
    /// that CI did run on, never by an empty list read as "no CI".
    #[test]
    fn a_commit_ci_skipped_is_judged_by_the_pushed_commit_after_it() {
        let repository = Repository::new();
        let first = repository.commit("first");
        let task_tip = repository.commit("the task's tip");
        let later = repository.commit("someone else's, pushed with it");
        repository.pushed_to(&later);
        let github = FakeGitHub {
            checks: HashMap::from([(later.clone(), vec![passed("rust")])]),
            ..FakeGitHub::default()
        };

        let observed = observe_ci(
            &repository.checkout,
            &[first.clone(), task_tip.clone()],
            &github,
            2_000_000_000,
        );

        assert_eq!(observed.outcome, CiOutcome::Passed);
        assert_eq!(observed.judged, vec![later.clone()]);
        assert_eq!(observed.commits, commits_digest(&[first, task_tip.clone()]));
        assert_eq!(
            github.asked.borrow().as_slice(),
            &[
                ("acme/petal".to_owned(), task_tip),
                ("acme/petal".to_owned(), later)
            ],
            "only the tip and what came after it, never the commit beneath the tip"
        );
    }

    /// ⚠️ A RUN A NEWER PUSH CANCELLED IS JUDGED BY THAT PUSH (ADR 0285). Our
    /// repositories cancel a run on main when a newer push lands, and nobody
    /// runs it again, so it would have held its task for good. A cancelled run
    /// that no later commit ran still holds.
    #[test]
    fn a_run_a_newer_push_cancelled_is_judged_by_that_push() {
        let repository = Repository::new();
        let task_tip = repository.commit("the task's tip");
        let _skipped = repository.commit("a push CI skipped");
        let newer = repository.commit("the push that replaced it");
        let github = |newer_runs: Vec<CheckRunReading>| FakeGitHub {
            checks: HashMap::from([
                (
                    task_tip.clone(),
                    vec![finished("rust", "cancelled"), passed("web")],
                ),
                (newer.clone(), newer_runs),
            ]),
            ..FakeGitHub::default()
        };
        let read = |github: &FakeGitHub| {
            observe_ci(
                &repository.checkout,
                std::slice::from_ref(&task_tip),
                github,
                2_000_000_000,
            )
        };

        repository.pushed_to(&task_tip);
        assert_eq!(
            read(&github(Vec::new())).outcome,
            CiOutcome::Failed {
                failing: vec!["rust".to_owned()]
            },
            "nothing replaced it"
        );

        repository.pushed_to(&newer);
        let answered = github(vec![passed("rust")]);
        let observed = read(&answered);
        assert_eq!(observed.outcome, CiOutcome::Passed);
        assert_eq!(observed.judged, vec![task_tip.clone(), newer.clone()]);
        assert_eq!(
            answered.asked.borrow().len(),
            3,
            "the tip, the push CI skipped and the one that answered"
        );
        assert_eq!(
            read(&github(vec![finished("rust", "failure")])).outcome,
            CiOutcome::Failed {
                failing: vec!["rust".to_owned()]
            }
        );
    }

    /// A check the branch does not require holds nothing where it requires
    /// others that ran (ADR 0285).
    #[test]
    fn a_check_the_branch_does_not_require_holds_nothing() {
        let repository = Repository::new();
        let tip = repository.commit("the task's tip");
        repository.pushed_to(&tip);
        let github = |required: &[&str]| FakeGitHub {
            checks: HashMap::from([(
                tip.clone(),
                vec![passed("rust"), finished("UI strings drift", "failure")],
            )]),
            required: required.iter().map(|name| (*name).to_owned()).collect(),
            ..FakeGitHub::default()
        };
        let read = |github: &FakeGitHub| {
            observe_ci(
                &repository.checkout,
                std::slice::from_ref(&tip),
                github,
                2_000_000_000,
            )
            .outcome
        };
        assert_eq!(read(&github(&["rust"])), CiOutcome::Passed);
        assert_eq!(
            read(&github(&[])),
            CiOutcome::Failed {
                failing: vec!["UI strings drift".to_owned()]
            }
        );
    }

    #[test]
    fn unpushed_work_waits_and_unreadable_ci_says_why() {
        let repository = Repository::new();
        let base = repository.commit("base");
        repository.pushed_to(&base);
        let unpushed = repository.commit("not pushed yet");
        let github = FakeGitHub::default();
        let observed = observe_ci(
            &repository.checkout,
            std::slice::from_ref(&unpushed),
            &github,
            2_000_000_000,
        );
        assert_eq!(
            observed.outcome,
            CiOutcome::Pending {
                waiting: vec!["the push to GitHub".to_owned()]
            }
        );
        assert!(
            github.asked.borrow().is_empty(),
            "nothing to ask GitHub about yet"
        );

        repository.pushed_to(&unpushed);
        let signed_out = FakeGitHub {
            failure: Some("gh is not logged in on this machine".to_owned()),
            ..FakeGitHub::default()
        };
        assert_eq!(
            observe_ci(
                &repository.checkout,
                std::slice::from_ref(&unpushed),
                &signed_out,
                2_000_000_000
            )
            .outcome,
            CiOutcome::Unreadable {
                why: "gh is not logged in on this machine".to_owned()
            }
        );

        // Pushed long ago with no checks anywhere: a repository without CI.
        let quiet = observe_ci(
            &repository.checkout,
            &[unpushed],
            &FakeGitHub::default(),
            2_000_000_000,
        );
        assert!(
            matches!(quiet.outcome, CiOutcome::Unreadable { why } if why.contains("no CI ran"))
        );

        let elsewhere = observe_ci(
            &repository.checkout,
            &["0123456789abcdef0123456789abcdef01234567".to_owned()],
            &FakeGitHub::default(),
            2_000_000_000,
        );
        assert!(
            matches!(elsewhere.outcome, CiOutcome::Unreadable { why } if why.contains("is not in this repository"))
        );
    }
}
