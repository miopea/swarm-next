use std::collections::HashSet;

use swarm_domain::{
    CheckAnswer, CheckReport, CheckResult, DecisionRequestKind, DecisionUrgency, ProviderKind,
    TaskActivityActor, TaskCheck, TaskId, TaskState, WorkerId, WorkerSessionId,
};

use crate::{CheckMove, NewDecisionRequest, TaskStore, TaskStoreError};

const BAR: &str = "every line names its month";
const DAY: i64 = 86_400;

/// A finished task, and another that only waits to see it used.
struct Hive {
    store: TaskStore,
    queen: TaskActivityActor,
    builder: WorkerId,
    sibling: WorkerId,
    done: TaskId,
    waits: TaskId,
}

fn hive() -> Hive {
    let store = TaskStore::in_memory().unwrap();
    let queen = store.ensure_queen("/hive").unwrap().id;
    let worker = |name: &str, folder: &str, at| {
        let id = store
            .create_worker(name, ProviderKind::ClaudeCode, folder, false, at)
            .unwrap()
            .id;
        store
            .set_worker_repository(id, Some("/workspace/.git"))
            .unwrap();
        id
    };
    let builder = worker("Builder", "/workspace", 1);
    let sibling = worker("Sibling", "/workspace-2", 2);
    let task = |title: &str| store.create_task(title, "/workspace").unwrap().id;
    let done = task("Past receipts name the month");
    for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
        store.transition_task(done, state).unwrap();
    }
    store
        .transition_task_with_note(done, TaskState::Completed, "Read on the page.")
        .unwrap();
    let waits = task("See the first real payment for several months");
    store.transition_task(waits, TaskState::Ready).unwrap();
    store
        .transition_task_with_note(waits, TaskState::Blocked, "No such payment yet.")
        .unwrap();
    Hive {
        queen: TaskActivityActor::worker(queen),
        store,
        builder,
        sibling,
        done,
        waits,
    }
}

impl Hive {
    fn now(&self) -> i64 {
        self.store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn note(&self, due: &str) -> String {
        format!(
            "Only waits for a payment.\nKept as check on: {}\nCheck: the first payment for \
             several months, in Past receipts\nDue: {due}\nPass when: {BAR}",
            self.done
        )
    }

    fn close(&self, task: TaskId, note: &str) -> Result<(), TaskStoreError> {
        self.store
            .transition_task_with_note_as(task, TaskState::Abandoned, note, &self.queen)
            .map(|_| ())
    }

    fn refusal(&self, task: TaskId, note: &str) -> String {
        let before = self.store.get_task(task).unwrap().state;
        let why = match self.close(task, note).unwrap_err() {
            TaskStoreError::InvalidCheck(why) | TaskStoreError::QueenSource(why) => why,
            other => panic!("not refused for its closing: {other:?}"),
        };
        assert_eq!(self.store.get_task(task).unwrap().state, before, "{why}");
        assert!(self.store.open_checks(None).unwrap().is_empty(), "{why}");
        why
    }

    fn check(&self) -> TaskCheck {
        let mut checks = self.store.get_task(self.done).unwrap().checks;
        assert_eq!(checks.len(), 1, "{checks:?}");
        checks.remove(0)
    }

    fn live(&self, worker: WorkerId) -> WorkerSessionId {
        let session = WorkerSessionId::new();
        self.store.bind_worker_session(worker, session).unwrap();
        session
    }

    fn given(&self, at: i64, resting: &[WorkerSessionId]) -> Vec<CheckMove> {
        self.store
            .settle_shared_work(at, &resting.iter().copied().collect::<HashSet<_>>())
            .unwrap()
            .checks
    }

    fn says(&self, task: TaskId, words: &str) -> bool {
        self.store
            .list_task_activity(task, 100)
            .unwrap()
            .events
            .iter()
            .any(|line| line.note.contains(words))
    }
}

/// The whole path: closed, kept with the finished task, given out on its date
/// and not before, and passed as a line there.
#[test]
fn a_waiting_task_closes_into_a_check_on_its_finished_task() {
    let hive = hive();
    let due = hive.now() + 7 * DAY;
    hive.close(
        hive.waits,
        &hive.note(&swarm_domain::format_rfc3339_seconds(due)),
    )
    .unwrap();
    assert_eq!(
        hive.store.get_task(hive.waits).unwrap().state,
        TaskState::Abandoned
    );
    let check = hive.check();
    assert_eq!(
        (check.due_at, check.pass_when.as_str(), check.result),
        (Some(due), BAR, None)
    );
    assert!(hive.says(hive.done, &hive.waits.to_string()));
    assert!(hive.says(hive.waits, &check.id.to_string()));

    let session = hive.live(hive.builder);
    assert_eq!(hive.given(due - 1, &[session]), []);
    assert_eq!(
        hive.given(due, &[session]),
        [CheckMove::Given(check.id, hive.builder)]
    );
    hive.store
        .record_check_result(
            check.id,
            hive.builder,
            &CheckReport {
                answer: CheckAnswer::Pass { early: None },
                read: "3 lines, each with its month".to_owned(),
                pass_when: Some(BAR.to_owned()),
            },
            due,
        )
        .unwrap();
    assert_eq!(hive.check().result, Some(CheckResult::Pass));
}

/// Its date was chosen, so a deployment recorded late does not pull it in.
#[test]
fn a_deployment_recorded_later_leaves_its_date_alone() {
    let hive = hive();
    let due = hive.now() + 7 * DAY;
    hive.close(
        hive.waits,
        &hive.note(&swarm_domain::format_rfc3339_seconds(due)),
    )
    .unwrap();
    hive.store
        .record_task_deployment(hive.done, "production", "v1.2.3", hive.now() - 9 * DAY)
        .unwrap();
    assert_eq!(hive.check().due_at, Some(due));
}

/// One that only one worker can read goes to that worker, by name.
#[test]
fn a_check_one_worker_can_read_goes_to_that_worker() {
    let hive = hive();
    let with = |name: &str| {
        format!(
            "{}\nStays with {name}: its signed-in page",
            hive.note("at once")
        )
    };
    let why = hive.refusal(hive.waits, &with("Nobody"));
    assert!(why.contains("Nobody") && why.contains("swarm_list_workers"));
    hive.close(hive.waits, &with("sibling")).unwrap();
    let check = hive.check();
    assert_eq!(check.stays_with, Some(hive.sibling));
    let (builder, sibling) = (hive.live(hive.builder), hive.live(hive.sibling));
    assert_eq!(
        hive.given(hive.now() + 1, &[builder, sibling]),
        [CheckMove::Given(check.id, hive.sibling)]
    );
}

/// Each refusal leaves the task where it was and keeps nothing.
#[test]
fn a_closing_that_would_lose_something_is_refused() {
    let hive = hive();
    let note = hive.note("at once");
    let other = |id: TaskId| note.replace(&hive.done.to_string(), &id.to_string());

    for (written, says) in [
        (other(TaskId::new()), "not on this board"),
        (other(hive.waits), "not completed"),
        (format!("{note}\nNo work: nothing to do"), "one reason"),
        (note.replace("Due: at once", "Due: soon"), "UTC time"),
    ] {
        let why = hive.refusal(hive.waits, &written);
        assert!(why.contains(says), "{written}: {why}");
    }
    let removal = hive.store.remove_task_as(hive.waits, &hive.queen, &note);
    assert!(
        matches!(&removal, Err(TaskStoreError::InvalidCheck(why)) if why.contains("Abandoned")),
        "{removal:?}"
    );

    let task = |title: &str| hive.store.create_task(title, "/workspace").unwrap().id;
    let started = task("In hand");
    hive.store
        .transition_task(started, TaskState::Ready)
        .unwrap();
    hive.store
        .transition_task(started, TaskState::Active)
        .unwrap();
    assert!(hive.refusal(started, &note).contains("in hand"));

    let built = task("Built something");
    hive.store
        .connection()
        .unwrap()
        .execute(
            "INSERT INTO task_commits (task_id, sha, verdict, subject, changed_paths, recorded_at)
             VALUES (?1, '0123456789abcdef0123456789abcdef01234567', 'present', 'Work', '[]', 1)",
            [built.to_string()],
        )
        .unwrap();
    assert!(hive.refusal(built, &note).contains("more than a check"));

    let needed = task("Others wait for it");
    hive.store
        .connection()
        .unwrap()
        .execute(
            "INSERT INTO task_prerequisites
                 (task_id, prerequisite_id, reason, actor_kind, created_at)
             VALUES (?1, ?2, 'Needs it', 'operator', 1)",
            [hive.waits.to_string(), needed.to_string()],
        )
        .unwrap();
    assert!(
        hive.refusal(needed, &note)
            .contains(&hive.waits.to_string())
    );

    let asked = task("Asks the operator");
    hive.store
        .create_decision_request(&NewDecisionRequest {
            requesting_worker_id: hive.builder,
            task_id: Some(asked),
            kind: DecisionRequestKind::Input,
            urgency: DecisionUrgency::Normal,
            title: "Which page?",
            summary: "Two pages show it.",
            reason: "It is the operator's choice",
            risk: "",
            evidence: "",
            suggested_action: "The first",
            allowed_actions: &["The first".to_owned(), "The second".to_owned()],
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        })
        .unwrap();
    assert!(hive.refusal(asked, &note).contains("card"));
}

/// The same reading is kept once.
#[test]
fn a_second_task_that_waits_for_the_same_thing_is_told_of_the_first() {
    let hive = hive();
    let note = hive.note("at once");
    hive.close(hive.waits, &note).unwrap();
    let twin = hive
        .store
        .create_task("The same, filed twice", "/workspace")
        .unwrap()
        .id;
    let why = match hive.close(twin, &note).unwrap_err() {
        TaskStoreError::InvalidCheck(why) => why,
        other => panic!("{other:?}"),
    };
    assert!(why.contains(&hive.check().id.to_string()), "{why}");
}
