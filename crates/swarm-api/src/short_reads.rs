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
use swarm_domain::Task;
use swarm_persistence::{SharedTaskMark, TaskMessage};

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
