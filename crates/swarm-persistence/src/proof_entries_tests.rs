//! What a person checks goes to the board once, and only once the work is
//! live (ADR 0322).

use swarm_domain::{
    CommitRepositoryState, CommitVerdict, ProofAnswer, ProviderKind, TaskActivityActor, TaskCommit,
    TaskId, TaskState, WorkerId, WorkerSessionId,
};

use crate::{DeploymentHookRun, HookRunOutcome, TaskStore, TaskStoreError};

const NOW: i64 = 4_000_000_000;

const ENTRY: &str = "Done.\n\nProof entry: The soup page keeps your place\n\
    Page: https://kitchen.example/soup\n\
    Do: Scroll down, open a step, press Back.\n\
    Right when: The page opens where you left it.\n\
    Sign in: no one";

struct Hive {
    store: TaskStore,
    worker: WorkerId,
}

fn hive() -> Hive {
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker("Cook", ProviderKind::ClaudeCode, "/kitchen", false, 1)
        .unwrap()
        .id;
    store
        .bind_worker_session(worker, WorkerSessionId::new())
        .unwrap();
    Hive { store, worker }
}

impl Hive {
    /// An Active task that built nothing, or one commit of code.
    fn task(&self, title: &str, built: bool) -> TaskId {
        let task = self.store.create_task(title, "/kitchen").unwrap().id;
        self.store.transition_task(task, TaskState::Ready).unwrap();
        self.store.assign_task_to_worker(task, self.worker).unwrap();
        self.store.transition_task(task, TaskState::Active).unwrap();
        let commits: Vec<TaskCommit> = built
            .then(|| TaskCommit {
                sha: "a".repeat(40),
                verdict: CommitVerdict::Present,
                subject: "Keep the place".into(),
                changed_paths: vec!["src/soup.ts".into()],
                found_in: None,
                on_default_branch: Some(true),
            })
            .into_iter()
            .collect();
        self.store
            .record_task_commits(task, "/kitchen", CommitRepositoryState::Read, &commits, 1)
            .unwrap();
        task
    }

    fn hand_in(&self, task: TaskId, note: &str) -> Result<(), TaskStoreError> {
        self.store
            .transition_task_with_note(task, TaskState::Review, note)
            .map(|_| ())
    }

    fn state(&self, task: TaskId) -> TaskState {
        self.store.get_task(task).unwrap().state
    }

    fn settle(&self) {
        self.store
            .settle_reviewed_work_without_deployment_page(NOW, None)
            .unwrap();
    }

    fn claim(&self) -> Option<DeploymentHookRun> {
        self.store.claim_deployment_hook_run(NOW).unwrap()
    }

    fn finish(&self, run: &DeploymentHookRun, outcome: &HookRunOutcome) {
        self.store
            .finish_deployment_hook_run(&run.id, outcome, NOW)
            .unwrap();
    }

    /// Fails every run when it is due, until none is. Answers how many ran.
    fn fail_until_it_stops(&self) -> usize {
        let failed = HookRunOutcome::Failed {
            hook: "board".into(),
            why: "the board answered 502".into(),
        };
        (0..2_000)
            .filter_map(|minute| {
                let now = NOW + minute * 60;
                let run = self.store.claim_deployment_hook_run(now).unwrap()?;
                self.store
                    .finish_deployment_hook_run(&run.id, &failed, now)
                    .unwrap();
                Some(run)
            })
            .count()
    }

    fn history(&self, task: TaskId) -> Vec<String> {
        self.store
            .list_task_activity(task, 50)
            .unwrap()
            .events
            .into_iter()
            .map(|event| event.note)
            .filter(|note| !note.is_empty())
            .collect()
    }
}

fn ran(said: &str) -> HookRunOutcome {
    HookRunOutcome::Ran {
        hook: "board".into(),
        said: said.into(),
    }
}

/// Work with nothing to deploy closes once the board confirms its entry, and
/// its history says which entry holds the look.
#[test]
fn work_that_built_nothing_closes_once_its_entry_is_on_the_board() {
    let hive = hive();
    let task = hive.task("The soup page is right", false);
    hive.hand_in(task, ENTRY).unwrap();

    hive.settle();
    hive.settle();
    assert_eq!(hive.state(task), TaskState::Review, "the entry goes first");
    let run = hive.claim().unwrap();
    assert!(hive.claim().is_none(), "it is asked for once");
    assert_eq!((run.task_id, run.deployment.as_ref()), (task, None));
    let given: serde_json::Value = serde_json::from_str(&run.proof_entry.clone().unwrap()).unwrap();
    assert_eq!(given["title"], "The soup page keeps your place");
    assert_eq!(given["page"], "https://kitchen.example/soup");

    hive.finish(&run, &ran("Added soup-1.\nproof-entry: soup-1\n"));
    hive.settle();
    assert_eq!(hive.state(task), TaskState::Completed);
    let history = hive.history(task);
    assert!(
        history.contains(
            &"The deployment hook \"board\" ran for this task's proof entry: Added soup-1.".into()
        ),
        "{history:?}"
    );
    assert!(
        history
            .iter()
            .any(|note| note.ends_with("What a person checks is on the proof board as soup-1.")),
        "{history:?}"
    );
    assert!(hive.claim().is_none(), "closing asks for it no second time");
}

/// A hook that fails keeps the task open and says why on it. A folder with no
/// hook has no board, so its work closes as it did.
#[test]
fn a_look_nobody_could_file_keeps_its_task_open() {
    let hive = hive();
    let task = hive.task("The soup page is right", false);
    hive.hand_in(task, ENTRY).unwrap();
    hive.settle();
    let tries = hive.fail_until_it_stops();
    hive.settle();
    assert_eq!(hive.state(task), TaskState::Review);
    assert!(hive.claim().is_none());
    assert_eq!(tries, 27, "three, then one an hour for a day");
    let said: Vec<String> = hive
        .history(task)
        .into_iter()
        .filter(|note| note.contains("failed 3 times for this task's proof entry"))
        .collect();
    assert_eq!(said.len(), 2, "that it keeps trying, and that it stopped");
    assert!(said[0].ends_with("every hour for a day."), "{}", said[0]);
    assert!(said[1].contains("is on no board."), "{}", said[1]);

    let elsewhere = hive.task("The salad page is right", false);
    hive.hand_in(elsewhere, ENTRY).unwrap();
    hive.settle();
    let run = hive.claim().unwrap();
    hive.finish(&run, &HookRunOutcome::NoHook);
    hive.settle();
    assert_eq!(hive.state(elsewhere), TaskState::Completed);
}

/// Another task may need the answer and not the entry that asks for it, so
/// this one stays with Queen, and says so once.
#[test]
fn a_task_another_one_waits_on_is_not_closed_on_its_entry() {
    let hive = hive();
    let task = hive.task("The soup page is right", false);
    hive.hand_in(task, ENTRY).unwrap();
    let next = hive
        .store
        .create_task("Open the kitchen", "/kitchen")
        .unwrap()
        .id;
    for state in [TaskState::Ready, TaskState::Blocked] {
        hive.store.transition_task(next, state).unwrap();
    }
    let queen = hive.store.ensure_queen("/queen").unwrap();
    hive.store
        .add_task_prerequisite(
            next,
            task,
            "The answer on the page, which decides whether it opens.",
            &TaskActivityActor::worker(queen.id),
            NOW,
        )
        .unwrap();
    hive.settle();
    let run = hive.claim().unwrap();
    hive.finish(&run, &ran("proof-entry: soup-1"));

    hive.settle();
    hive.settle();
    assert_eq!(hive.state(task), TaskState::Review);
    let said = hive
        .history(task)
        .iter()
        .filter(|note| note.contains(&format!("task {next} waits on this one")))
        .count();
    assert_eq!(said, 1, "{:?}", hive.history(task));
}

/// Workers write a gate in words more often than they link it, so a task an
/// open one names in its description, amendments or latest block stays with
/// Queen. A note in passing is not a wait, and neither is this task's Check.
#[test]
fn a_task_another_one_names_is_not_closed_on_its_entry() {
    for (how, closes) in [
        ("description", false),
        ("amendment", false),
        ("block", false),
        ("passing note", true),
        ("finished", true),
    ] {
        let hive = hive();
        let task = hive.task("The soup page is right", false);
        hive.hand_in(task, ENTRY).unwrap();
        let short = task.to_string()[..13].to_owned();
        let words = format!("It may not open before {short} has its answer.");
        let next = hive
            .store
            .create_task("Open the kitchen", "/kitchen")
            .unwrap()
            .id;
        hive.store.transition_task(next, TaskState::Ready).unwrap();
        let system = TaskActivityActor::system();
        match how {
            "description" | "finished" => {
                hive.store
                    .connection()
                    .unwrap()
                    .execute(
                        "UPDATE tasks SET description = ?2 WHERE id = ?1",
                        [next.to_string(), words],
                    )
                    .unwrap();
                if how == "finished" {
                    hive.store
                        .transition_task(next, TaskState::Abandoned)
                        .unwrap();
                }
            }
            "amendment" => {
                hive.store
                    .append_task_correction(next, &words, &system)
                    .unwrap();
            }
            "block" => {
                hive.store
                    .transition_task_with_note(next, TaskState::Blocked, &words)
                    .unwrap();
            }
            _ => {
                hive.store
                    .record_task_note(next, hive.worker, &words)
                    .unwrap();
            }
        }
        hive.settle();
        let run = hive.claim().unwrap();
        hive.finish(&run, &ran("proof-entry: soup-1"));
        hive.settle();
        assert_eq!(hive.state(task) == TaskState::Completed, closes, "{how}");
    }
}

/// A task handed back after its production deployment was recorded brings its
/// entry once the hook has run, or while it runs. It runs again with it.
#[test]
fn an_entry_that_comes_after_the_hook_ran_is_still_filed() {
    let hive = hive();
    let early = |task: TaskId| {
        hive.hand_in(task, "Built.").unwrap();
        hive.store
            .record_task_deployment(task, "production", "build 7", NOW)
            .unwrap();
        let run = hive.claim().unwrap();
        assert!(run.proof_entry.is_none());
        run
    };

    let task = hive.task("Keep the place", true);
    let run = early(task);
    hive.finish(&run, &ran(""));
    assert!(hive.claim().is_none());
    hive.store.transition_task(task, TaskState::Active).unwrap();
    hive.hand_in(task, ENTRY).unwrap();
    let again = hive.claim().unwrap();
    assert_eq!((again.task_id, again.attempt), (task, 1));
    assert!(again.deployment.is_some() && again.proof_entry.is_some());
    hive.finish(&again, &ran("proof-entry: soup-1"));
    assert!(
        hive.history(task).contains(
            &"The deployment hook \"board\" ran after the production deployment: What a person checks is on the proof board as soup-1."
                .into()
        ),
        "the history names the entry when the hook says nothing else: {:?}",
        hive.history(task)
    );
    assert!(hive.claim().is_none());

    // Handed in while the hook was running.
    let during = hive.task("Keep the place on tablets", true);
    let run = early(during);
    hive.store
        .transition_task(during, TaskState::Active)
        .unwrap();
    hive.hand_in(during, ENTRY).unwrap();
    hive.store
        .connection()
        .unwrap()
        .execute("UPDATE task_proof_entries SET written_at = ?1", [NOW])
        .unwrap();
    hive.finish(&run, &ran(""));
    assert!(hive.claim().unwrap().proof_entry.is_some());

    // Named as a step on the same record made again.
    let named = hive.task("Keep the place on phones", true);
    hive.hand_in(named, "Built.").unwrap();
    let step = swarm_domain::read_steps_left(&[ENTRY.replacen("Done.\n\n", "", 1)], NOW).unwrap();
    for steps in [&[][..], &step[..]] {
        hive.store
            .record_released_task(
                named,
                "production",
                "build 9",
                NOW,
                steps,
                &TaskActivityActor::system(),
            )
            .unwrap();
        let run = hive.claim().unwrap();
        assert_eq!(run.proof_entry.is_some(), !steps.is_empty());
        hive.finish(&run, &HookRunOutcome::NoHook);
    }
}

/// Shipped code closes at once, also with another task linked to it: that one
/// waited for it to ship. So its entry is tried for after the close, and the
/// same deployment recorded again starts over.
#[test]
fn the_entry_of_shipped_code_is_tried_for_until_it_is_on_the_board() {
    let hive = hive();
    let queen = hive.store.ensure_queen("/queen").unwrap();
    let task = hive.task("Keep the place", true);
    hive.hand_in(task, ENTRY).unwrap();
    let next = hive
        .store
        .create_task("Build on it", "/kitchen")
        .unwrap()
        .id;
    for state in [TaskState::Ready, TaskState::Blocked] {
        hive.store.transition_task(next, state).unwrap();
    }
    hive.store
        .add_task_prerequisite(
            next,
            task,
            "The page it builds on.",
            &TaskActivityActor::worker(queen.id),
            NOW,
        )
        .unwrap();
    hive.store
        .transition_task(task, TaskState::AwaitingRelease)
        .unwrap();
    let record = || {
        hive.store
            .record_task_deployment(task, "production", "build 7", NOW)
            .unwrap();
        // The store stamps a record by the clock, and these runs are later.
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE deployment_hook_runs SET created_at = ?1 WHERE state = 'queued'",
                [NOW],
            )
            .unwrap();
    };
    record();
    assert_eq!(hive.state(task), TaskState::Completed);
    assert_eq!(hive.fail_until_it_stops(), 27);
    assert!(hive.history(task).iter().any(|note| {
        note.contains("failed 3 times after the production deployment")
            && note.contains("Record the same production deployment again")
    }));

    record();
    let run = hive.claim().unwrap();
    assert_eq!((run.attempt, run.proof_entry.is_some()), (1, true));
    hive.finish(&run, &ran("proof-entry: soup-1"));
    record();
    assert!(hive.claim().is_none(), "it is on the board");
}

/// A look at code goes up with its production deployment and never before it.
/// A release tag or a closing by hand says what the entry waits for.
#[test]
fn code_puts_its_entry_up_only_with_its_production_deployment() {
    let hive = hive();
    let shipped = hive.task("Keep the place", true);
    hive.hand_in(shipped, ENTRY).unwrap();
    hive.settle();
    assert!(hive.claim().is_none(), "nothing is live yet");
    hive.store
        .record_task_deployment(shipped, "production", "build 7", NOW)
        .unwrap();
    let run = hive.claim().unwrap();
    assert_eq!(run.deployment.unwrap().reference, "build 7");
    assert!(run.proof_entry.is_some());

    let tagged = hive.task("Keep the place on tablets", true);
    hive.hand_in(tagged, ENTRY).unwrap();
    hive.store
        .transition_task(tagged, TaskState::AwaitingRelease)
        .unwrap();
    hive.store
        .record_task_deployment(tagged, "release", "v1.2.3", NOW)
        .unwrap();
    assert_eq!(hive.state(tagged), TaskState::Completed);
    assert!(hive.claim().is_none());
    assert!(
        hive.history(tagged)
            .iter()
            .any(|note| note.contains("its proof entry is not on the board")),
        "{:?}",
        hive.history(tagged)
    );
    hive.store
        .record_task_deployment(tagged, "production", "v1.2.3", NOW)
        .unwrap();
    assert!(hive.claim().is_some(), "recording production files it");
}

/// "Nothing to check" files nothing, and the last handoff's words are the
/// ones that count until the entry is on the board.
#[test]
fn the_latest_handoff_says_what_a_person_checks() {
    let hive = hive();
    let quiet = hive.task("Trim the log", false);
    assert!(!hive.store.answers_for_a_look(quiet).unwrap());
    hive.hand_in(
        quiet,
        "Done.\nProof entry: none, because only a log line changed",
    )
    .unwrap();
    assert!(hive.store.answers_for_a_look(quiet).unwrap());
    hive.settle();
    assert_eq!(hive.state(quiet), TaskState::Completed);
    assert!(hive.claim().is_none());

    let task = hive.task("The soup page is right", false);
    hive.hand_in(task, &ENTRY.replace("https://", "")).unwrap();
    assert!(
        !hive.store.answers_for_a_look(task).unwrap(),
        "one written wrongly is only words here: the API refuses it"
    );
    hive.store.transition_task(task, TaskState::Active).unwrap();
    hive.hand_in(task, ENTRY).unwrap();
    hive.store.transition_task(task, TaskState::Active).unwrap();
    hive.hand_in(task, &ENTRY.replace("The soup page", "The stew page"))
        .unwrap();
    hive.settle();
    let run = hive.claim().unwrap();
    assert!(run.proof_entry.unwrap().contains("The stew page"));
}

/// What people check after a release is the released task's own entry, with no
/// task filed for it.
#[test]
fn a_step_people_check_files_no_task() {
    let hive = hive();
    let task = hive.task("Keep the place", true);
    hive.hand_in(task, "Built.").unwrap();
    let steps = swarm_domain::read_steps_left(&[ENTRY.replacen("Done.\n\n", "", 1)], NOW).unwrap();
    let leave = |reference: &str, steps: &[swarm_domain::StepLeft]| {
        hive.store.record_released_task(
            task,
            "production",
            reference,
            NOW,
            steps,
            &TaskActivityActor::system(),
        )
    };
    let (_, carriers) = leave("build 7", &steps).unwrap();
    assert_eq!(carriers, []);
    assert!(hive.claim().unwrap().proof_entry.is_some());

    let other = swarm_domain::read_steps_left(
        &[ENTRY.replacen("Done.\n\n", "", 1).replace("soup", "stew")],
        NOW,
    )
    .unwrap();
    assert!(
        matches!(leave("build 8", &other), Err(TaskStoreError::InvalidStepsLeft(why)) if why.contains("already carries")),
        "a second entry would be lost"
    );
    assert!(matches!(
        swarm_domain::parse_proof_entry(ENTRY),
        Ok(Some(ProofAnswer::Entry(_)))
    ));
}

/// The runs made before this step keep their deployments, and a run left
/// queued by it still runs.
#[test]
fn the_runs_already_queued_survive_the_migration() {
    let hive = hive();
    let task = hive.task("Keep the place", true);
    hive.hand_in(task, "Built.").unwrap();
    let deployment = hive
        .store
        .record_task_deployment(task, "production", "build 7", NOW)
        .unwrap();
    {
        let mut connection = hive.store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        transaction
            .execute_batch("DROP TABLE deployment_hook_runs; DROP TABLE task_proof_entries;")
            .unwrap();
        crate::deployment_hooks::migrate_deployment_hooks(&transaction, 276).unwrap();
        transaction
            .execute(
                "INSERT INTO deployment_hook_runs (deployment_id, task_id, state, available_at)
                 VALUES (?1, ?2, 'queued', 1)",
                [deployment.id.clone(), task.to_string()],
            )
            .unwrap();
        super::migrate_proof_entries(&transaction, 277).unwrap();
        transaction.commit().unwrap();
    }
    let run = hive.claim().unwrap();
    assert_eq!(run.task_id, task);
    assert_eq!(run.deployment.unwrap().id, deployment.id);
}
