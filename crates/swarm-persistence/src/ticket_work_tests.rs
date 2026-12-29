use swarm_domain::{Task, TaskId, TaskState};

use crate::jira::tests::{settle_as_the_coordinator, support_ticket_in_review};
use crate::{TaskStore, TaskStoreError};

const NOT_YET: &str = "We found the cause. The fix is not in place yet.";

/// A support ticket whose cause was found, and the task filed to fix it, which
/// names the ticket and is linked by nobody.
fn diagnosed(store: &TaskStore, confirm: bool) -> (Task, TaskId) {
    let (_, ticket) = support_ticket_in_review(store, confirm);
    let fix = filed(store, "Send the name with the form", "From IS-10736.");
    settle_as_the_coordinator(store, &ticket);
    (ticket, fix)
}

fn filed(store: &TaskStore, title: &str, description: &str) -> TaskId {
    let id = store.create_task(title, "/workspace").unwrap().id;
    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE tasks SET description = ?2 WHERE id = ?1",
            [id.to_string(), description.to_owned()],
        )
        .unwrap();
    id
}

fn finish(store: &TaskStore, id: TaskId) {
    for state in [
        TaskState::Ready,
        TaskState::Active,
        TaskState::Review,
        TaskState::Completed,
    ] {
        store.transition_task(id, state).unwrap();
    }
}

fn resolution(store: &TaskStore, ticket: &Task) -> Option<String> {
    store.jira_transition_state_for_task(ticket.id).unwrap()
}

/// THE OPERATOR: "until we're deployed nothing is done". IS-11153 offered
/// "Post reply and resolve" beside a reply saying the fix was not in place.
///
/// ABLATION: drop the readiness condition from any of the three reads, or
/// `ensure_live` from either press, and this fails.
#[test]
fn a_ticket_is_not_offered_for_resolution_while_its_fix_is_open() {
    let store = TaskStore::in_memory().unwrap();
    let (ticket, fix) = diagnosed(&store, true);
    store.follow_ticket_work().unwrap();
    assert_eq!(store.task_split_pieces(ticket.id).unwrap(), vec![fix]);
    assert!(store.held_jira_resolutions().unwrap().is_empty());
    assert!(matches!(
        store.confirm_jira_resolution(ticket.id),
        Err(TaskStoreError::TicketWorkNotLive)
    ));

    store
        .draft_jira_reply_by(None, ticket.id, NOT_YET, 1_500)
        .unwrap();
    let reply = store.jira_replies_awaiting().unwrap().remove(0);
    assert!(!reply.resolution_held);
    assert_eq!(reply.open_work.len(), 1);
    assert_eq!(reply.open_work[0].title, "Send the name with the form");
    assert_eq!(reply.worker_name.as_deref(), Some("Swarm"));
    assert!(matches!(
        store.post_jira_reply(ticket.id, NOT_YET, true, 1_600),
        Err(TaskStoreError::TicketWorkNotLive)
    ));
    // The reply itself still goes.
    let posted = store
        .post_jira_reply(ticket.id, NOT_YET, false, 1_600)
        .unwrap();
    assert!(!posted.resolution_follows);
    // Its author is not asked for another until the fix is live.
    assert!(store.ticket_replies_to_write().unwrap().is_empty());
    assert_eq!(resolution(&store, &ticket).as_deref(), Some("held"));
}

/// Merged and waiting for its release is not live.
#[test]
fn a_fix_waiting_for_its_release_still_holds_the_ticket() {
    let store = TaskStore::in_memory().unwrap();
    let (ticket, fix) = diagnosed(&store, true);
    for state in [
        TaskState::Ready,
        TaskState::Active,
        TaskState::Review,
        TaskState::AwaitingRelease,
    ] {
        store.transition_task(fix, state).unwrap();
    }
    store.follow_ticket_work().unwrap();
    assert!(matches!(
        store.confirm_jira_resolution(ticket.id),
        Err(TaskStoreError::TicketWorkNotLive)
    ));
}

/// Once the fix is live the requester is answered again, once, and only then
/// is the ticket offered.
///
/// ABLATION: compare the draft with anything but the time the work closed and
/// the stale draft counts as the answer; leave the discard out and Swarm
/// writes again what the operator dropped.
#[test]
fn a_live_fix_asks_for_a_new_reply_then_offers_the_resolution() {
    let store = TaskStore::in_memory().unwrap();
    let (ticket, fix) = diagnosed(&store, true);
    store.follow_ticket_work().unwrap();
    store
        .draft_jira_reply_by(None, ticket.id, NOT_YET, 1_500)
        .unwrap();
    finish(&store, fix);

    assert_eq!(store.ticket_replies_to_write().unwrap(), vec![ticket.id]);
    assert!(!store.jira_replies_awaiting().unwrap()[0].resolution_held);
    let done = store.ticket_work_done(ticket.id).unwrap();
    assert_eq!(done.earlier_reply, Some((NOT_YET.to_owned(), false)));
    assert_eq!(done.work[0].state, TaskState::Completed);

    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    store
        .draft_jira_reply_by(None, ticket.id, "It is fixed.", now)
        .unwrap();
    assert!(store.ticket_replies_to_write().unwrap().is_empty());
    let reply = store.jira_replies_awaiting().unwrap().remove(0);
    assert!(reply.resolution_held && reply.open_work.is_empty());

    assert!(store.discard_jira_reply(ticket.id).unwrap());
    assert!(store.ticket_replies_to_write().unwrap().is_empty());
    assert_eq!(store.held_jira_resolutions().unwrap().len(), 1);
    assert!(store.confirm_jira_resolution(ticket.id).unwrap());
    assert_eq!(resolution(&store, &ticket).as_deref(), Some("queued"));
}

/// A reply Swarm could not write does not hide the ticket.
#[test]
fn a_reply_that_cannot_be_written_leaves_the_ticket_with_the_operator() {
    let store = TaskStore::in_memory().unwrap();
    let (ticket, fix) = diagnosed(&store, true);
    store.follow_ticket_work().unwrap();
    finish(&store, fix);
    assert!(store.held_jira_resolutions().unwrap().is_empty());
    store
        .note_unwritten_ticket_reply(ticket.id, "Claude Code is not available")
        .unwrap();
    assert!(store.ticket_replies_to_write().unwrap().is_empty());
    assert_eq!(store.held_jira_resolutions().unwrap().len(), 1);
}

/// A project that resolves tickets by itself waits for the fix too, then goes
/// by itself: nobody is asked.
///
/// ABLATION: hold only where the project asks and the ticket is queued at once.
#[test]
fn a_project_that_does_not_ask_resolves_by_itself_once_the_fix_is_live() {
    let store = TaskStore::in_memory().unwrap();
    let (ticket, fix) = diagnosed(&store, false);
    assert_eq!(resolution(&store, &ticket).as_deref(), Some("held"));
    assert_eq!(store.follow_ticket_work().unwrap(), 0);
    finish(&store, fix);
    assert!(store.held_jira_resolutions().unwrap().is_empty());
    assert!(store.ticket_replies_to_write().unwrap().is_empty());
    assert_eq!(store.follow_ticket_work().unwrap(), 1);
    assert_eq!(resolution(&store, &ticket).as_deref(), Some("queued"));
}

/// Another ticket's number, or a task older than the ticket, is not its work;
/// what its work was split into is.
///
/// ABLATION: match the key with a plain substring and IS-107361 is linked.
#[test]
fn only_the_tickets_own_work_is_linked() {
    let store = TaskStore::in_memory().unwrap();
    let older = filed(&store, "Older", "Mentions IS-10736.");
    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE tasks SET created_at = 1 WHERE id = ?1",
            [older.to_string()],
        )
        .unwrap();
    let (ticket, fix) = diagnosed(&store, true);
    filed(&store, "Another ticket", "IS-107361 and THIS-10736.");
    let half = filed(&store, "The other half", "Accept the name.");
    store.follow_ticket_work().unwrap();
    assert_eq!(store.task_split_pieces(ticket.id).unwrap(), vec![fix]);
    store
        .connection()
        .unwrap()
        .execute(
            "INSERT INTO task_splits VALUES (?1, ?2, 1)",
            [fix.to_string(), half.to_string()],
        )
        .unwrap();
    finish(&store, fix);
    store.follow_ticket_work().unwrap();
    assert!(matches!(
        store.confirm_jira_resolution(ticket.id),
        Err(TaskStoreError::TicketWorkNotLive)
    ));
}

/// The other half of the rule: a ticket whose own task shipped is offered.
/// The release closed the task and told its ticket nothing.
///
/// ABLATION: drop the queued transition from `settle_released_work`.
#[test]
fn a_released_tickets_resolution_waits_for_the_operator() {
    let store = TaskStore::in_memory().unwrap();
    let (_, ticket) = support_ticket_in_review(&store, true);
    store
        .transition_task(ticket.id, TaskState::AwaitingRelease)
        .unwrap();
    store
        .record_task_deployment(ticket.id, "production", "v1.2.3", 2_000)
        .unwrap();
    assert_eq!(store.held_jira_resolutions().unwrap().len(), 1);
}

fn deploy(store: &TaskStore, id: TaskId, environment: &str, at: i64) {
    store
        .connection()
        .unwrap()
        .execute(
            "INSERT INTO task_deployments
                 (id, task_id, environment, reference, deployed_at, approved_by_operator_id)
             VALUES (?1 || ?2, ?1, ?2, 'v1', ?3, (SELECT id FROM operators LIMIT 1))",
            rusqlite::params![id.to_string(), environment, at],
        )
        .unwrap();
}

/// IS-11153's fix completed when its release was tagged, seven minutes before
/// production ran it, and the requester could have been told it was live.
///
/// ABLATION: judge the fix by its state alone and the ticket is offered at the
/// tag; ask only for its own record and the second half never opens.
#[test]
fn a_released_fix_waits_until_the_project_is_in_production() {
    let store = TaskStore::in_memory().unwrap();
    let (ticket, fix) = diagnosed(&store, true);
    let earlier = filed(&store, "An earlier change", "Shipped before.");
    deploy(&store, earlier, "release", 1_000);
    deploy(&store, earlier, "production", 1_100);
    store.follow_ticket_work().unwrap();
    finish(&store, fix);
    deploy(&store, fix, "release", 2_000);

    assert!(store.ticket_replies_to_write().unwrap().is_empty());
    assert!(matches!(
        store.confirm_jira_resolution(ticket.id),
        Err(TaskStoreError::TicketWorkNotLive)
    ));

    // The next production deployment of the project carries it, recorded on
    // another task and from another checkout of the same repository.
    let next = store
        .create_task("The next change", "/workspace-2")
        .unwrap()
        .id;
    deploy(&store, next, "production", 2_400);
    assert_eq!(store.ticket_replies_to_write().unwrap(), vec![ticket.id]);
}

/// A project that only releases has no production step to wait for.
#[test]
fn a_project_with_no_production_step_is_live_at_its_release() {
    let store = TaskStore::in_memory().unwrap();
    let (ticket, fix) = diagnosed(&store, true);
    let elsewhere = store.create_task("Elsewhere", "/another").unwrap().id;
    deploy(&store, elsewhere, "release", 1_000);
    deploy(&store, elsewhere, "production", 1_100);
    store.follow_ticket_work().unwrap();
    finish(&store, fix);
    deploy(&store, fix, "release", 2_000);
    assert_eq!(store.ticket_replies_to_write().unwrap(), vec![ticket.id]);
}
