use swarm_domain::{ProviderKind, TaskState, WorkerId, WorkerSessionId};

use super::*;

const NOW: i64 = 2_000_000_000;

fn waiting(note: &str) -> (TaskStore, TaskId, WorkerId) {
    let store = TaskStore::in_memory().unwrap();
    let worker = store
        .create_worker(
            "Petal",
            ProviderKind::ClaudeCode,
            "/fictional/petal",
            false,
            1,
        )
        .unwrap()
        .id;
    store
        .bind_worker_session(worker, WorkerSessionId::new())
        .unwrap();
    let task = store
        .create_task("Payments", "/fictional/petal")
        .unwrap()
        .id;
    store.transition_task(task, TaskState::Ready).unwrap();
    store.assign_task_to_worker(task, worker).unwrap();
    store.transition_task(task, TaskState::Active).unwrap();
    store
        .transition_task_with_note(task, TaskState::Blocked, note)
        .unwrap();
    (store, task, worker)
}

fn image(byte_len: u64) -> NewDecisionImage {
    NewDecisionImage {
        id: uuid::Uuid::now_v7(),
        media_type: "image/png".into(),
        byte_len,
    }
}

fn last_note(store: &TaskStore, task: TaskId) -> String {
    store
        .connection()
        .unwrap()
        .query_row(
            "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'noted'
             ORDER BY sequence DESC LIMIT 1",
            [task.to_string()],
            |row| row.get(0),
        )
        .unwrap()
}

const WAIT: &str = "Waiting on: operator\nNeeds: Sign in to the dashboard";

#[test]
fn screenshots_are_kept_with_the_answer_and_its_worker_is_told_how_many() {
    let (store, task, worker) = waiting(WAIT);
    let sent = [image(10), image(20)];
    store
        .answer_operator_wait_with_images(task, "It says this.", &sent, NOW)
        .unwrap();

    let kept = store.wait_images(task).unwrap();
    assert_eq!(
        kept.iter().map(|image| image.id).collect::<Vec<_>>(),
        sent.iter().map(|image| image.id).collect::<Vec<_>>()
    );
    assert!(store.wait_image(task, sent[0].id).unwrap().is_some());
    assert!(
        store
            .wait_image(TaskId::new(), sent[0].id)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .kept_decision_image_ids()
            .unwrap()
            .contains(&sent[1].id)
    );
    assert!(
        last_note(&store, task).ends_with(
            "Their answer: It says this.\nSent with 2 screenshots, which swarm_read_decision_image shows."
        ),
        "{}",
        last_note(&store, task)
    );
    let told = store.take_untold_answer(task, worker).unwrap().unwrap();
    assert_eq!(told.images, 2);

    // A later answer without any does not count the earlier one's.
    store
        .transition_task_with_note(task, TaskState::Blocked, WAIT)
        .unwrap();
    store.answer_operator_wait(task, "Go on.", NOW + 1).unwrap();
    assert_eq!(
        store
            .take_untold_answer(task, worker)
            .unwrap()
            .unwrap()
            .images,
        0
    );
    assert_eq!(store.wait_images(task).unwrap().len(), 2);
}

#[test]
fn a_refused_answer_keeps_no_screenshot_and_refused_screenshots_leave_the_wait_owed() {
    let (store, task, _) = waiting(WAIT);
    let answer = |words: &str, images: &[NewDecisionImage]| {
        store.answer_operator_wait_with_images(task, words, images, NOW)
    };
    assert!(answer(" ", &[image(10)]).is_err());
    assert!(matches!(
        answer("Five.", &[image(1), image(1), image(1), image(1), image(1)]),
        Err(TaskStoreError::TooManyDecisionImages { .. })
    ));
    assert!(matches!(
        answer("Too big.", &[image(3_932_161)]),
        Err(TaskStoreError::InvalidDecisionImage)
    ));
    assert!(store.wait_images(task).unwrap().is_empty());
    assert_eq!(store.operator_waits(0).unwrap().len(), 1);

    answer("Done with.", &[]).unwrap();
    // Nothing is owed now, so a second answer records nothing either.
    assert!(matches!(
        answer("Again.", &[image(10)]),
        Err(TaskStoreError::NotFound)
    ));
    assert!(store.wait_images(task).unwrap().is_empty());
}

#[test]
fn screenshots_go_ninety_days_after_their_answer_when_the_next_ones_come() {
    let (store, task, _) = waiting(WAIT);
    let old = image(10);
    store
        .answer_operator_wait_with_images(task, "First.", std::slice::from_ref(&old), NOW)
        .unwrap();
    store
        .transition_task_with_note(task, TaskState::Blocked, WAIT)
        .unwrap();
    let new = image(10);
    store
        .answer_operator_wait_with_images(
            task,
            "Second.",
            std::slice::from_ref(&new),
            NOW + 90 * 86_400 + 1,
        )
        .unwrap();
    let kept = store.wait_images(task).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, new.id);
}
