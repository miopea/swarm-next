//! Writes the reply a finished email task has none of (ADR 0344).
//!
//! The operator reads a reply and sends it; writing one is not theirs. A worker
//! writes most of them as it hands the work off. This writes the rest, before
//! the card is shown. Nothing is sent from here: it leaves a draft.

use std::collections::HashMap;

use swarm_domain::{Task, TaskId};
use swarm_persistence::{TaskStore, TaskStoreError};
use tokio::sync::Mutex;

use crate::{AppState, email_reply_ai};

/// Turns one task gets before Swarm says it could not write the reply.
const MAX_TRIES: u8 = 3;
/// Replies one pass writes. Each turn is stopped after 45 seconds.
const MAX_PER_PASS: usize = 2;

const INSTRUCTION: &str = "Write the reply telling this person how their request turned out: what \
    was done or found, what they will notice, and anything still to come or not yet confirmed. \
    If the work needs something from them, ask for it. Lines marked DEV NOTE, or added above the \
    message by the operator, are private: use them to understand the request and never repeat or \
    mention them. Do not mention Swarm, workers or AI.";

/// Which replies failed to be written, and how often, since this process began.
#[derive(Default)]
pub struct EmailReplyWriter {
    tries: Mutex<HashMap<TaskId, u8>>,
}

impl EmailReplyWriter {
    /// Counts a failed try, and says whether it was the last one.
    pub(crate) async fn failed(&self, task_id: TaskId) -> bool {
        let mut tries = self.tries.lock().await;
        let count = tries.entry(task_id).or_default();
        *count += 1;
        let given_up = *count >= MAX_TRIES;
        if given_up {
            tries.remove(&task_id);
        }
        given_up
    }
}

/// What a first reply to this task's email is written from.
pub(crate) fn context_for(store: &TaskStore, task: &Task) -> Result<String, TaskStoreError> {
    let history = store.list_task_activity(task.id, swarm_persistence::MAX_TASK_ACTIVITY_PAGE)?;
    Ok(email_reply_ai::first_reply_context(
        &task.description,
        &history.events,
    ))
}

impl AppState {
    /// One pass: drafts the replies that finished work was closed without.
    pub async fn write_missing_email_replies(&self, writer: &EmailReplyWriter) {
        let Some(store) = self.task_store.as_ref() else {
            return;
        };
        let waiting = match store.email_replies_to_write() {
            Ok(waiting) => waiting,
            Err(error) => {
                tracing::warn!(%error, "could not read which email replies are missing");
                return;
            }
        };
        write_missing(store, writer, waiting, |context| async move {
            email_reply_ai::write_first_reply(&context, INSTRUCTION)
                .await
                .map_err(|error| error.to_string())
        })
        .await;
    }
}

async fn write_missing<W, F>(
    store: &TaskStore,
    writer: &EmailReplyWriter,
    waiting: Vec<TaskId>,
    write: W,
) where
    W: Fn(String) -> F,
    F: Future<Output = Result<String, String>>,
{
    for task_id in waiting.into_iter().take(MAX_PER_PASS) {
        if let Err(why) = write_one(store, task_id, &write).await {
            let given_up = writer.failed(task_id).await;
            tracing::warn!(%task_id, given_up, reason = %why, "an email reply was not written");
            if given_up && let Err(error) = store.note_written_email_reply(task_id, Some(&why)) {
                tracing::warn!(%task_id, %error, "could not record a reply nobody wrote");
            }
        }
    }
}

async fn write_one<W, F>(store: &TaskStore, task_id: TaskId, write: &W) -> Result<(), String>
where
    W: Fn(String) -> F,
    F: Future<Output = Result<String, String>>,
{
    let task = store.get_task(task_id).map_err(|error| error.to_string())?;
    let context = context_for(store, &task).map_err(|error| error.to_string())?;
    let body = write(context).await?;
    // A turn takes a while. Whoever wrote one, or closed the email without one,
    // in the meantime decided it.
    if !store
        .completed_email_tasks_awaiting_a_reply()
        .map_err(|error| error.to_string())?
        .iter()
        .any(|item| item.task_id == task_id && !item.drafted)
    {
        return Ok(());
    }
    match store.prepare_email_reply(task_id, &body) {
        Ok(_) => store
            .note_written_email_reply(task_id, None)
            .map_err(|error| error.to_string()),
        Err(TaskStoreError::EmailReplyAlreadyExists) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
#[path = "email_reply_writer_tests.rs"]
mod tests;
