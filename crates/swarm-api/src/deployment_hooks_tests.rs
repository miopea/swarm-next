//! The operator's deployment hooks run as configured, and only so (ADR 0317).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use swarm_domain::{TaskActivityKind, TaskId, TaskState};
use swarm_persistence::TaskStore;
use swarm_terminal::JournalLimits;
use tempfile::TempDir;

use crate::AppState;

struct Hive {
    dir: TempDir,
    store: TaskStore,
    state: AppState,
}

fn hive() -> Hive {
    let dir = tempfile::tempdir().unwrap();
    let store = TaskStore::in_memory().unwrap();
    let state = AppState::new(JournalLimits::new(64 * 1024, 64))
        .with_task_store(store.clone())
        .with_deployment_hooks_path(dir.path().join("deployment-hooks.json"));
    Hive { dir, store, state }
}

impl Hive {
    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    /// A program in the Hive's folder, and its SHA-256.
    fn program(&self, name: &str, body: &str) -> (PathBuf, String) {
        let path = self.path(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let digest = format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap()));
        (path, digest)
    }

    fn set_hooks(&self, text: &str) {
        std::fs::write(self.path("deployment-hooks.json"), text).unwrap();
    }

    fn set_hook(&self, under: &str, program: &Path, sha256: &str) {
        self.set_hooks(
            &serde_json::json!({ "hooks": [{
                "name": "tracker",
                "workspaces_under": self.path(under),
                "program": program,
                "sha256": sha256,
            }]})
            .to_string(),
        );
    }

    /// The same, for a hook that files what people check.
    fn set_board_hook(&self, under: &str, program: &Path, sha256: &str) {
        self.set_hook(under, program, sha256);
        let text = self.read("deployment-hooks.json");
        self.set_hooks(&text.replace("\"name\"", "\"proof_entries\":true,\"name\""));
    }

    /// A task in a folder of this Hive, finished and recorded in production.
    fn shipped(&self, folder: &str, reference: &str) -> TaskId {
        let workspace = self.path(folder);
        std::fs::create_dir_all(&workspace).unwrap();
        let task = self
            .store
            .create_task("Ship the page", workspace.to_str().unwrap())
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            self.store.transition_task(task.id, state).unwrap();
        }
        self.store
            .record_task_deployment(task.id, "production", reference, 1_800_000_000)
            .unwrap();
        task.id
    }

    fn notes(&self, task: TaskId) -> Vec<String> {
        self.store
            .list_task_activity(task, 50)
            .unwrap()
            .events
            .into_iter()
            .filter(|event| event.kind == TaskActivityKind::Noted)
            .map(|event| event.note)
            .collect()
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }
}

/// The hook for the task's folder runs in that folder, with nothing of the
/// API's environment but `PATH`, `HOME` and the database path, and what it
/// prints goes on the task. A task under no hook's folder runs nothing.
#[tokio::test]
async fn a_production_deployment_runs_its_folders_hook_with_only_its_own_variables() {
    let hive = hive();
    let (program, digest) = hive.program(
        "hook.sh",
        "here=$(dirname \"$0\")\n\
         env | cut -d= -f1 | sort > \"$here/env.txt\"\n\
         pwd > \"$here/pwd.txt\"\n\
         echo \"Moved item w-1207-07 for $SWARM_TASK_ID ($SWARM_DEPLOYMENT_REFERENCE, try $SWARM_HOOK_ATTEMPT).\"",
    );
    hive.set_hook("rcg", &program, &digest);
    let hooked = hive.shipped("rcg/petal-2", "build 7");
    let elsewhere = hive.shipped("personal/fern", "build 8");

    hive.state.run_deployment_hooks().await;

    assert_eq!(
        hive.notes(hooked),
        vec![format!(
            "The deployment hook \"tracker\" ran after the production deployment: Moved item w-1207-07 for {hooked} (build 7, try 1)."
        )]
    );
    assert_eq!(hive.notes(elsewhere), Vec::<String>::new());
    assert_eq!(
        hive.read("pwd.txt").trim(),
        hive.path("rcg/petal-2").to_str().unwrap()
    );
    let shell_sets = ["OLDPWD", "PWD", "SHLVL", "_"];
    let passed: Vec<String> = hive
        .read("env.txt")
        .lines()
        .filter(|name| !shell_sets.contains(name))
        .map(str::to_owned)
        .collect();
    for name in &passed {
        assert!(
            ["PATH", "HOME", "SWARM_DATABASE_PATH"].contains(&name.as_str())
                || [
                    "SWARM_TASK_ID",
                    "SWARM_TASK_WORKSPACE",
                    "SWARM_DEPLOYMENT_ID",
                    "SWARM_DEPLOYMENT_ENVIRONMENT",
                    "SWARM_DEPLOYMENT_REFERENCE",
                    "SWARM_DEPLOYED_AT",
                    "SWARM_HOOK_ATTEMPT",
                ]
                .contains(&name.as_str()),
            "{name} reached the hook"
        );
    }
    assert!(passed.iter().any(|name| name == "SWARM_DEPLOYMENT_ID"));

    hive.state.run_deployment_hooks().await;
    assert_eq!(hive.notes(hooked).len(), 1, "a run is made once");
}

/// A hooks file that cannot be used holds every run until it can. A program
/// that is not the one configured never runs, and a failing one says nothing
/// on its first try.
#[tokio::test]
async fn a_hook_runs_only_as_configured() {
    let hive = hive();
    let (failing, failing_digest) = hive.program(
        "failing.sh",
        "echo ran >> \"$(dirname \"$0\")/runs.txt\"\necho 'the tracker answered 502' >&2\nexit 1",
    );
    hive.set_hooks("{ \"hooks\": [ ");
    let task = hive.shipped("rcg/petal-2", "build 7");
    hive.state.run_deployment_hooks().await;
    assert_eq!(hive.read("runs.txt"), "", "an unusable file runs nothing");

    hive.set_hook("rcg", &failing, &"0".repeat(64));
    hive.state.run_deployment_hooks().await;
    assert_eq!(hive.read("runs.txt"), "", "a changed program does not run");
    assert_eq!(
        hive.notes(task),
        vec![format!(
            "The deployment hook \"tracker\" did not run after the production deployment: its program {} has SHA-256 {failing_digest}, not the {} configured for it",
            failing.display(),
            "0".repeat(64)
        )]
    );

    let again = hive.shipped("rcg/petal-3", "build 8");
    hive.set_hook("rcg", &failing, &failing_digest);
    hive.state.run_deployment_hooks().await;
    assert_eq!(hive.read("runs.txt"), "ran\n");
    assert_eq!(
        hive.notes(again),
        Vec::<String>::new(),
        "a first failure is tried again quietly"
    );
}

/// Work that built nothing is given its proof entry and no deployment, and
/// the entry the hook names is kept, not printed. A hook that names none has
/// failed, and one that files no entries is not asked (ADR 0322).
#[tokio::test]
async fn a_hook_files_the_proof_entry_of_work_that_built_nothing() {
    let hive = hive();
    let now = crate::unix_timestamp();
    let settle = || {
        hive.store
            .settle_reviewed_work_without_deployment_page(now, None)
            .unwrap();
    };
    let handed_in = |folder: &str| {
        let workspace = hive.path(folder);
        std::fs::create_dir_all(&workspace).unwrap();
        let workspace = workspace.to_str().unwrap();
        let task = hive
            .store
            .create_task("The soup page", workspace)
            .unwrap()
            .id;
        for state in [TaskState::Ready, TaskState::Active] {
            hive.store.transition_task(task, state).unwrap();
        }
        hive.store
            .record_task_commits(
                task,
                workspace,
                swarm_domain::CommitRepositoryState::Read,
                &[],
                1,
            )
            .unwrap();
        hive.store
            .transition_task_with_note(
                task,
                TaskState::Review,
                "Proof entry: The soup page\nPage: https://kitchen.example/soup\nDo: Open it.\n\
                 Right when: The soup shows.\nSign in: no one",
            )
            .unwrap();
        task
    };
    let state = |task: TaskId| hive.store.get_task(task).unwrap().state;

    let (program, digest) = hive.program(
        "hook.sh",
        "printf '%s' \"$SWARM_PROOF_ENTRY\" > \"$(dirname \"$0\")/entry.json\"\n\
         echo \"Added soup-1 (deployment ${SWARM_DEPLOYMENT_ID:-none}).\"\n\
         echo 'proof-entry: soup-1'",
    );
    hive.set_board_hook("team", &program, &digest);
    let task = handed_in("team/petal-2");
    settle();
    hive.state.run_deployment_hooks().await;
    settle();
    let entry: serde_json::Value = serde_json::from_str(&hive.read("entry.json")).unwrap();
    assert_eq!(entry["page"], "https://kitchen.example/soup");
    assert!(hive.notes(task).contains(
        &"The deployment hook \"tracker\" ran for this task's proof entry: Added soup-1 (deployment none)."
            .to_owned()
    ));
    assert_eq!(state(task), TaskState::Completed);

    let (silent, digest) = hive.program("silent.sh", "echo ran >> \"$(dirname \"$0\")/ran.txt\"");
    hive.set_board_hook("team", &silent, &digest);
    let unnamed = handed_in("team/petal-3");
    settle();
    hive.state.run_deployment_hooks().await;
    settle();
    assert_eq!(hive.read("ran.txt").lines().count(), 1);
    assert_eq!(state(unnamed), TaskState::Review, "it named no entry");

    hive.set_hook("personal", &silent, &digest);
    let elsewhere = handed_in("personal/fern");
    settle();
    hive.state.run_deployment_hooks().await;
    settle();
    assert_eq!(hive.read("ran.txt").lines().count(), 1, "not asked");
    assert_eq!(state(elsewhere), TaskState::Completed);
}

/// A hook that names its repositories files entries for those and their
/// numbered checkouts, and still runs for the rest without one.
#[tokio::test]
async fn a_hook_files_entries_only_for_the_repositories_it_names() {
    let hive = hive();
    let (program, digest) = hive.program(
        "hook.sh",
        "echo \"Given ${SWARM_PROOF_ENTRY:+an entry}${SWARM_PROOF_ENTRY:-nothing}.\" | cut -c1-14\n\
         [ -z \"$SWARM_PROOF_ENTRY\" ] || echo 'proof-entry: soup-1'",
    );
    hive.set_board_hook("team", &program, &digest);
    let text = hive.read("deployment-hooks.json");
    hive.set_hooks(&text.replace("\"proof_entries\":true", "\"proof_entries\":[\"petal\"]"));

    for (folder, takes) in [
        ("team/petal", true),
        ("team/petal-2", true),
        ("team/petal-2/web", true),
        ("team/petal-wt-soup", false),
        ("team/petals", false),
        ("team/fern", false),
        ("team", false),
        ("personal/petal", false),
    ] {
        let workspace = hive.path(folder);
        let workspace = workspace.to_str().unwrap();
        assert_eq!(hive.state.keeps_proof_entries(workspace), takes, "{folder}");
        assert_eq!(
            hive.state.off_the_proof_board(workspace).is_some(),
            !takes && folder.starts_with("team"),
            "{folder}"
        );
    }

    for (folder, given) in [
        ("team/petal-2", "Given an entry"),
        ("team/fern", "Given nothing."),
    ] {
        let workspace = hive.path(folder);
        std::fs::create_dir_all(&workspace).unwrap();
        let task = hive
            .store
            .create_task("The soup page", workspace.to_str().unwrap())
            .unwrap()
            .id;
        for state in [TaskState::Ready, TaskState::Active] {
            hive.store.transition_task(task, state).unwrap();
        }
        hive.store
            .transition_task_with_note(
                task,
                TaskState::Review,
                "Proof entry: The soup page\nPage: https://kitchen.example/soup\nDo: Open it.\n\
                 Right when: The soup shows.\nSign in: no one",
            )
            .unwrap();
        hive.store
            .record_task_deployment(task, "production", folder, 1_800_000_000)
            .unwrap();
        hive.state.run_deployment_hooks().await;
        let notes = hive.notes(task);
        assert!(
            notes.iter().any(|note| note.contains(given)),
            "{folder}: {notes:?}"
        );
    }

    hive.set_hooks(&text.replace("\"proof_entries\":true", "\"proof_entries\":[]"));
    assert!(matches!(
        super::read_hooks(&hive.path("deployment-hooks.json")),
        super::Hooks::Unusable(_)
    ));
}
