use super::*;
use swarm_domain::{JiraProjectScope, JiraStatusMapping, TaskPriority};
use swarm_persistence::{JiraIssueSnapshot, JiraProjectBindingInput};

/// A ticket whose cause was found, with the fix done in a task of its own.
fn ticket_with_a_live_fix(store: &TaskStore) -> TaskId {
    let binding = store
        .upsert_jira_project_binding(&JiraProjectBindingInput {
            project_id: "10027",
            project_key: "HELP",
            project_name: "Help Desk",
            scope: JiraProjectScope::Hive,
            apiary_id: None,
        })
        .unwrap();
    store
        .replace_jira_status_mappings(
            binding.id,
            &[
                ("3", "In Progress", TaskState::Active),
                ("5", "Resolved", TaskState::Completed),
            ]
            .map(|(id, name, task_state)| JiraStatusMapping {
                jira_status_id: id.into(),
                jira_status_name: name.into(),
                task_state,
            }),
        )
        .unwrap();
    store.set_jira_confirm_resolution(binding.id, true).unwrap();
    let ticket = store
        .sync_jira_issues(
            binding.id,
            &[JiraIssueSnapshot {
                issue_id: "204",
                issue_key: "HELP-204",
                summary: "The map has no name on it",
                description: "The garden map came without its name.",
                status_id: "3",
                status_name: "In Progress",
                assignee_account_id: None,
                assignee_name: None,
                reporter_name: Some("Robin Vale"),
                remote_updated_at: "2026-10-22T12:00:00.000+0000",
                priority: TaskPriority::Normal,
            }],
        )
        .unwrap()
        .remove(0)
        .id;
    let fix = store.create_task("Send the name", "/workspace").unwrap().id;
    store
        .transition_task_with_note(
            ticket,
            TaskState::Review,
            &format!("Cause found.\nSplit into: {fix}"),
        )
        .unwrap();
    store
        .transition_task_with_note(ticket, TaskState::Completed, "Queen closed it.")
        .unwrap();
    for state in [
        TaskState::Ready,
        TaskState::Active,
        TaskState::Review,
        TaskState::Completed,
    ] {
        store.transition_task(fix, state).unwrap();
    }
    ticket
}

#[tokio::test]
async fn a_live_fix_leaves_a_draft_written_from_the_earlier_reply_and_the_work() {
    let store = TaskStore::in_memory().unwrap();
    let ticket = ticket_with_a_live_fix(&store);
    store
        .draft_jira_reply_by(None, ticket, "It is not in place yet.", 1_500)
        .unwrap();
    let context = context_for(&store, ticket).unwrap();
    for part in [
        "NEVER POSTED",
        "It is not in place yet.",
        "WORK FINISHED: Send the name",
        "garden map came without",
    ] {
        assert!(context.contains(part), "{part} is missing from {context}");
    }
    let changed = write_replies(
        &store,
        &EmailReplyWriter::default(),
        store.ticket_replies_to_write().unwrap(),
        |_| async { Ok("The map has its name again.".to_owned()) },
    )
    .await;
    assert!(changed);
    let reply = store.jira_replies_awaiting().unwrap().remove(0);
    assert_eq!(reply.body, "The map has its name again.");
    assert!(reply.posted.is_none(), "posting is the operator's");
    assert!(reply.resolution_held);
}

#[tokio::test]
async fn a_reply_that_fails_three_times_leaves_the_ticket_to_the_operator() {
    let store = TaskStore::in_memory().unwrap();
    let ticket = ticket_with_a_live_fix(&store);
    let writer = EmailReplyWriter::default();
    for _ in 0..3 {
        assert!(store.held_jira_resolutions().unwrap().is_empty());
        write_replies(&store, &writer, vec![ticket], |_| async {
            Err("Claude Code is not available".to_owned())
        })
        .await;
    }
    assert_eq!(store.held_jira_resolutions().unwrap().len(), 1);
}

/// IS-11153: the operator asked for another reply an hour after the fix went
/// live, and it said "not live yet", out of a report written before the
/// release.
///
/// ABLATION: leave the standing out of the context and both halves fail.
#[test]
fn a_reply_is_told_where_the_fix_stands_whatever_the_reports_say() {
    let store = TaskStore::in_memory().unwrap();
    let ticket = ticket_with_a_live_fix(&store);
    let live = context_for(&store, ticket).unwrap();
    assert!(live.starts_with("--- WHERE IT STANDS NOW"), "{live}");
    assert!(live.contains("LIVE NOW") && live.contains("out of date"));

    let more = store
        .create_task("The other half", "/workspace")
        .unwrap()
        .id;
    let named = swarm_domain::TaskDetailsUpdate {
        description: Some("Also for HELP-204.".to_owned()),
        ..swarm_domain::TaskDetailsUpdate::default()
    };
    store.update_task_details(more, &named).unwrap();
    store.follow_ticket_work().unwrap();
    let open = context_for(&store, ticket).unwrap();
    assert!(open.contains("NOT live yet") && !open.contains("LIVE NOW"));
}
