//! Email and Jira posts, and tasks and messages for a switchboard agent, that
//! the operator sends from Needs you (ADR 0336, ADR 0342).
//!
//! The press sends in the request itself and answers with what the other side
//! said. The send runs on its own task, so a page closed mid-press does not
//! leave it half done.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use swarm_domain::TaskId;
use swarm_persistence::{OutgoingContent, OutgoingDraft, OutgoingOutcome, TaskStoreError};
use uuid::Uuid;

use super::{
    ApiError, AppState, authorize,
    jira::{JiraPostError, JiraPosted, NewIssue},
    outlook::{NewMail, OutlookDraft, OutlookError, OutlookProbe},
    switchboard::SwitchboardError,
    switchboard_outgoing::held_back_from_the_switchboard,
    task_store, task_store_error, unix_timestamp,
};

/// The card offers a reconnect on this one, as a reply's card does (ADR 0121).
const RECONNECT_FOR_DRAFTS: &str = "draft_permission_missing";

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum PressAction {
    Send,
    SaveDraft,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PressRequest {
    revision: i64,
    action: PressAction,
    content: OutgoingContent,
    /// The mailbox a new email leaves from: the one the card showed.
    #[serde(default)]
    account_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct PressAnswer {
    /// `sent`, `saved`, `refused` or `uncertain`.
    state: &'static str,
    error: Option<String>,
    /// The ticket, for a Jira post.
    key: Option<String>,
    link: Option<String>,
}

#[derive(Serialize)]
struct Mailbox {
    id: String,
    address: String,
}

#[derive(Serialize)]
struct OutgoingList {
    drafts: Vec<OutgoingDraft>,
    /// The linked mailboxes, the default first.
    mailboxes: Vec<Mailbox>,
}

pub(super) async fn outgoing_drafts(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let drafts = task_store(&state)?
        .outgoing_drafts_awaiting()
        .map_err(|error| task_store_error(&error))?;
    let mailboxes = if drafts.iter().any(|draft| draft.content.is_email()) {
        let outlook = state.outlook.read().await.clone();
        outlook
            .linked_accounts()
            .await
            .into_iter()
            .map(|account| Mailbox {
                id: account.id,
                address: account.address,
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(OutgoingList { drafts, mailboxes }),
    )
        .into_response())
}

pub(super) async fn press_outgoing_draft(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(request): Json<PressRequest>,
) -> Result<Response, ApiError> {
    // Goes out in the operator's name: never on loopback trust (ADR 0364).
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let store = task_store(&state)?;
    if request.action == PressAction::SaveDraft && !request.content.is_email() {
        return Err(task_store_error(&TaskStoreError::InvalidOutgoingDraft(
            "only an email can be saved in Outlook".into(),
        )));
    }
    let draft = store
        .press_outgoing_draft(&id, request.revision, request.content)
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    let sending = Arc::clone(&state);
    let (action, account) = (request.action, request.account_id);
    let answer = tokio::spawn(async move {
        let answer = carry(&sending, &draft, action, account.as_deref()).await;
        let why = answer.error.as_deref().unwrap_or_default();
        let outcome = match answer.state {
            "sent" => answer
                .key
                .as_deref()
                .map_or(OutgoingOutcome::Sent, OutgoingOutcome::Posted),
            "saved" => OutgoingOutcome::SavedAsDraft,
            "refused" => OutgoingOutcome::Refused(why),
            _ => OutgoingOutcome::Uncertain(why),
        };
        let recorded = task_store(&sending)?
            .finish_outgoing_draft(&draft.id, outcome, unix_timestamp())
            .map_err(|error| task_store_error(&error));
        sending.control_room_notify.notify_waiters();
        recorded.map(|()| answer)
    })
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "outgoing_draft_interrupted",
            "Swarm stopped while sending this. Check whether it went out before sending it again.",
        )
    })??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(answer)).into_response())
}

pub(super) async fn drop_outgoing_draft(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let dropped = task_store(&state)?
        .drop_outgoing_draft(&id, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    if !dropped {
        return Err(task_store_error(&TaskStoreError::OutgoingDraftNotWaiting));
    }
    state.control_room_notify.notify_waiters();
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Sends one pressed draft and says what came of it.
async fn carry(
    state: &AppState,
    draft: &OutgoingDraft,
    action: PressAction,
    account_id: Option<&str>,
) -> PressAnswer {
    match &draft.content {
        OutgoingContent::Email {
            to,
            cc,
            subject,
            body,
        } => {
            let Some(account_id) = account_id else {
                return refused("Email is not connected, or no mailbox was chosen");
            };
            let outlook = state.outlook.read().await.clone();
            let mail = NewMail {
                to,
                cc,
                subject,
                body,
            };
            match action {
                PressAction::Send => sent(outlook.send_new(account_id, mail).await),
                PressAction::SaveDraft => saved(outlook.draft_new(account_id, mail).await),
            }
        }
        OutgoingContent::EmailReply { body, .. } => {
            let outlook = state.outlook.read().await.clone();
            reply(&outlook, draft, body, action).await
        }
        OutgoingContent::JiraComment {
            issue_key,
            body,
            staff_only,
        } => posted(
            state
                .jira_readiness
                .post_comment(issue_key, body, *staff_only)
                .await,
        ),
        OutgoingContent::JiraIssue {
            project_key,
            issue_type,
            summary,
            body,
            assignee,
        } => posted(
            state
                .jira_readiness
                .create_issue(NewIssue {
                    project_key,
                    issue_type,
                    summary,
                    body,
                    assignee: assignee.as_ref(),
                })
                .await,
        ),
        OutgoingContent::SwitchboardTask { to, body, task_id } => {
            let answer =
                to_the_switchboard(state, &draft.id, "send_task", *task_id, to, body).await;
            if let (Some(task_id), "sent", Some(link)) = (task_id, answer.state, &answer.link)
                && let Ok(store) = task_store(state)
                && let Err(error) = store.record_sent_switchboard_task(*task_id, link, to)
            {
                // It is sent all the same. Its answer comes as a new draft.
                tracing::warn!(%error, "a sent switchboard task could not be tied to its task here");
            }
            answer
        }
        OutgoingContent::SwitchboardMessage { to, body } => {
            to_the_switchboard(state, &draft.id, "send_message", None, to, body).await
        }
    }
}

/// Sends one switchboard draft as this Hive's agent. The operator's edit is
/// checked as the draft was: every post there is (ADR 0341).
async fn to_the_switchboard(
    state: &AppState,
    draft_id: &str,
    tool: &str,
    for_task: Option<TaskId>,
    to: &str,
    body: &str,
) -> PressAnswer {
    let held =
        task_store(state).map(|store| held_back_from_the_switchboard(state, store, for_task, body));
    match held {
        Ok(Ok(None)) => {}
        Ok(Ok(Some(held))) => return refused(format!("The words hold {held}")),
        _ => return refused("Swarm could not check the words against its board"),
    }
    let arguments = json!({
        "to": to,
        "body": body,
        "client_id": write_id(draft_id, tool, to, body),
    });
    match state.switchboard.call(tool, &arguments).await {
        Ok(answer) => {
            let id = |name: &str| {
                answer[name]
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
            };
            let link = match id("task_id") {
                Some(task) => state.switchboard.link_to(task),
                None => id("conversation_id")
                    .and_then(|talk| state.switchboard.link_to_conversation(talk)),
            };
            done("sent", None, link)
        }
        Err(SwitchboardError::Refused(why)) => refused(why),
        Err(SwitchboardError::Uncertain(why)) => {
            uncertain(&format!("It may have been sent: {why}"))
        }
    }
}

/// The switchboard stores a write once for each of these, so pressing again
/// after an unknown result sends the same words once. Edited words are another
/// write, as it refuses one id for two.
fn write_id(draft_id: &str, tool: &str, to: &str, body: &str) -> Uuid {
    let mut hash = Sha256::new();
    for part in [draft_id, tool, to, body] {
        hash.update(part.len().to_be_bytes());
        hash.update(part);
    }
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

/// Answers from the mailbox that was written to. A filed message has a new
/// Graph id, so one that is not found is looked up by the id that stays.
async fn reply(
    outlook: &OutlookProbe,
    draft: &OutgoingDraft,
    body: &str,
    action: PressAction,
) -> PressAnswer {
    let Some(thread) = &draft.thread else {
        return refused("The email this answers is no longer in Swarm");
    };
    let account = &thread.integration_id;
    let mut message = thread.message_id.clone();
    let mut looked_up = false;
    loop {
        let (answer, missing) = match action {
            PressAction::Send => {
                let outcome = outlook.reply_from(account, &message, body).await;
                let missing = matches!(outcome, Err(OutlookError::NotFound));
                (sent(outcome.map(|_| ())), missing)
            }
            PressAction::SaveDraft => {
                let outcome = outlook.reply_draft_from(account, &message, body).await;
                let missing = matches!(outcome, Err(OutlookError::NotFound));
                (saved(outcome), missing)
            }
        };
        if !missing || looked_up {
            return answer;
        }
        looked_up = true;
        let Some(internet_id) = thread.internet_message_id.as_deref() else {
            return answer;
        };
        match outlook
            .message_id_for_internet_id(account, internet_id)
            .await
        {
            Ok(current) => message = current,
            Err(_) => return answer,
        }
    }
}

fn refused(why: impl Into<String>) -> PressAnswer {
    PressAnswer {
        state: "refused",
        error: Some(why.into()),
        key: None,
        link: None,
    }
}

fn uncertain(why: &str) -> PressAnswer {
    PressAnswer {
        state: "uncertain",
        ..refused(why)
    }
}

fn done(state: &'static str, key: Option<String>, link: Option<String>) -> PressAnswer {
    PressAnswer {
        state,
        error: None,
        key,
        link,
    }
}

fn sent(outcome: Result<(), OutlookError>) -> PressAnswer {
    match outcome {
        Ok(()) => done("sent", None, None),
        Err(OutlookError::AmbiguousDelivery) => {
            uncertain("Outlook did not confirm it, so it may have been sent")
        }
        Err(error) => refused(error.to_string()),
    }
}

fn saved(outcome: Result<OutlookDraft, OutlookError>) -> PressAnswer {
    match outcome {
        Ok(draft) => done("saved", None, draft.web_link),
        Err(OutlookError::DraftPermissionMissing) => refused(RECONNECT_FOR_DRAFTS),
        Err(error) => refused(error.to_string()),
    }
}

fn posted(outcome: Result<JiraPosted, JiraPostError>) -> PressAnswer {
    match outcome {
        Ok(posted) => done("sent", Some(posted.key), posted.link),
        Err(JiraPostError::Refused(why)) => refused(why),
        Err(JiraPostError::Unknown) => {
            uncertain("Jira did not confirm it, so it may have been posted")
        }
        Err(JiraPostError::NotConfirmedStaffOnly) => uncertain(
            "It is on the ticket, but Jira did not say it kept it to staff, so the person who raised it may see it",
        ),
    }
}

#[cfg(test)]
#[path = "outgoing_routes_tests.rs"]
mod tests;
