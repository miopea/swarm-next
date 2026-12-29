//! Tells a ticket's requester that the fix is live (ADR 0347).
//!
//! A ticket's first reply often says what was found and that a fix is coming.
//! Once the tasks that carry the fix are finished, this writes the second one,
//! which the operator reads and posts. Nothing is posted from here.

use std::fmt::Write as _;

use swarm_domain::{TaskId, TaskState};
use swarm_persistence::{MAX_TASK_ACTIVITY_PAGE, TaskStore, TaskStoreError};

use crate::{
    AppState, EmailReplyWriter,
    email_reply_ai::{self, prefix_within},
    unix_timestamp,
};

/// Replies one pass writes. Each turn is stopped after 45 seconds.
const MAX_PER_PASS: usize = 2;
/// The most of one task's report the reply is written from.
const MAX_WORK_REPORT_BYTES: usize = 3 * 1024;
/// The most of the material that is not the ticket itself.
const MAX_WORK_BYTES: usize = 12 * 1024;

/// How every reply on a ticket is written, whoever asks for it.
const PLAIN_AND_SHORT: &str = "Do not mention Swarm, workers or AI. Unless told otherwise, at \
    most 80 words, for someone who does not build software: no record or rule numbers, no account \
    of how the systems work inside, and nothing about how it was tested.";

const INSTRUCTION: &str = "Write the reply that tells the person who raised this ticket how it \
    ended, now that the work it led to is finished: what is fixed and what they will notice. If \
    an earlier reply was posted, do not repeat its explanation; say what has changed since. If it \
    was not posted, they have been told nothing yet, so also say briefly what was wrong. Work \
    marked given up was not done: say so plainly if it matters to them.";

/// Where the ticket's work stands, which the reports cannot say: a worker
/// reports before its work is released, so a report of finished work reads
/// "not live yet" for good. A reply written from one told a requester so about
/// a fix that had been live for an hour (IS-11153).
pub(crate) fn standing(store: &TaskStore, task_id: TaskId) -> Result<String, TaskStoreError> {
    let done = store.ticket_work_done(task_id)?;
    let stands = if done.open {
        "The work this ticket led to is NOT live yet. Do not say that it is fixed."
    } else if done
        .work
        .iter()
        .any(|piece| piece.state == TaskState::Completed)
    {
        "The work this ticket led to is finished and LIVE NOW. Every report, reply and draft below \
         was written before that: where one says a fix is not live, not released or still to come, \
         that is out of date and must not be repeated."
    } else {
        "This ticket's task is finished, and no other work is open for it."
    };
    Ok(format!(
        "--- WHERE IT STANDS NOW, FROM THE RECORD ---\n{stands}\n\n"
    ))
}

/// The operator's instruction for a reply, with the rules every one keeps.
pub(crate) fn asked_for(instruction: &str) -> String {
    format!("{instruction}\n\n{PLAIN_AND_SHORT}")
}

/// What the reply is written from: the ticket, what was already said on it,
/// and what each task that carried the work reports.
pub(crate) fn context_for(store: &TaskStore, task_id: TaskId) -> Result<String, TaskStoreError> {
    let task = store.get_task(task_id)?;
    let done = store.ticket_work_done(task_id)?;
    let history = store.list_task_activity(task_id, MAX_TASK_ACTIVITY_PAGE)?;
    let mut work = standing(store, task_id)?;
    if let Some((body, posted)) = &done.earlier_reply {
        let heading = if *posted {
            "EARLIER REPLY, ALREADY POSTED"
        } else {
            "EARLIER DRAFT, NEVER POSTED, NOW OUT OF DATE"
        };
        let _ = write!(work, "--- {heading} ---\n{body}\n\n");
    }
    for piece in &done.work {
        let ended = if piece.state == TaskState::Abandoned {
            "GIVEN UP"
        } else {
            "FINISHED"
        };
        let report = email_reply_ai::latest_report(
            &store
                .list_task_activity(piece.task_id, MAX_TASK_ACTIVITY_PAGE)?
                .events,
        );
        let _ = write!(
            work,
            "--- WORK {ended}: {} ---\n{}\n\n",
            piece.title,
            prefix_within(&report, MAX_WORK_REPORT_BYTES)
        );
    }
    let work = prefix_within(&work, MAX_WORK_BYTES);
    let room = email_reply_ai::MAX_CONTEXT_BYTES.saturating_sub(work.len() + 128);
    let ticket = email_reply_ai::first_reply_context(&task.description, &history.events);
    Ok(format!("{work}{}", prefix_within(&ticket, room)))
}

impl AppState {
    /// One pass: keeps each held ticket linked to the work it led to, and
    /// drafts the reply for those whose work is now live.
    pub async fn follow_ticket_work(&self, writer: &EmailReplyWriter) {
        let Some(store) = self.task_store.as_ref() else {
            return;
        };
        match store.follow_ticket_work() {
            Ok(0) => {}
            Ok(_) => self.deliver_jira_transitions().await,
            Err(error) => {
                tracing::warn!(%error, "could not follow the work of held tickets");
                return;
            }
        }
        let waiting = match store.ticket_replies_to_write() {
            Ok(waiting) => waiting,
            Err(error) => {
                tracing::warn!(%error, "could not read which tickets need a reply");
                return;
            }
        };
        if write_replies(store, writer, waiting, |context| async move {
            email_reply_ai::write_ticket_reply(&context, &asked_for(INSTRUCTION))
                .await
                .map_err(|error| error.to_string())
        })
        .await
        {
            self.control_room_notify.notify_waiters();
        }
    }
}

/// Writes the waiting replies, and says whether any card changed.
async fn write_replies<W, F>(
    store: &TaskStore,
    writer: &EmailReplyWriter,
    waiting: Vec<TaskId>,
    write: W,
) -> bool
where
    W: Fn(String) -> F,
    F: Future<Output = Result<String, String>>,
{
    let mut changed = false;
    for task_id in waiting.into_iter().take(MAX_PER_PASS) {
        match write_one(store, task_id, &write).await {
            Ok(()) => changed = true,
            Err(why) => {
                let given_up = writer.failed(task_id).await;
                tracing::warn!(%task_id, given_up, reason = %why, "a ticket reply was not written");
                if given_up {
                    changed = true;
                    if let Err(error) = store.note_unwritten_ticket_reply(task_id, &why) {
                        tracing::warn!(%task_id, %error, "could not record a reply nobody wrote");
                    }
                }
            }
        }
    }
    changed
}

async fn write_one<W, F>(store: &TaskStore, task_id: TaskId, write: &W) -> Result<(), String>
where
    W: Fn(String) -> F,
    F: Future<Output = Result<String, String>>,
{
    let context = context_for(store, task_id).map_err(|error| error.to_string())?;
    let body = write(context).await?;
    // A turn takes a while: more work may have been filed for the ticket, or
    // somebody may have answered it.
    let still_waiting = store
        .ticket_replies_to_write()
        .map_err(|error| error.to_string())?
        .contains(&task_id);
    if !still_waiting {
        return Ok(());
    }
    store
        .draft_jira_reply_by(None, task_id, &body, unix_timestamp())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "ticket_reply_writer_tests.rs"]
mod tests;
