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

/// A task in full, as an agent reads it. The Hive it is in and the session it
/// was handed to are left out: no tool an agent has takes either.
pub(crate) fn full_task(task: Value) -> Value {
    let mut task = without_empty_fields(task);
    if let Some(fields) = task.as_object_mut() {
        fields.remove("hive_id");
        fields.remove("assigned_session_id");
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

/// Who a shared task waits for, as a listing row says it.
pub(crate) fn shared_with(mark: &SharedTaskMark) -> Value {
    json!({
        "label": mark.label,
        "workers": mark.workers.iter().map(|worker| &worker.name).collect::<Vec<_>>(),
    })
}
