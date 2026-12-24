//! Email and Jira posts the operator sends from Needs you (ADR 0336).
//!
//! The press sends in the request itself and answers with what Outlook or Jira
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
use swarm_persistence::{OutgoingContent, OutgoingDraft, OutgoingOutcome, TaskStoreError};

use super::{
    ApiError, AppState, authorize,
    jira::{JiraPostError, JiraPosted, NewIssue},
    outlook::{NewMail, OutlookDraft, OutlookError, OutlookProbe},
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
    authorize(&state, &headers)?;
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
        OutgoingContent::JiraComment { issue_key, body } => {
            posted(state.jira_readiness.post_comment(issue_key, body).await)
        }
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
    }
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
    }
}

#[cfg(test)]
#[path = "outgoing_routes_tests.rs"]
mod tests;
