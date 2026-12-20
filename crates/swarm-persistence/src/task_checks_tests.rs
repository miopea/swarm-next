use std::collections::HashSet;

use rusqlite::params;
use swarm_domain::{
    CheckAnswer, CheckId, CheckReport, CheckResult, DecisionRequestKind, DecisionUrgency,
    EarlyPass, ProviderKind, TaskCheck, TaskId, TaskPriority, TaskState, WorkerId, WorkerProfile,
    WorkerSessionId,
};

use crate::{CheckMove, NewDecisionRequest, TaskMessageResult, TaskStore, TaskStoreError};

const BAR: &str = "fewer than 5 refusals an hour across the day";
const REPOSITORY: &str = "/workspace/.git";
const DAY: i64 = 86_400;
const READ: &str = "3 refusals an hour at most, 41 in 24 hours";

fn check_line(after: &str, bar: &str, more: &str) -> String {
    format!(
        "Merged and reloaded.\n\
         Check: the refusal count in the API log\n\
         After: {after}\n\
         Pass when: {bar}{more}"
    )
}

fn handoff(environment: &str) -> String {
    check_line(
        &format!("24 hours from the {environment} deployment"),
        BAR,
        "",
    )
}

/// Two workers of one repository, the first with one Active task.
struct Hive {
    store: TaskStore,
    queen: WorkerId,
    first: WorkerProfile,
    second: WorkerProfile,
    /// The first worker's session.
    session: WorkerSessionId,
    task: TaskId,
}

fn worker(store: &TaskStore, name: &str, folder: &str, at: i64) -> WorkerProfile {
    let profile = store
        .create_worker(name, ProviderKind::ClaudeCode, folder, false, at)
        .unwrap();
    store
        .set_worker_repository(profile.id, Some(REPOSITORY))
        .unwrap();
    profile
}

fn live(store: &TaskStore, worker: WorkerId) -> WorkerSessionId {
    let session = WorkerSessionId::new();
    store.bind_worker_session(worker, session).unwrap();
    session
}

fn hive() -> Hive {
    hive_in(TaskStore::in_memory().unwrap())
}

fn hive_in(store: TaskStore) -> Hive {
    let queen = store.ensure_queen("/hive").unwrap().id;
    let first = worker(&store, "Builder", "/workspace", 1);
    let second = worker(&store, "Sibling", "/workspace-2", 2);
    let session = live(&store, first.id);
    let task = store
        .create_task("Stop the refusal storm", "/workspace")
        .unwrap()
        .id;
    store.transition_task(task, TaskState::Ready).unwrap();
    store.assign_task_to_worker(task, first.id).unwrap();
    store.transition_task(task, TaskState::Active).unwrap();
    Hive {
        store,
        queen,
        first,
        second,
        session,
        task,
    }
}

impl Hive {
    /// One whose task is handed in with a check that came due `ago` seconds
    /// ago, and closed by its production deployment.
    fn due_for(ago: i64) -> Self {
        let hive = hive();
        hive.hand_in(&handoff("production"));
        hive.park();
        hive.deploy("production", hive.now() - DAY - ago);
        assert_eq!(hive.state(hive.task), TaskState::Completed);
        hive
    }

    fn now(&self) -> i64 {
        self.store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn hand_in(&self, note: &str) {
        self.store
            .transition_task_with_note(self.task, TaskState::Review, note)
            .unwrap();
    }

    /// Merged, so its production deployment closes it.
    fn park(&self) {
        self.store
            .transition_task(self.task, TaskState::AwaitingRelease)
            .unwrap();
    }

    fn deploy(&self, environment: &str, at: i64) {
        self.store
            .record_task_deployment(self.task, environment, "v1.2.3", at)
            .unwrap();
    }

    fn state(&self, task: TaskId) -> TaskState {
        self.store.get_task(task).unwrap().state
    }

    fn check(&self) -> TaskCheck {
        let mut checks = self.store.get_task(self.task).unwrap().checks;
        assert_eq!(checks.len(), 1, "{checks:?}");
        checks.remove(0)
    }

    fn tasks(&self) -> i64 {
        self.store
            .connection()
            .unwrap()
            .query_row("SELECT count(*) FROM tasks", [], |row| row.get(0))
            .unwrap()
    }

    fn says(&self, words: &[&str]) -> bool {
        self.store
            .list_task_activity(self.task, 100)
            .unwrap()
            .events
            .iter()
            .any(|line| words.iter().all(|word| line.note.contains(word)))
    }

    fn pass_at(&self, at: i64, resting: &[WorkerSessionId]) -> Vec<CheckMove> {
        self.store
            .settle_shared_work(at, &resting.iter().copied().collect::<HashSet<_>>())
            .unwrap()
            .checks
    }

    /// Delivers whatever message waits, and returns what each says.
    fn deliver(&self, at: i64) -> Vec<(WorkerId, String)> {
        self.store
            .claim_task_messages(at)
            .unwrap()
            .into_iter()
            .map(|claim| {
                assert!(
                    self.store
                        .task_message_claim_can_submit(&claim, at)
                        .unwrap()
                );
                assert!(
                    self.store
                        .finish_task_message(&claim, TaskMessageResult::Delivered, at)
                        .unwrap()
                );
                (claim.message.recipient_worker_id, claim.message.body)
            })
            .collect()
    }

    fn answer(
        &self,
        worker: WorkerId,
        answer: CheckAnswer,
        read: &str,
    ) -> Result<TaskCheck, TaskStoreError> {
        self.store.record_check_result(
            self.check().id,
            worker,
            &CheckReport {
                answer,
                read: read.to_owned(),
                pass_when: Some(BAR.to_owned()),
            },
            self.now(),
        )
    }
}

const PASS: CheckAnswer = CheckAnswer::Pass { early: None };

fn refusal(result: Result<TaskCheck, TaskStoreError>) -> String {
    match result.unwrap_err() {
        TaskStoreError::InvalidCheck(why) => why,
        other => panic!("not refused as a check: {other:?}"),
    }
}

/// The whole path of one that passes: no task, a short read for a free worker
/// when it is due, and one line on the finished task.
#[test]
fn a_check_line_files_no_task_and_its_pass_is_a_line_on_the_finished_task() {
    let hive = hive();
    hive.hand_in(&handoff("production"));
    assert_eq!(hive.tasks(), 1, "nothing was filed");
    let kept = hive.check();
    assert_eq!(kept.checks_task_id, hive.task);
    assert_eq!(kept.pass_when, BAR);
    assert_eq!((kept.started_at, kept.due_at), (None, None));
    // Handed in again after a return, it is still one check.
    hive.store
        .transition_task(hive.task, TaskState::Active)
        .unwrap();
    hive.hand_in(&handoff("production"));
    assert_eq!(hive.check().id, kept.id);

    let now = hive.now();
    hive.park();
    hive.deploy("production", now - 3600);
    assert_eq!(hive.state(hive.task), TaskState::Completed);
    let due = now - 3600 + DAY;
    assert_eq!(hive.check().due_at, Some(due));
    assert!(hive.pass_at(due - 1, &[hive.session]).is_empty(), "not due");

    assert_eq!(
        hive.pass_at(due, &[hive.session]),
        [CheckMove::Given(kept.id, hive.first.id)]
    );
    assert_eq!(hive.check().with_worker, Some(hive.first.id));
    // Its task has closed, and the message still arrives.
    let said = hive.deliver(due);
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].0, hive.first.id);
    for part in [
        BAR,
        "the refusal count in the API log",
        &kept.id.to_string(),
    ] {
        assert!(said[0].1.contains(part), "{part}: {}", said[0].1);
    }
    assert_eq!(
        hive.store.check_in_hand(hive.first.id).unwrap().unwrap().id,
        kept.id
    );
    assert!(
        hive.pass_at(due + 1, &[hive.session]).is_empty(),
        "given once"
    );

    let answered = hive
        .store
        .record_check_result(
            kept.id,
            hive.first.id,
            &CheckReport {
                answer: PASS,
                read: READ.to_owned(),
                pass_when: Some(format!("{BAR}.")),
            },
            due + 60,
        )
        .unwrap();
    assert_eq!(answered.result, Some(CheckResult::Pass));
    assert_eq!(answered.reading.as_deref(), Some(READ));
    assert_eq!(
        (answered.with_worker, answered.follow_up_task_id),
        (None, None)
    );
    assert_eq!(hive.tasks(), 1, "a pass files nothing");
    assert_eq!(hive.state(hive.task), TaskState::Completed);
    assert!(hive.says(&["passed, read by Builder", READ, BAR]));
    assert!(hive.store.open_checks(None).unwrap().is_empty());
    assert!(refusal(hive.answer(hive.first.id, PASS, READ)).contains("already answered: pass"));
}

#[test]
fn a_failed_check_files_one_task_the_repository_shares() {
    let hive = Hive::due_for(60);
    hive.store
        .connection()
        .unwrap()
        .execute(
            "UPDATE tasks SET priority = 'high' WHERE id = ?1",
            [hive.task.to_string()],
        )
        .unwrap();
    let failed = hive
        .answer(
            hive.first.id,
            CheckAnswer::Fail,
            "9 refusals in the 14:00 hour",
        )
        .unwrap();
    assert_eq!(hive.tasks(), 2);
    let follow_up = failed.follow_up_task_id.unwrap();
    let task = hive.store.get_task(follow_up).unwrap();
    assert_eq!(task.state, TaskState::Ready);
    assert_eq!(task.assigned_worker_id, None);
    assert_eq!(
        task.priority,
        TaskPriority::Normal,
        "not the checked task's"
    );
    assert_eq!(
        task.title,
        "Follow-up: Stop the refusal storm failed its check"
    );
    for part in ["9 refusals in the 14:00 hour", BAR, &hive.task.to_string()] {
        assert!(task.description.contains(part), "{}", task.description);
    }
    assert!(hive.says(&["failed, read by Builder", &follow_up.to_string()]));

    hive.pass_at(hive.now(), &[]);
    assert!(hive.store.task_is_shared(follow_up).unwrap());
    // Whoever takes it reads the work that failed.
    hive.store
        .assign_task_to_worker(follow_up, hive.second.id)
        .unwrap();
    assert!(
        hive.store
            .worker_reads_linked_task(hive.second.id, hive.task)
            .unwrap()
    );
}

#[test]
fn a_wrongly_written_check_line_refuses_the_whole_handoff() {
    let hive = hive();
    let refused = hive
        .store
        .transition_task_with_note(
            hive.task,
            TaskState::Review,
            "Check: the refusal count\nPass when: fewer than 5 an hour",
        )
        .unwrap_err();
    let TaskStoreError::InvalidCheck(said) = refused else {
        panic!("refused as a Check line: {refused:?}");
    };
    assert!(said.contains("After:"), "{said}");
    assert_eq!(hive.state(hive.task), TaskState::Active);
    assert!(hive.store.get_task(hive.task).unwrap().checks.is_empty());
}

#[test]
fn a_deployment_recorded_before_the_handoff_starts_the_clock_at_once() {
    let hive = hive();
    hive.hand_in("Merged.");
    let at = hive.now() - 3600;
    for (environment, at) in [
        ("production", at),
        // A later staging record does not hide the production one, nor does a
        // later production one: it has been live since the first (ADR 0232).
        ("staging slot", at + 60),
        ("production", at + 120),
    ] {
        hive.store
            .record_partial_task_deployment(hive.task, environment, "v1.2.3", at)
            .unwrap();
    }
    hive.store
        .transition_task(hive.task, TaskState::Active)
        .unwrap();
    hive.hand_in(&handoff("production"));
    assert_eq!(hive.check().due_at, Some(at + DAY));
}

#[test]
fn a_running_clock_moves_back_to_when_the_change_went_live_and_never_forward() {
    let hive = hive();
    hive.hand_in(&handoff("production"));
    let recorded = hive.now();
    hive.deploy("production", recorded);
    let went_live = recorded - 5 * 3600;
    hive.deploy("production", went_live);
    assert_eq!(hive.check().due_at, Some(went_live + DAY));
    assert!(hive.says(&["is now due"]));
    hive.deploy("production", went_live + 3600);
    assert_eq!(hive.check().due_at, Some(went_live + DAY));

    // One put back to be read later keeps that date.
    let again_at = hive.now() + 3 * DAY;
    hive.answer(
        hive.first.id,
        CheckAnswer::Later { again_at },
        "Too few requests so far.",
    )
    .unwrap();
    hive.deploy("production", went_live - 3600);
    let check = hive.check();
    assert_eq!(check.started_at, Some(went_live - 3600));
    assert_eq!(check.due_at, Some(again_at));
}

/// ADR 0261: work that closes with no deployment recorded counts from its
/// closing, and abandoned work takes its unstarted check with it.
#[test]
fn a_closing_settles_a_check_no_deployment_started() {
    let hive = hive();
    hive.hand_in(&check_line(
        "at once from the production deployment",
        BAR,
        "",
    ));
    hive.store
        .record_task_commits(
            hive.task,
            "/workspace",
            swarm_domain::CommitRepositoryState::Read,
            &[],
            hive.now(),
        )
        .unwrap();
    let before = hive.now();
    let swept = hive
        .store
        .settle_reviewed_work_without_deployment_page(before, None)
        .unwrap();
    assert_eq!(swept.closed, [hive.task]);
    let due = hive.check().due_at;
    assert!(due.is_some_and(|due| (before..=hive.now()).contains(&due)));
    assert!(hive.says(&["Closed with no production deployment"]));

    let given_up = self::hive();
    given_up.hand_in(&handoff("production"));
    given_up
        .store
        .transition_task(given_up.task, TaskState::Abandoned)
        .unwrap();
    let check = given_up.check();
    assert_eq!(check.result, Some(CheckResult::Dropped));
    assert!(check.reading.unwrap().contains("nothing to check"));

    // One already counting a real deployment runs on.
    let shipped = self::hive();
    shipped.hand_in(&handoff("production"));
    shipped.deploy("production", shipped.now() - 3600);
    shipped
        .store
        .transition_task(shipped.task, TaskState::Abandoned)
        .unwrap();
    assert_eq!(shipped.check().result, None);
}

/// A go-live recorded after the task closed still counts (ADR 0232).
#[test]
fn a_deployment_recorded_after_the_closing_moves_its_check_back() {
    let hive = hive();
    hive.hand_in(&handoff("production"));
    hive.store
        .transition_task_with_note(hive.task, TaskState::Completed, "Read the rows back.")
        .unwrap();
    let due = hive.check().due_at.unwrap();
    let went_live = hive.now() - 3 * 3600;
    hive.deploy("production", went_live);
    assert_eq!(hive.check().due_at, Some(went_live + DAY));
    assert!(went_live + DAY < due);
}

fn card_on(hive: &Hive, task: TaskId) -> String {
    hive.store
        .create_decision_request(&NewDecisionRequest {
            requesting_worker_id: hive.first.id,
            task_id: Some(task),
            kind: DecisionRequestKind::Input,
            urgency: DecisionUrgency::Normal,
            title: "Pass this check now?",
            summary: "It has read 21 of its 24 hours with no refusal storm.",
            reason: "An early pass is the operator's call",
            risk: "",
            evidence: "",
            suggested_action: "Pass it now",
            allowed_actions: &["Pass it now".to_owned(), "Wait for its time".to_owned()],
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        })
        .unwrap()
        .id
        .to_string()
}

/// Before it is due, a pass needs a count or the operator's answer. A fail
/// needs neither, once it has started.
#[test]
fn a_pass_before_its_time_needs_a_count_or_the_operators_answer() {
    let hive = hive();
    hive.hand_in(&handoff("production"));
    assert!(refusal(hive.answer(hive.first.id, CheckAnswer::Fail, READ)).contains("not started"));
    hive.deploy("production", hive.now() - 21 * 3600);

    let said = refusal(hive.answer(hive.first.id, PASS, READ));
    assert!(
        said.contains("another 3 hours") && said.contains("decision <its full id>"),
        "{said}"
    );
    // A card on the finished task, once the operator has answered it.
    let card = card_on(&hive, hive.task);
    let early = |card: &str| CheckAnswer::Pass {
        early: Some(EarlyPass::Operator(card.to_owned())),
    };
    assert!(refusal(hive.answer(hive.first.id, early(&card), READ)).contains("not the operator's"));
    hive.store
        .resolve_decision_request(card.parse().unwrap(), "Pass it now", "", "operator")
        .unwrap();
    let passed = hive.answer(hive.first.id, early(&card), READ).unwrap();
    assert_eq!(passed.result, Some(CheckResult::Pass));
    assert!(hive.says(&["passed", &card, "\"Pass it now\""]));

    for (answer, said) in [
        (
            CheckAnswer::Pass {
                early: Some(EarlyPass::Count),
            },
            "a count read at one moment",
        ),
        (CheckAnswer::Fail, "a bar that has broken cannot pass"),
    ] {
        let hive = self::hive();
        hive.hand_in(&handoff("production"));
        hive.deploy("production", hive.now() - 3600);
        hive.answer(hive.first.id, answer, READ).unwrap();
        assert!(hive.says(&[said]), "{said}");
    }
}

#[test]
fn an_answer_quotes_the_bar_and_is_given_by_those_it_concerns() {
    let hive = Hive::due_for(60);
    let report = |bar: &str| CheckReport {
        answer: PASS,
        read: "9 an hour".to_owned(),
        pass_when: Some(bar.to_owned()),
    };
    let said = refusal(hive.store.record_check_result(
        hive.check().id,
        hive.first.id,
        &report("fewer than 10 an hour"),
        hive.now(),
    ));
    assert!(said.contains(BAR), "{said}");

    let outsider = hive
        .store
        .create_worker("Other", ProviderKind::ClaudeCode, "/elsewhere", false, 3)
        .unwrap();
    for (reader, reads) in [(None, 1), (Some(hive.second.id), 1), (Some(outsider.id), 0)] {
        assert_eq!(hive.store.open_checks(reader).unwrap().len(), reads);
    }
    assert!(refusal(hive.answer(outsider.id, PASS, READ)).contains("do not work in"));
    assert!(
        refusal(hive.answer(hive.second.id, CheckAnswer::Dropped, "Nothing left."))
            .contains("Only Queen")
    );
    let unknown =
        hive.store
            .record_check_result(CheckId::new(), hive.first.id, &report(BAR), hive.now());
    assert!(refusal(unknown).contains("No check has the id"));
    assert_eq!(hive.check().result, None, "a refusal changes nothing");

    let dropped = hive
        .answer(
            hive.queen,
            CheckAnswer::Dropped,
            "The log it reads is gone.",
        )
        .unwrap();
    assert_eq!(dropped.result, Some(CheckResult::Dropped));
    assert_eq!(hive.tasks(), 1);
}

/// A sibling may answer it too, and one that needs more than a read becomes
/// one task that says what it needs.
#[test]
fn a_check_that_takes_more_than_a_read_becomes_one_task() {
    let hive = hive();
    hive.hand_in(&check_line(
        "24 hours from the production deployment",
        BAR,
        "\nStays with me: the signed-in browser profile",
    ));
    hive.deploy("production", hive.now() - DAY);
    assert_eq!(hive.check().stays_with, Some(hive.first.id));
    let moved = hive
        .answer(
            hive.second.id,
            CheckAnswer::NeedsWork,
            "The log moved, so a reader for the new one.",
        )
        .unwrap();
    assert_eq!(moved.result, Some(CheckResult::Task));
    let filed = hive
        .store
        .get_task(moved.follow_up_task_id.unwrap())
        .unwrap();
    assert_eq!(filed.state, TaskState::Ready);
    for part in [
        "a reader for the new one",
        BAR,
        "kept it with Builder: the signed-in browser profile",
    ] {
        assert!(filed.description.contains(part), "{}", filed.description);
    }
    assert!(hive.says(&["takes more than a read", &filed.id.to_string()]));
}

/// A release closes its task, and a check on development that nobody recorded
/// counts from it.
#[test]
fn a_release_starts_the_check_its_environment_never_reached() {
    let hive = hive();
    hive.hand_in(&handoff("development"));
    hive.park();
    let live = hive.now() - 600;
    hive.deploy("production", live);
    assert_eq!(hive.state(hive.task), TaskState::Completed);
    assert_eq!(hive.check().due_at, Some(live + DAY));
}

/// Whoever is given a check may read the finished task it is kept with, until
/// it answers.
#[test]
fn the_worker_given_a_check_may_read_its_task() {
    let hive = Hive::due_for(60);
    let sibling = live(&hive.store, hive.second.id);
    let reads = || {
        hive.store
            .worker_reads_linked_task(hive.second.id, hive.task)
            .unwrap()
    };
    assert!(!reads());
    assert_eq!(hive.pass_at(hive.now(), &[sibling]).len(), 1);
    assert!(reads());
    hive.answer(hive.second.id, PASS, READ).unwrap();
    assert!(!reads());
}

#[test]
fn one_that_cannot_be_read_yet_comes_back_at_its_time() {
    let hive = Hive::due_for(60);
    let now = hive.now();
    let due = now + 5 * 3600;
    assert_eq!(hive.pass_at(now, &[hive.session]).len(), 1);
    hive.answer(
        hive.first.id,
        CheckAnswer::Later { again_at: due },
        "The nightly run has not happened.",
    )
    .unwrap();
    let check = hive.check();
    assert_eq!((check.result, check.with_worker), (None, None));
    assert_eq!(check.due_at, Some(due));
    assert!(hive.says(&["comes back", "The nightly run has not happened."]));
    assert!(
        hive.deliver(now).is_empty(),
        "the message that had not gone out was taken back"
    );
    assert!(hive.pass_at(due - 1, &[hive.session]).is_empty());
    assert_eq!(hive.pass_at(due, &[hive.session]).len(), 1);
}

fn ready(hive: &Hive, title: &str, priority: &str) -> TaskId {
    let task = hive
        .store
        .create_task_with_details(title, "", priority.parse().unwrap(), "/workspace")
        .unwrap()
        .id;
    hive.store.transition_task(task, TaskState::Ready).unwrap();
    task
}

/// ADR 0291's place for a due check: after urgent work, before the rest. The
/// worker that has one is given nothing else until it answers.
#[test]
fn a_due_check_goes_after_urgent_work_and_before_the_rest() {
    let hive = Hive::due_for(60);
    let now = hive.now();
    let ordinary = ready(&hive, "Ordinary work", "high");
    let urgent = ready(&hive, "Urgent work", "urgent");
    let pass = hive
        .store
        .settle_shared_work(now, &HashSet::from([hive.session]))
        .unwrap();
    assert_eq!(pass.handed_over, [(urgent, hive.first.id)]);
    assert!(pass.checks.is_empty(), "{pass:?}");

    let sibling = live(&hive.store, hive.second.id);
    let pass = hive
        .store
        .settle_shared_work(now, &HashSet::from([sibling]))
        .unwrap();
    assert_eq!(
        pass.checks,
        [CheckMove::Given(hive.check().id, hive.second.id)]
    );
    assert!(pass.handed_over.is_empty(), "one thing at a time");
    // Nor is it briefed on work of its own meanwhile.
    hive.store
        .assign_task_to_worker(ordinary, hive.second.id)
        .unwrap();
    let briefed = |hive: &Hive| {
        hive.store
            .claim_task_dispatches(now, &HashSet::new())
            .unwrap()
            .iter()
            .any(|brief| brief.worker_id == hive.second.id)
    };
    assert!(!briefed(&hive));
    assert!(
        hive.store
            .spare_worker(hive.second.id, now)
            .unwrap()
            .unwrap()
            .holds_active,
        "a spare worker with a check is not stood down"
    );
    hive.deliver(now);
    hive.answer(hive.second.id, PASS, READ).unwrap();
    assert!(briefed(&hive));
}

/// The worker that did the work reads it when it is free, and only the named
/// one when the check says what it alone has.
#[test]
fn a_check_goes_to_the_worker_that_did_the_work_first() {
    let hive = Hive::due_for(60);
    let now = hive.now();
    let sibling = live(&hive.store, hive.second.id);
    assert_eq!(
        hive.pass_at(now, &[sibling, hive.session]),
        [CheckMove::Given(hive.check().id, hive.first.id)]
    );

    let hive = self::hive();
    hive.hand_in(&check_line(
        "24 hours from the production deployment",
        BAR,
        "\nStays with me: the signed-in browser profile",
    ));
    hive.deploy("production", now - 2 * DAY);
    let sibling = live(&hive.store, hive.second.id);
    assert!(hive.pass_at(now, &[sibling]).is_empty());
    assert_eq!(hive.pass_at(now, &[hive.session]).len(), 1);
}

/// With nobody of the repository running, its main worker is woken by the
/// message, unless somebody put it to sleep.
#[test]
fn a_check_nobody_running_can_read_wakes_the_main_worker() {
    let hive = Hive::due_for(60);
    let now = hive.now();
    assert!(
        hive.pass_at(now, &[]).is_empty(),
        "its worker runs and is busy, so it waits"
    );
    hive.store.release_worker_session(hive.session).unwrap();
    hive.store
        .put_worker_to_sleep(
            hive.first.id,
            crate::SleepBy::Operator,
            Some("Nothing to do tonight"),
            now,
        )
        .unwrap();
    assert!(hive.pass_at(now, &[]).is_empty(), "put to sleep on purpose");
    hive.store.end_worker_sleep(hive.first.id).unwrap();
    assert_eq!(
        hive.pass_at(now, &[]),
        [CheckMove::Given(hive.check().id, hive.first.id)]
    );
    assert_eq!(
        hive.store
            .workers_owed_a_waiting_delivery(now + 600, 600)
            .unwrap(),
        [hive.first.id]
    );
    // It is given the time to wake.
    hive.pass_at(now + 3600, &[]);
    assert_eq!(hive.check().with_worker, Some(hive.first.id));
}

/// ADR 0330: a worker the operator keeps out of shared work is given no due
/// check of its repository, though it rests and did the work. The other
/// worker is woken for it, as when nobody who could read it runs.
#[test]
fn a_worker_kept_out_of_shared_work_is_given_no_check_of_its_repository() {
    let hive = Hive::due_for(60);
    let now = hive.now();
    hive.store
        .update_worker_profile(
            hive.first.id,
            &crate::WorkerProfileEdit {
                no_shared_work: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        hive.pass_at(now, &[hive.session]),
        [CheckMove::Given(hive.check().id, hive.second.id)],
        "it rests and did the work, so it would have had it"
    );
    assert_eq!(
        hive.store
            .workers_owed_a_waiting_delivery(now + 600, 600)
            .unwrap(),
        [hive.second.id],
        "the other is woken for it"
    );
}

/// A check never disappears: left by three workers it becomes one task, and
/// one whose message never arrived counts against nobody.
#[test]
fn a_check_nobody_answers_is_given_out_again_then_becomes_a_task() {
    let hive = Hive::due_for(60);
    let mut at = hive.now();
    let sibling = live(&hive.store, hive.second.id);
    let resting = [hive.session, sibling];
    let id = hive.check().id;
    assert_eq!(
        hive.pass_at(at, &resting),
        [CheckMove::Given(id, hive.first.id)]
    );
    // Its message never left the queue, so whoever has not had it gets it.
    at += 31 * 60;
    assert_eq!(
        hive.pass_at(at, &resting),
        [CheckMove::Given(id, hive.second.id)]
    );
    for _ in 0..2 {
        assert_eq!(hive.deliver(at).len(), 1, "only the open hand-out's");
        assert!(hive.pass_at(at, &resting).is_empty());
        assert!(hive.pass_at(at + 9 * 60, &resting).is_empty());
        at += 10 * 60;
        assert!(matches!(
            hive.pass_at(at, &resting)[..],
            [CheckMove::Given(..)]
        ));
    }
    assert_eq!(hive.deliver(at).len(), 1);
    assert!(hive.pass_at(at, &resting).is_empty());
    at += 10 * 60;
    let [CheckMove::Filed(task)] = hive.pass_at(at, &resting)[..] else {
        panic!("three workers left it");
    };
    let check = hive.check();
    assert_eq!(check.result, Some(CheckResult::Task));
    assert_eq!(check.follow_up_task_id, Some(task));
    assert_eq!(hive.tasks(), 2);
}

/// Its ten minutes count from when its worker came to rest, and start over
/// when it works again, so a long read is not taken from under it.
#[test]
fn a_check_stays_with_a_worker_still_reading_it() {
    let hive = Hive::due_for(60);
    let at = hive.now();
    let sibling = live(&hive.store, hive.second.id);
    hive.pass_at(at, &[hive.session]);
    assert_eq!(hive.deliver(at).len(), 1);
    for (minute, resting) in [(11, true), (20, true), (22, false), (25, true), (34, true)] {
        let resting = if resting {
            vec![hive.session, sibling]
        } else {
            vec![sibling]
        };
        assert!(hive.pass_at(at + minute * 60, &resting).is_empty());
        assert_eq!(
            hive.check().with_worker,
            Some(hive.first.id),
            "minute {minute}"
        );
    }
    assert_eq!(
        hive.pass_at(at + 35 * 60, &[hive.session, sibling]),
        [CheckMove::Given(hive.check().id, hive.second.id)]
    );
}

/// The worker a check names may be a spare one the operator's limits keep
/// asleep. After three wakes it did not answer, the check is a task.
#[test]
fn a_check_its_worker_never_wakes_for_becomes_a_task() {
    let hive = hive();
    hive.hand_in(&check_line(
        "24 hours from the production deployment",
        BAR,
        "\nStays with me: the signed-in browser profile",
    ));
    let mut at = hive.now();
    hive.deploy("production", at - DAY);
    hive.store.release_worker_session(hive.session).unwrap();
    let id = hive.check().id;
    for _ in 0..3 {
        assert_eq!(hive.pass_at(at, &[]), [CheckMove::Given(id, hive.first.id)]);
        assert!(hive.pass_at(at + 2 * 3600 - 1, &[]).is_empty());
        at += 2 * 3600;
    }
    assert!(matches!(hive.pass_at(at, &[])[..], [CheckMove::Filed(_)]));
}

#[test]
fn a_check_in_a_repository_nobody_works_in_becomes_a_task_for_queen() {
    let hive = Hive::due_for(60);
    hive.store
        .connection()
        .unwrap()
        .execute(
            "UPDATE tasks SET workspace = '/nobody' WHERE id = ?1",
            [hive.task.to_string()],
        )
        .unwrap();
    // Its own worker may still answer it, and nobody else's is told so.
    assert!(refusal(hive.answer(hive.second.id, PASS, READ)).contains("do not work in"));
    let [CheckMove::Filed(task)] = hive.pass_at(hive.now(), &[hive.session])[..] else {
        panic!("nobody can read it");
    };
    let filed = hive.store.get_task(task).unwrap();
    assert_eq!(
        (filed.state, filed.assigned_worker_id),
        (TaskState::Ready, None)
    );
}

/// Files an old Check task on the hive's task, as a build before ADR 0324 did.
fn old_check(hive: &Hive, what: &str, state: TaskState, due_at: Option<i64>) -> TaskId {
    let task = hive
        .store
        .create_task(&format!("Check: {what}"), "/workspace")
        .unwrap()
        .id;
    hive.store.transition_task(task, TaskState::Ready).unwrap();
    hive.store
        .assign_task_to_worker(task, hive.first.id)
        .unwrap();
    let connection = hive.store.connection().unwrap();
    connection
        .execute(
            "INSERT INTO task_checks (task_id, checks_task_id, what, after_seconds, environment,
                 pass_when, filed_at, started_at, due_at)
             VALUES (?1, ?2, ?3, 3600, 'production', 'It holds', 5, ?4 - 3600, ?4)",
            params![task.to_string(), hive.task.to_string(), what, due_at],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO task_activity (task_id, kind, from_state, to_state, note, actor_kind)
             VALUES (?1, 'state_changed', 'ready', ?2, 'What was said of it', 'system')",
            params![task.to_string(), state.to_string()],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE tasks SET state = ?2 WHERE id = ?1",
            params![task.to_string(), state.to_string()],
        )
        .unwrap();
    task
}

/// ADR 0324's step: every old Check is kept with the task it read, under its
/// own id, and the open ones stop being tasks.
#[test]
fn the_step_moves_every_check_task_to_the_task_it_reads() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("checks.sqlite");
    let hive = hive_in(TaskStore::open(&path).unwrap());
    let due = hive.now() + 7200;
    let waiting = old_check(&hive, "waiting", TaskState::Blocked, None);
    let put_back = old_check(&hive, "put back", TaskState::Blocked, Some(due));
    let came_due = old_check(&hive, "came due", TaskState::Ready, Some(due - 9000));
    let passed = old_check(&hive, "passed", TaskState::Review, Some(due - 9000));
    let given_up = old_check(&hive, "given up", TaskState::Abandoned, None);
    let asked = old_check(&hive, "asked", TaskState::Blocked, Some(due));
    card_on(&hive, asked);
    {
        let connection = hive.store.connection().unwrap();
        connection
            .execute(
                "UPDATE task_checks SET result = 'pass' WHERE task_id = ?1",
                [passed.to_string()],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE tasks SET blocked_until = ?2 WHERE id = ?1",
                params![put_back.to_string(), due + 600],
            )
            .unwrap();
        connection
            .execute_batch(&format!(
                "DROP TABLE check_hand_outs; DROP TABLE kept_checks;
                 PRAGMA user_version = {};",
                crate::KEPT_CHECKS_SCHEMA_MARKER - 1
            ))
            .unwrap();
    }
    let hive_task = hive.task;
    drop(hive);

    let store = TaskStore::open(&path).unwrap();
    store.verify_integrity().unwrap();
    let kept = store.get_task(hive_task).unwrap().checks;
    assert_eq!(kept.len(), 6);
    let of = |task: TaskId| {
        kept.iter()
            .find(|check| check.id.to_string() == task.to_string())
            .unwrap()
    };
    for (task, due_at) in [
        (waiting, None),
        (put_back, Some(due + 600)),
        (came_due, Some(due - 9000)),
    ] {
        let check = of(task);
        assert_eq!(
            (check.result, check.due_at),
            (None, due_at),
            "{}",
            check.what
        );
        let old = store.get_task(task).unwrap();
        assert_eq!(old.state, TaskState::Abandoned);
        let events = store.list_task_activity(task, 10).unwrap().events;
        assert!(
            events
                .iter()
                .any(|line| line.note.starts_with("Nothing was given up")),
            "{events:?}"
        );
    }
    assert_eq!(of(passed).result, Some(CheckResult::Pass));
    assert_eq!(of(passed).reading.as_deref(), Some("What was said of it"));
    assert_eq!(of(given_up).result, Some(CheckResult::Dropped));
    // The operator's answer would lead nowhere, so this one stays a task.
    assert_eq!(of(asked).result, Some(CheckResult::Task));
    assert_eq!(of(asked).follow_up_task_id, Some(asked));
    assert_ne!(store.get_task(asked).unwrap().state, TaskState::Abandoned);
    let open: i64 = store
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM task_assignments a JOIN kept_checks c ON c.id = a.task_id
             WHERE a.released_at IS NULL AND c.result IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(open, 0, "nobody holds one");
}

/// The old step of ADR 0233 still widens what it finds.
#[test]
fn the_at_once_step_keeps_every_check_and_widens_after() {
    let hive = hive();
    let check = old_check(&hive, "refusals", TaskState::Blocked, Some(9000));
    let mut connection = hive.store.connection().unwrap();
    let transaction = connection.transaction().unwrap();
    // The table as schema 252 left it.
    transaction
        .execute_batch("ALTER TABLE task_checks RENAME TO kept;")
        .unwrap();
    super::migrate_task_checks(&transaction, 252).unwrap();
    transaction
        .execute_batch("INSERT INTO task_checks SELECT * FROM kept; DROP TABLE kept;")
        .unwrap();
    let at_once = "UPDATE task_checks SET after_seconds = 0, due_at = started_at
                   WHERE task_id = ?1";
    assert!(
        transaction.execute(at_once, [check.to_string()]).is_err(),
        "schema 252 refuses at once"
    );
    super::migrate_check_at_once(&transaction, 253).unwrap();
    assert_eq!(
        transaction.execute(at_once, [check.to_string()]).unwrap(),
        1
    );
}
