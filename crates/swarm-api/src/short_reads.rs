//! What a board read leaves out because the reader loses nothing by it
//! (ADR 0268).
//!
//! ⚠️ TWO TOOLS WERE THE LARGEST SOURCE OF TEXT IN QUEEN'S CONTEXT. Over three
//! days in December 2026 she read 1,200 task histories and 51 board listings,
//! 20.6 million characters. A seventh of each history was the same notes,
//! repeated on every read, and a twelfth was fields that said nothing.
//!
//! The rule for everything here: a field is left out only when its absence has
//! one meaning, which the tool's description states; anything else left out is
//! counted in the reply, with how to read it. No reply depends on what an
//! earlier one said, so the first read after a compaction is as full as any.

use serde_json::{Map, Value, json};
use swarm_domain::{QueenRunUncovered, Task, TaskCommit, TaskCommitReport, WorkerProfile};
use swarm_persistence::{
    DecisionDispatch, PermissionPrompt, SharedTaskMark, TaskMessage, WorkerSleep,
};

use crate::coordination_delivery::{command_grant_sentence, images_sentence};

/// The most events one history read returns.
pub(crate) const MOST_EVENTS: usize = 200;
/// How many events a history read returns when its caller names no limit.
pub(crate) const USUAL_EVENTS: usize = 50;

/// Takes out every field that is null or empty, at any depth. `false` and `0`
/// are answers, so they stay.
pub(crate) fn without_empty_fields(value: Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(name, field)| (name, without_empty_fields(field)))
                .filter(|(_, field)| !is_empty(field))
                .collect(),
        ),
        Value::Array(entries) => {
            Value::Array(entries.into_iter().map(without_empty_fields).collect())
        }
        other => other,
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(entries) => entries.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

/// A task in full, as an agent reads it.
///
/// The Hive it is in and the session it was handed to are left out: no tool an
/// agent has takes either. So are its marks that are false and its deliveries
/// that arrived, which is how nearly every task reads.
pub(crate) fn full_task(task: Value) -> Value {
    let mut task = without_empty_fields(task);
    if let Some(fields) = task.as_object_mut() {
        fields.remove("hive_id");
        fields.remove("assigned_session_id");
        for mark in [
            "closed_on_evidence",
            "closed_unverifiable",
            "deployment_recorded",
        ] {
            remove_when(fields, mark, &Value::Bool(false));
        }
        for delivery in ["dispatch_state", "outcome_delivery_state"] {
            remove_when(fields, delivery, &json!("delivered"));
        }
    }
    task
}

/// A task as the answer to a write shows it, to the agent that made the write.
///
/// ⚠️ AN ANSWER TO A WRITE SENT BACK WHAT ITS WRITER HAD JUST READ OR WRITTEN.
/// In one day Queen moved 494 tasks and each answer carried the task's whole
/// brief, two thirds of its text. The brief and the blocker note are left out,
/// with the date it was filed and its place in the board's list; the tools that
/// answer this way say so.
pub(crate) fn written_task(task: &Task) -> Value {
    let mut task = full_task(json!(task));
    if let Some(fields) = task.as_object_mut() {
        for known in ["description", "blocked_note", "created_at", "position"] {
            fields.remove(known);
        }
    }
    task
}

/// That commits are recorded for a task: how many, and the newest. Which paths
/// each touched is in what Queen reviews, not in every read of the history.
pub(crate) fn commits_on_file(report: &TaskCommitReport) -> Value {
    let mut found = json!({ "recorded": report.commits.len() });
    if let Some(newest) = report.commits.last() {
        found["newest"] = json!(newest.sha);
    }
    found
}

/// The commits this call named, as Swarm found them, and how many the task has
/// recorded in all. The answer used to repeat every one with every path: 17,388
/// characters for one commit added to a long task.
pub(crate) fn recorded_commits(report: &TaskCommitReport, named: &[TaskCommit]) -> Value {
    let commits = report
        .commits
        .iter()
        .filter(|commit| named.iter().any(|named| named.sha == commit.sha))
        .map(|commit| {
            let mut entry = json!(commit);
            let more = commit.changed_paths.len().saturating_sub(PATHS_SHOWN);
            if more > 0 {
                entry["changed_paths"] = json!(commit.changed_paths[..PATHS_SHOWN]);
                entry["more_paths"] = json!(more);
            }
            entry
        })
        .collect::<Vec<_>>();
    json!({
        "task_id": report.task_id,
        "workspace": report.workspace,
        "repository_state": report.repository_state,
        "reported_at": report.reported_at,
        "commits": commits,
        "recorded_in_all": report.commits.len(),
    })
}

/// How many of a commit's paths the answer shows. All of them are stored.
const PATHS_SHOWN: usize = 12;

/// What a finished run left, with the way out of each state said once.
///
/// It depends on the state alone, and sat on every item: 1.1 million
/// characters of Queen's context in one day.
pub(crate) fn uncovered_work(uncovered: &QueenRunUncovered) -> Value {
    let mut next = Map::new();
    let mut value = json!(uncovered);
    for item in value["work"].as_array_mut().into_iter().flatten() {
        if let (Some(moves), Some(state)) = (
            item.as_object_mut().and_then(|item| item.remove("next")),
            item["state"].as_str(),
        ) {
            next.insert(state.to_owned(), moves);
        }
    }
    if !next.is_empty() {
        value["next"] = Value::Object(next);
    }
    value
}

/// A worker as Queen's roster lists it. Its Hive, its place in the list, when
/// it was last edited and the bee it wears decide nothing about where work goes.
/// A prompt it stands at does: it takes no work until the operator answers
/// (ADR 0272).
pub(crate) fn roster_entry(
    worker: &WorkerProfile,
    prompt: Option<&PermissionPrompt>,
    sleep: Option<&WorkerSleep>,
) -> Value {
    let mut worker = without_empty_fields(json!(worker));
    if let Some(fields) = worker.as_object_mut() {
        if let Some(prompt) = prompt {
            fields.insert("permission_prompt".to_owned(), json!(prompt));
        }
        // Who put it to sleep and why, and what waits for it (ADR 0295).
        if let Some(sleep) = sleep {
            let mut asleep = json!({
                "by": sleep.by,
                "since": sleep.since,
                "waiting_messages": sleep.waiting_messages,
            });
            if let Some(entry) = asleep.as_object_mut() {
                if let Some(reason) = &sleep.reason {
                    entry.insert("reason".to_owned(), json!(reason));
                }
                if sleep.standing_down {
                    entry.insert("standing_down".to_owned(), Value::Bool(true));
                }
            }
            fields.insert("asleep".to_owned(), asleep);
        }
        for known in ["hive_id", "position", "updated_at", "mark"] {
            fields.remove(known);
        }
        for mark in [
            "autostart",
            "ephemeral",
            "board_read",
            "operator_word",
            "no_shared_work",
            "other_mcp",
        ] {
            remove_when(fields, mark, &Value::Bool(false));
        }
    }
    worker
}

/// A task's events as its history lists them, under a task that is named once.
pub(crate) fn history_events<T: serde::Serialize>(events: &[T], task: &Task) -> Vec<Value> {
    events
        .iter()
        .map(|event| {
            let mut event = without_empty_fields(json!(event));
            if let Some(fields) = event.as_object_mut() {
                fields.remove("task_id");
                remove_assignee(fields, "actor_id", task);
            }
            event
        })
        .collect()
}

/// A task's messages as its history lists them.
///
/// The claim, the session and the reason behind a delivery are what Queen
/// reconciles one by. A delivered message has nothing to reconcile, and
/// `reached_the_current_session` already says whether its session is still
/// open, so it carries none of the three.
pub(crate) fn history_messages(messages: &[TaskMessage], task: &Task) -> Vec<Value> {
    messages
        .iter()
        .map(|message| {
            let mut entry = without_empty_fields(json!(message));
            if let Some(fields) = entry.as_object_mut() {
                fields.remove("task_id");
                remove_assignee(fields, "sender_worker_id", task);
                remove_assignee(fields, "recipient_worker_id", task);
                if is_delivered(message) {
                    fields.remove("delivery_claim_id");
                    fields.remove("delivered_session_id");
                    fields.remove("delivery_resolution_reason");
                }
            }
            entry
        })
        .collect()
}

fn is_delivered(message: &TaskMessage) -> bool {
    message.delivery_state == "delivered"
}

fn remove_when(fields: &mut Map<String, Value>, name: &str, ordinary: &Value) {
    if fields.get(name) == Some(ordinary) {
        fields.remove(name);
    }
}

/// Takes out a worker id that only repeats who the task is assigned to.
fn remove_assignee(fields: &mut Map<String, Value>, name: &str, task: &Task) {
    let assignee = task.assigned_worker_id.map(|id| id.to_string());
    if assignee.is_some() && fields.get(name).and_then(Value::as_str) == assignee.as_deref() {
        fields.remove(name);
    }
}

/// The newest `limit` messages, with every older one that is not delivered or
/// that `keep` names, and how many were left out. `messages` is oldest first
/// and stays so. With no limit, all of them.
///
/// Only a delivered message may be left out: any other still has something to
/// happen to it, or is the record that nothing will.
pub(crate) fn newest_messages(
    messages: Vec<TaskMessage>,
    limit: Option<usize>,
    keep: Option<&str>,
) -> (Vec<TaskMessage>, usize) {
    let total = messages.len();
    let older = limit.map_or(0, |limit| total.saturating_sub(limit));
    let kept = messages
        .into_iter()
        .enumerate()
        .filter(|(place, message)| {
            *place >= older || !is_delivered(message) || keep == Some(message.id.as_str())
        })
        .map(|(_, message)| message)
        .collect::<Vec<_>>();
    let left_out = total - kept.len();
    (kept, left_out)
}

/// What a history left out and how to read it, or nothing when it is whole.
///
/// ⚠️ A PARTIAL HISTORY READ AS A WHOLE ONE IS A WRONG ANSWER, and a flag that
/// says `truncated` beside complete messages does not say which part is short.
pub(crate) fn left_out(messages: usize, older_events: bool, events_limit: usize) -> Option<String> {
    let mut parts = Vec::new();
    if messages > 0 {
        parts.push(format!(
            "{messages} older delivered message{} not here: read again without `limit` for all \
             of them.",
            if messages == 1 { " is" } else { "s are" },
        ));
    }
    if older_events {
        parts.push(if events_limit < MOST_EVENTS {
            format!(
                "Older events are not here: read again with a larger `limit`, up to {MOST_EVENTS}."
            )
        } else {
            format!("Events before the newest {MOST_EVENTS} cannot be read here.")
        });
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// What a reader is told about messages this read delivered (ADR 0271). Nothing
/// types them afterwards, so this is the only word it gets to act on them.
pub(crate) fn messages_read_now(count: usize, needs_answer: bool) -> String {
    let (messages, them) = if count == 1 {
        ("message to you here was", "it")
    } else {
        ("messages to you here were", "them")
    };
    let mut said = format!(
        "{count} {messages} still waiting. Reading counts as delivery: Swarm will not type {them} \
         to you again, so act on {them} now."
    );
    if needs_answer {
        said.push_str(" Queen waits for an answer: your next swarm_message_queen here is it.");
    }
    said
}

/// What a worker is told about its card's answer when this read delivered it
/// (ADR 0323): whether its command may run, as the typed line would have said.
pub(crate) fn answer_read_now(answer: &DecisionDispatch) -> String {
    format!(
        "This answer was still waiting to reach you. Reading counts as delivery: Swarm will not \
         type it to you again, so act on it now.{}{}",
        command_grant_sentence(answer),
        images_sentence(answer.image_count, answer.decision_id),
    )
}

/// Who a shared task waits for, as a listing row says it.
pub(crate) fn shared_with(mark: &SharedTaskMark) -> Value {
    json!({
        "label": mark.label,
        "workers": mark.workers.iter().map(|worker| &worker.name).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::WorkerId;
    use swarm_persistence::TaskStore;

    fn message(id: &str, delivery_state: &str) -> TaskMessage {
        serde_json::from_value(json!({
            "id": id, "task_id": swarm_domain::TaskId::new(),
            "sender": "worker", "recipient": "queen",
            "sender_worker_id": null, "recipient_worker_id": null,
            "body": format!("Body {id}"), "created_at": 1,
            "delivered_at": (delivery_state == "delivered").then_some(2),
            "delivered_session_id": null, "reached_the_current_session": false,
            "delivery_state": delivery_state,
            "delivery_claim_id": format!("claim {id}"),
            "delivery_resolution_reason": null,
        }))
        .expect("a message fixture")
    }

    fn ids(messages: &[TaskMessage]) -> Vec<&str> {
        messages.iter().map(|message| message.id.as_str()).collect()
    }

    #[test]
    fn empty_fields_go_and_answers_of_no_and_none_stay() {
        assert_eq!(
            without_empty_fields(json!({
                "nothing": null, "blank": "", "no_entries": [], "bare": {},
                "hollow": { "also": null },
                "no": false, "zero": 0,
                "list": [null, { "gone": null, "kept": 1 }],
            })),
            json!({ "no": false, "zero": 0, "list": [null, { "kept": 1 }] }),
        );
    }

    #[test]
    fn recording_a_commit_answers_about_that_commit_and_counts_the_rest() {
        let commit = |sha: &str, paths: usize| -> TaskCommit {
            serde_json::from_value(json!({
                "sha": sha, "verdict": "present", "subject": format!("change {sha}"),
                "changed_paths": (0..paths).map(|n| format!("src/{n}.rs")).collect::<Vec<_>>(),
            }))
            .expect("a commit fixture")
        };
        let report = TaskCommitReport {
            task_id: swarm_domain::TaskId::new(),
            workspace: "/workspace/petal".into(),
            repository_state: swarm_domain::CommitRepositoryState::Read,
            reported_at: 5,
            commits: vec![commit("old", 40), commit("new", 15), commit("small", 2)],
        };
        let answer = recorded_commits(&report, &[commit("new", 15), commit("small", 2)]);
        assert_eq!(answer["recorded_in_all"], 3);
        let commits = answer["commits"].as_array().unwrap();
        assert_eq!(commits.len(), 2, "{answer}");
        assert_eq!(commits[0]["sha"], "new");
        assert_eq!(commits[0]["changed_paths"].as_array().unwrap().len(), 12);
        assert_eq!(commits[0]["more_paths"], 3);
        assert_eq!(commits[1]["changed_paths"].as_array().unwrap().len(), 2);
        assert!(commits[1].get("more_paths").is_none(), "{answer}");

        let nothing = recorded_commits(&report, &[]);
        assert_eq!(
            nothing["commits"],
            json!([]),
            "an empty report is an answer"
        );
    }

    #[test]
    fn what_a_run_left_says_the_way_out_of_each_state_once() {
        use swarm_domain::{QueenReviewCoverage, TaskId, TaskState, UncoveredObligation};
        let left = |states: &[TaskState]| {
            let tasks = states.iter().map(|_| TaskId::new()).collect::<Vec<_>>();
            let mut states = states.iter().copied();
            uncovered_work(&QueenRunUncovered::from_coverage(
                [(
                    Some(QueenReviewCoverage::Missing { task_ids: tasks }),
                    UncoveredObligation::Review,
                )],
                |_| states.next().map(|state| (state, "Sale page".to_owned())),
            ))
        };
        let answer = left(&[
            TaskState::Review,
            TaskState::Ready,
            TaskState::Review,
            TaskState::Completed,
        ]);
        assert_eq!(answer["total"], 4);
        assert_eq!(answer["work"].as_array().unwrap().len(), 4);
        assert!(!answer["work"].to_string().contains("It stays yours"));
        let next = answer["next"].as_object().unwrap();
        assert_eq!(next.keys().collect::<Vec<_>>(), ["ready", "review"]);
        assert!(
            next["review"]
                .as_str()
                .unwrap()
                .contains("awaiting_release")
        );

        let closed = left(&[TaskState::Completed]);
        assert!(closed.get("next").is_none(), "{closed}");
    }

    /// ⚠️ ONLY A DELIVERED MESSAGE MAY BE LEFT OUT. An older one still waiting,
    /// or one Queen has to reconcile, is the part of the exchange that needs
    /// somebody, and its age does not settle it.
    #[test]
    fn a_limit_keeps_every_message_that_is_not_delivered() {
        let all = || {
            vec![
                message("first", "delivered"),
                message("uncertain", "uncertain"),
                message("asked", "delivered"),
                message("queued", "queued"),
                message("fifth", "delivered"),
                message("newest", "delivered"),
            ]
        };

        let (kept, left) = newest_messages(all(), Some(1), None);
        assert_eq!(ids(&kept), ["uncertain", "queued", "newest"]);
        assert_eq!(left, 3);

        let (kept, left) = newest_messages(all(), Some(1), Some("asked"));
        assert_eq!(ids(&kept), ["uncertain", "asked", "queued", "newest"]);
        assert_eq!(
            left, 2,
            "a review waiting for its answer keeps its question"
        );

        for whole in [None, Some(6), Some(200)] {
            let (kept, left) = newest_messages(all(), whole, None);
            assert_eq!((kept.len(), left), (6, 0), "{whole:?}");
        }
    }

    #[test]
    fn what_is_left_out_is_counted_and_says_how_to_read_it() {
        assert_eq!(left_out(0, false, 50), None, "a whole history says nothing");
        let one = left_out(1, false, 50).unwrap();
        assert!(
            one.starts_with("1 older delivered message is not here"),
            "{one}"
        );
        let both = left_out(3, true, 5).unwrap();
        assert!(
            both.starts_with("3 older delivered messages are not here"),
            "{both}"
        );
        assert!(both.contains("without `limit`"), "{both}");
        assert!(both.contains("larger `limit`, up to 200"), "{both}");
        let most = left_out(0, true, MOST_EVENTS).unwrap();
        assert!(
            most.contains("cannot be read here"),
            "it must not send a reader back for what no limit returns: {most}"
        );
    }

    /// A worker's id is left out only where the task already says it.
    #[test]
    fn a_message_names_its_worker_only_when_it_is_not_the_tasks_own() {
        let store = TaskStore::in_memory().unwrap();
        let mut task = store.create_task("Fern's work", "/workspace").unwrap();
        let (own, other) = (WorkerId::new(), WorkerId::new());
        let from = |worker: WorkerId, state: &str| TaskMessage {
            sender_worker_id: Some(worker.to_string()),
            ..message("m", state)
        };
        let messages = [from(own, "delivered"), from(other, "uncertain")];

        let unassigned = history_messages(&messages, &task);
        assert_eq!(unassigned[0]["sender_worker_id"], own.to_string());

        task.assigned_worker_id = Some(own);
        let listed = history_messages(&messages, &task);
        assert!(listed[0].get("sender_worker_id").is_none(), "{listed:?}");
        assert!(listed[0].get("delivery_claim_id").is_none(), "{listed:?}");
        assert_eq!(listed[0]["reached_the_current_session"], false);
        assert_eq!(listed[1]["sender_worker_id"], other.to_string());
        assert_eq!(
            listed[1]["delivery_claim_id"], "claim m",
            "Queen reconciles an uncertain delivery by its claim: {listed:?}"
        );
    }

    #[test]
    fn a_full_task_says_only_the_deliveries_that_have_not_arrived() {
        let task = full_task(json!({
            "title": "Fern's work", "hive_id": "h", "assigned_session_id": "s",
            "blocked_note": null, "closed_on_evidence": false, "deployment_recorded": true,
            "dispatch_state": "delivered", "outcome_delivery_state": "uncertain",
        }));
        assert_eq!(
            task,
            json!({
                "title": "Fern's work", "deployment_recorded": true,
                "outcome_delivery_state": "uncertain",
            })
        );
    }
}
