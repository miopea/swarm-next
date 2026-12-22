//! Runs the operator's deployment hooks (ADR 0317).
//!
//! The store queues one run for each whole-task production deployment, and one
//! for finished work that built nothing and has a proof entry to file (ADR
//! 0322). This pass claims a run, picks the hook whose folder holds the task's
//! folder, runs its program in the task's folder and tells the store how it
//! went.
//! The hooks are in an operator's file (docs/deployment-hooks.md), read again
//! on every pass.
//!
//! WHAT A HOOK DOES NOT GET:
//!
//! - **The API's environment.** That holds the operator's token and every
//!   integration's secret. A hook gets `PATH`, `HOME` and the run's own
//!   variables, and fetches any key it needs itself.
//! - **A changed program.** Each hook names its program's SHA-256, and a
//!   program that no longer matches is not run. It may write to production
//!   under Swarm's name, so what runs is what the operator configured.
//! - **Unbounded time.** A run is stopped after [`HOOK_TIME_LIMIT`], a pass
//!   starts no run after [`PASS_BUDGET`] or past [`MAX_RUNS_PER_PASS`], so
//!   shutdown never waits long on this background service.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use swarm_persistence::{DeploymentHookRun, HookRunOutcome};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::AppState;
use crate::worker_description_ai::read_bounded;

/// The largest hooks file read.
const MAX_FILE_BYTES: u64 = 65_536;

/// The most hooks one file names.
const MAX_HOOKS: usize = 16;

/// The largest program whose digest is taken.
const MAX_PROGRAM_BYTES: u64 = 4 * 1024 * 1024;

/// How long one run may take before it is stopped.
const HOOK_TIME_LIMIT: Duration = Duration::from_secs(60);

/// How long a pass starts new runs for.
const PASS_BUDGET: Duration = Duration::from_secs(60);

/// The most runs one pass starts. Production deployments come a few an hour.
const MAX_RUNS_PER_PASS: usize = 5;

/// How much of what a hook prints is kept.
const MAX_OUTPUT_BYTES: usize = 16 * 1024;

/// The variables a hook gets from the API's own environment. Everything else
/// is cleared.
const PASSED_THROUGH: [&str; 3] = ["PATH", "HOME", "SWARM_DATABASE_PATH"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HooksFile {
    hooks: Vec<Hook>,
}

/// One hook: a program run for each production deployment of a task whose
/// folder is under `workspaces_under`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hook {
    name: String,
    workspaces_under: PathBuf,
    program: PathBuf,
    sha256: String,
    /// Whether the hook files what a person checks, so that a handoff in its
    /// folder must say what that is (ADR 0322).
    #[serde(default)]
    proof_entries: ProofEntries,
}

/// Which folders under a hook's own it files what people check for.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum ProofEntries {
    /// Every folder, or none.
    Everywhere(bool),
    /// Only these repositories, by the name of their folder.
    For(Vec<String>),
}

impl Default for ProofEntries {
    fn default() -> Self {
        Self::Everywhere(false)
    }
}

/// Whether a folder is a checkout of the repository: "petal", or "petal-2"
/// for another worker's.
fn is_checkout_of(folder: &str, repository: &str) -> bool {
    folder.strip_prefix(repository).is_some_and(|rest| {
        rest.is_empty()
            || rest.strip_prefix('-').is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })
    })
}

impl Hook {
    /// The name of a task's repository folder, directly under this hook's.
    fn repository<'a>(&self, workspace: &'a str) -> Option<&'a str> {
        Path::new(workspace)
            .strip_prefix(&self.workspaces_under)
            .ok()?
            .components()
            .next()?
            .as_os_str()
            .to_str()
    }

    /// Whether what people check on work in this folder goes to this hook.
    fn files_entries_for(&self, workspace: &str) -> bool {
        match &self.proof_entries {
            ProofEntries::Everywhere(kept) => *kept,
            ProofEntries::For(repositories) => self.repository(workspace).is_some_and(|folder| {
                repositories
                    .iter()
                    .any(|repository| is_checkout_of(folder, repository))
            }),
        }
    }
}

/// What the hooks file says.
enum Hooks {
    /// There is no file: no hook is set.
    None,
    Set(Vec<Hook>),
    /// The file is there and cannot be used. Runs wait until it can.
    Unusable(String),
}

impl Hooks {
    fn for_workspace(&self, workspace: &str) -> Option<&Hook> {
        let Self::Set(hooks) = self else {
            return None;
        };
        hooks
            .iter()
            .find(|hook| Path::new(workspace).starts_with(&hook.workspaces_under))
    }
}

/// Reads a small local file, so a tool call that asks about a folder can.
fn read_hooks(path: &Path) -> Hooks {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Hooks::None,
        Err(error) => return Hooks::Unusable(format!("it cannot be opened: {error}")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes) {
        return Hooks::Unusable(format!("it cannot be read: {error}"));
    }
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Hooks::Unusable(format!("it is larger than {MAX_FILE_BYTES} bytes"));
    }
    let file: HooksFile = match serde_json::from_slice(&bytes) {
        Ok(file) => file,
        Err(error) => return Hooks::Unusable(format!("it is not a hooks file: {error}")),
    };
    if file.hooks.len() > MAX_HOOKS {
        return Hooks::Unusable(format!("it names more than {MAX_HOOKS} hooks"));
    }
    for hook in &file.hooks {
        if let Some(why) = unusable(hook) {
            return Hooks::Unusable(format!("hook \"{}\" {why}", hook.name));
        }
    }
    Hooks::Set(file.hooks)
}

fn unusable(hook: &Hook) -> Option<&'static str> {
    if hook.name.trim().is_empty() || hook.name.chars().count() > 60 {
        Some("needs a name of 1 to 60 characters")
    } else if !hook.workspaces_under.is_absolute() || !hook.program.is_absolute() {
        Some("needs absolute paths for workspaces_under and program")
    } else if hook.sha256.len() != 64 || !hook.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some("needs the program's SHA-256 as 64 hexadecimal digits")
    } else if matches!(&hook.proof_entries, ProofEntries::For(names)
        if names.is_empty() || names.iter().any(|name| name.trim().is_empty() || name.contains('/')))
    {
        Some("needs proof_entries to be true, false or a list of folder names")
    } else {
        None
    }
}

impl AppState {
    /// Whether the hook for this folder files what a person checks (ADR 0322).
    /// A hooks file that cannot be used asks nothing of a handoff: it already
    /// holds every run, and says so in the log.
    pub(crate) fn keeps_proof_entries(&self, workspace: &str) -> bool {
        self.deployment_hooks_path.as_deref().is_some_and(|path| {
            read_hooks(path)
                .for_workspace(workspace)
                .is_some_and(|hook| hook.files_entries_for(workspace))
        })
    }

    /// The repository of a folder whose hook files what people check, but not
    /// for this repository.
    pub(crate) fn off_the_proof_board(&self, workspace: &str) -> Option<String> {
        let hooks = read_hooks(self.deployment_hooks_path.as_deref()?);
        let hook = hooks.for_workspace(workspace)?;
        (matches!(hook.proof_entries, ProofEntries::For(_)) && !hook.files_entries_for(workspace))
            .then(|| hook.repository(workspace).unwrap_or(workspace).to_owned())
    }

    /// One pass: runs the hooks that production deployments queued
    /// (ADR 0317).
    pub async fn run_deployment_hooks(&self) {
        let (Some(store), Some(path)) = (
            self.task_store.as_ref(),
            self.deployment_hooks_path.as_deref(),
        ) else {
            return;
        };
        let hooks = read_hooks(path);
        if let Hooks::Unusable(why) = &hooks {
            tracing::warn!(path = %path.display(), why, "deployment hooks wait: the hooks file cannot be used");
            return;
        }
        let began = Instant::now();
        let mut finished = 0;
        while finished < MAX_RUNS_PER_PASS && began.elapsed() < PASS_BUDGET {
            let run = match store.claim_deployment_hook_run(chrono::Utc::now().timestamp()) {
                Ok(Some(run)) => run,
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(%error, "could not claim a deployment hook run");
                    return;
                }
            };
            let outcome = match hooks.for_workspace(&run.workspace) {
                // Nothing shipped, and this hook files no proof entries.
                Some(hook)
                    if run.deployment.is_none() && !hook.files_entries_for(&run.workspace) =>
                {
                    HookRunOutcome::NoHook
                }
                Some(hook) => run_hook(hook, &run).await,
                None => HookRunOutcome::NoHook,
            };
            if !matches!(outcome, HookRunOutcome::NoHook) {
                tracing::info!(task = %run.task_id, run = run.id, attempt = run.attempt, ?outcome, "a deployment hook ran");
            }
            let now = chrono::Utc::now().timestamp();
            if let Err(error) = store.finish_deployment_hook_run(&run.id, &outcome, now) {
                tracing::warn!(task = %run.task_id, %error, "could not record a deployment hook run");
                return;
            }
            finished += 1;
        }
        if finished > 0 {
            self.control_room_notify.notify_waiters();
        }
    }
}

/// The hook's program, with the run's own variables and no others of ours.
fn command_for(hook: &Hook, run: &DeploymentHookRun, entry: Option<&String>) -> Command {
    let mut command = Command::new(&hook.program);
    command
        .current_dir(&run.workspace)
        .env_clear()
        .envs(
            PASSED_THROUGH
                .iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (*name, value))),
        )
        .env("SWARM_TASK_ID", run.task_id.to_string())
        .env("SWARM_TASK_WORKSPACE", &run.workspace)
        .env("SWARM_HOOK_ATTEMPT", run.attempt.to_string())
        .envs(entry.map(|entry| ("SWARM_PROOF_ENTRY", entry)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(deployment) = &run.deployment {
        command
            .env("SWARM_DEPLOYMENT_ID", &deployment.id)
            .env("SWARM_DEPLOYMENT_ENVIRONMENT", &deployment.environment)
            .env("SWARM_DEPLOYMENT_REFERENCE", &deployment.reference)
            .env("SWARM_DEPLOYED_AT", deployment.deployed_at.to_string());
    }
    command
}

async fn run_hook(hook: &Hook, run: &DeploymentHookRun) -> HookRunOutcome {
    let refused = |why: String| HookRunOutcome::Refused {
        hook: hook.name.clone(),
        why,
    };
    let failed = |why: String| HookRunOutcome::Failed {
        hook: hook.name.clone(),
        why,
    };
    if !Path::new(&run.workspace).is_dir() {
        return refused(format!("the task's folder {} is gone", run.workspace));
    }
    match program_digest(&hook.program).await {
        Ok(digest) if digest.eq_ignore_ascii_case(&hook.sha256) => {}
        Ok(digest) => {
            return refused(format!(
                "its program {} has SHA-256 {digest}, not the {} configured for it",
                hook.program.display(),
                hook.sha256
            ));
        }
        Err(why) => return refused(why),
    }
    let entry = run
        .proof_entry
        .as_ref()
        .filter(|_| hook.files_entries_for(&run.workspace));
    let mut child = match command_for(hook, run, entry).spawn() {
        Ok(child) => child,
        Err(error) => return failed(format!("it could not start: {error}")),
    };
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return failed("its output could not be read".to_owned());
    };
    let completed = tokio::time::timeout(HOOK_TIME_LIMIT, async {
        tokio::join!(
            child.wait(),
            read_bounded(stdout, MAX_OUTPUT_BYTES),
            read_bounded(stderr, MAX_OUTPUT_BYTES)
        )
    })
    .await;
    let Ok((status, stdout, stderr)) = completed else {
        let _ = child.kill().await;
        return failed(format!(
            "it ran past {} seconds and was stopped",
            HOOK_TIME_LIMIT.as_secs()
        ));
    };
    let text = |read: std::io::Result<(Vec<u8>, bool)>| {
        read.map(|(bytes, _)| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    };
    let (stdout, stderr) = (text(stdout), text(stderr));
    match status {
        // Taken as filed, it would be lost: the task closes on that word.
        Ok(status)
            if status.success()
                && entry.is_some()
                && !swarm_persistence::names_a_proof_entry(&stdout) =>
        {
            failed("it did not say where it filed the task's proof entry".to_owned())
        }
        Ok(status) if status.success() => HookRunOutcome::Ran {
            hook: hook.name.clone(),
            said: stdout,
        },
        Ok(status) => {
            let last = |text: &str| {
                text.lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .map(str::to_owned)
            };
            let said = last(&stderr)
                .or_else(|| last(&stdout))
                .unwrap_or_else(|| "it printed nothing".to_owned());
            failed(format!("{status}: {said}"))
        }
        Err(error) => failed(format!("it could not be waited on: {error}")),
    }
}

async fn program_digest(program: &Path) -> Result<String, String> {
    let file = tokio::fs::File::open(program).await.map_err(|error| {
        format!(
            "its program {} cannot be opened: {error}",
            program.display()
        )
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_PROGRAM_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| format!("its program {} cannot be read: {error}", program.display()))?;
    if bytes.len() as u64 > MAX_PROGRAM_BYTES {
        return Err(format!(
            "its program {} is larger than {MAX_PROGRAM_BYTES} bytes",
            program.display()
        ));
    }
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

#[cfg(test)]
#[path = "deployment_hooks_tests.rs"]
mod tests;
