use rusqlite::{Transaction, params};

use crate::TaskStoreError;

/// How long a coordinator refusal must stand before it is the operator's
/// problem, matching what the control room already shows.
pub(crate) const HELD_DELIVERY_GRACE_SECONDS: i64 = 15 * 60;
/// A refusal nothing has observed for this long is stale rather than standing.
const STALE_REFUSAL_SECONDS: i64 = 60 * 60;

/// One thing on the Needs-you queue, as the SERVER sees it.
///
/// The count the operator reads has only ever been summed in the browser
/// (`App.tsx`, `attentionCount`), which is why push could never cover it: the
/// server's enqueue was a single SELECT over `decision_requests` and had no
/// idea the other four sources existed. Widening the notification schema alone
/// would not have helped — there was nothing on this side to widen it FOR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NeedsYouSubject {
    /// Which of the seven sources this came from.
    pub(crate) kind: &'static str,
    /// Stable identity for one item, and the deduplication key for a delivery.
    ///
    /// Replaces `decision_id` in that role. Two of the seven sources are
    /// singletons — held deliveries and Queen automation are one card however
    /// much sits behind them — so the key cannot simply be a row id.
    pub(crate) subject_key: String,
    /// When this became the operator's problem. The watermark compares against
    /// this, so it must be when the ITEM arrived, not when it was last touched.
    pub(crate) created_at: i64,
    /// Only decisions carry one; everything else is normal.
    pub(crate) urgency: String,
}

impl NeedsYouSubject {
    pub(crate) fn clarification_id(&self) -> Option<&str> {
        (self.kind == "decision")
            .then(|| {
                self.subject_key
                    .split_once(":clarification:")
                    .map(|(_, round)| round)
            })
            .flatten()
    }

    /// The decision this names, for the FK that keeps a delivery cascading away
    /// when its decision is deleted.
    ///
    /// Only decisions have one. The widened CHECK requires every other kind to
    /// leave it NULL, so this must return None for them rather than inventing a
    /// value — the constraint is what stops a future source quietly reusing the
    /// decision column and making `subject_key` decorative again.
    pub(crate) fn decision_id(&self) -> Option<&str> {
        (self.kind == "decision")
            .then(|| self.subject_key.strip_prefix("decision:"))
            .flatten()
            .map(|identity| {
                identity
                    .split_once(":clarification:")
                    .map_or(identity, |(decision, _)| decision)
            })
    }
}

/// Everything currently waiting on the operator, from every source.
///
/// Deliberately transaction-level SQL rather than calls to the existing
/// `&self` readers. Those take the connection mutex, and this runs inside a
/// transaction that already holds it.
///
/// Mirrors `attentionCount` in `App.tsx`. The two must agree: a badge that
/// disagrees with the page teaches the operator to stop believing the badge,
/// and a notification that disagrees with both is worse again.
pub(crate) fn needs_you_subjects(
    transaction: &Transaction<'_>,
    now: i64,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let mut subjects = Vec::new();
    subjects.extend(pending_decisions(transaction)?);
    subjects.extend(pending_assists(transaction)?);
    subjects.extend(queen_automation_attention(transaction)?);
    subjects.extend(held_deliveries(transaction, now)?);
    subjects.extend(emails_awaiting_a_reply(transaction)?);
    subjects.extend(held_jira_resolutions(transaction)?);
    subjects.extend(jira_replies_awaiting(transaction)?);
    subjects.extend(crate::outgoing_drafts::needs_you(transaction)?);
    subjects.extend(github_reviews_owed(transaction)?);
    subjects.extend(permission_prompts(transaction)?);
    subjects.extend(queen_late_work(transaction, now)?);
    Ok(subjects)
}

/// Drafts and reviews Queen has left untouched past her limit (ADR 0249).
///
/// One item each, keyed by when it was last hers afresh, so a new stall on
/// the same task is news again and the same one is not. Pushed under the
/// `queen_automation` kind, which already means Queen needs the operator: a
/// kind of its own would rebuild the delivery table for no other change.
fn queen_late_work(
    transaction: &Transaction<'_>,
    now: i64,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    Ok(crate::queen_limits::late_queen_work(transaction, now)?
        .into_iter()
        .map(|late| NeedsYouSubject {
            kind: "queen_automation",
            subject_key: format!("queen-late:{}:{}", late.task_id, late.untouched_since),
            created_at: late.due_at,
            urgency: "normal".to_owned(),
        })
        .collect())
}

/// Workers stopped at a permission prompt (ADR 0206).
///
/// One item each, keyed by when the wait was first seen, so a new dialog is
/// news again and the same one is not. The roster reads the same rows, so the
/// badge and the page agree.
fn permission_prompts(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let mut statement = transaction.prepare(
        "SELECT prompt.worker_id, prompt.opened_at
             FROM permission_prompts prompt
             JOIN worker_profiles worker
               ON worker.id = prompt.worker_id AND worker.archived_at IS NULL",
    )?;
    let rows = statement.query_map([], |row| {
        let worker: String = row.get(0)?;
        let opened_at: i64 = row.get(1)?;
        Ok(NeedsYouSubject {
            kind: "permission_prompt",
            subject_key: format!("permission:{worker}:{opened_at}"),
            created_at: opened_at,
            urgency: "normal".to_owned(),
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Reviews GitHub still asks of the operator, whose notes are written
/// (ADR 0175).
///
/// One card each, like the Jira resolutions: each is one pull request, and
/// reviewing one says nothing about another. The same predicate as the list
/// the card shows, so the badge and the page agree.
fn github_reviews_owed(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let mut statement = transaction.prepare(concat!(
        "SELECT task.id, ",
        crate::github_asks::github_review_owed_since!(),
        " FROM github_ask_links link JOIN tasks task ON task.id = link.task_id WHERE ",
        crate::github_asks::github_review_owed!()
    ))?;
    let rows = statement.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok(NeedsYouSubject {
            kind: "github_review",
            subject_key: format!("github-review:{id}"),
            created_at: row.get(1)?,
            urgency: "normal".to_owned(),
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

/// Completed tickets whose resolution waits for the operator (ADR 0120).
///
/// One card each, like the email replies: each is one requester's ticket,
/// and confirming one says nothing about another.
fn held_jira_resolutions(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    // A drafted reply's card stands in for this one (ADR 0177), as in the
    // list the card shows.
    let mut statement = transaction.prepare(concat!(
        "SELECT delivery.task_id, delivery.updated_at
         FROM jira_transition_deliveries delivery
         JOIN tasks t ON t.id = delivery.task_id
         JOIN jira_issue_links link ON link.task_id = t.id
         WHERE delivery.state = 'held' AND t.state = 'completed' AND t.removed_at IS NULL
           AND NOT EXISTS (
               SELECT 1 FROM jira_reply_drafts draft WHERE draft.task_id = t.id AND ",
        crate::jira_replies::jira_reply_owed!(),
        ") AND NOT ",
        crate::ticket_work::ticket_not_ready!("t.id")
    ))?;
    let rows = statement.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok(NeedsYouSubject {
            kind: "jira_resolution",
            subject_key: format!("jira-resolution:{id}"),
            created_at: row.get(1)?,
            urgency: "normal".to_owned(),
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

/// Jira replies a worker drafted that wait on the operator (ADR 0177).
///
/// One card each, like the held resolutions it can stand in for. Pushed under
/// the `jira_resolution` kind: a push's kind changes nothing but its test and
/// decision handling, and a kind of its own would rebuild the table again.
fn jira_replies_awaiting(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let mut statement = transaction.prepare(concat!(
        "SELECT draft.task_id, draft.drafted_at
         FROM jira_reply_drafts draft
         JOIN tasks task ON task.id = draft.task_id
         JOIN jira_issue_links link ON link.task_id = task.id
         WHERE task.removed_at IS NULL AND ",
        crate::jira_replies::jira_reply_owed!()
    ))?;
    let rows = statement.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok(NeedsYouSubject {
            kind: "jira_resolution",
            subject_key: format!("jira-reply:{id}"),
            created_at: row.get(1)?,
            urgency: "normal".to_owned(),
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn pending_decisions(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let clarifications = crate::decision_clarification::summaries_from(transaction)?;
    // A command card Queen may grant is not the operator's to answer, so it
    // is not in Needs you and does not notify them (ADR 0158).
    let mut statement = transaction.prepare(concat!(
        "SELECT d.id, d.created_at, d.urgency FROM decision_requests d
         WHERE d.state = 'pending' AND d.hive_id = (
             SELECT hive_id FROM local_hive_identity WHERE singleton = 1
         ) AND NOT ",
        crate::queen_grants::queen_card!("d")
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut subjects = Vec::new();
    for row in rows {
        let (id, created_at, urgency) = row?;
        let decision_id: swarm_domain::DecisionRequestId =
            id.parse().map_err(|_| rusqlite::Error::InvalidQuery)?;
        let summary = clarifications.get(&decision_id);
        if summary
            .is_some_and(|value| value.next_move == swarm_domain::ClarificationNextMove::Requester)
        {
            continue;
        }
        // A reply is a new attention cycle even if the previous push was sent
        // and the entire question/reply happened between coordinator passes.
        let subject_key = summary.and_then(|value| value.latest_reply_id).map_or_else(
            || format!("decision:{id}"),
            |reply| format!("decision:{id}:clarification:{reply}"),
        );
        subjects.push(NeedsYouSubject {
            kind: "decision",
            subject_key,
            created_at: summary
                .and_then(|value| value.latest_reply_at)
                .map_or(created_at, |reply_at| created_at.max(reply_at)),
            urgency,
        });
    }
    Ok(subjects)
}

fn pending_assists(transaction: &Transaction<'_>) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let mut statement = transaction.prepare(
        "SELECT request_id, created_at FROM apiary_steward_assist_requests
         WHERE state = 'pending'",
    )?;
    let rows = statement.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok(NeedsYouSubject {
            kind: "assist",
            subject_key: format!("assist:{id}"),
            created_at: row.get(1)?,
            urgency: "normal".to_owned(),
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Queen is stuck, or has finished and needs the operator.
///
/// Mirrors `queenAutomationNeedsAttention`, INCLUDING its suppression: a
/// completed run that needs the operator only counts when Queen also has a
/// decision pending, because otherwise the decision itself is the item and
/// counting both would show one problem as two.
fn queen_automation_attention(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let row = transaction
        .query_row(
            "SELECT state, outcome, run_id, COALESCE(finished_at, delivered_at, requested_at, updated_at)
             FROM queen_automation WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .ok();
    let Some((state, outcome, run_id, at)) = row else {
        return Ok(Vec::new());
    };
    let queen_decision_pending: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM decision_requests d
         JOIN worker_profiles w ON w.id = d.requesting_worker_id
         WHERE d.state = 'pending' AND w.role = 'queen'",
        [],
        |row| row.get(0),
    )?;
    // REPLICATED EXACTLY, INCLUDING A QUIRK. The browser computes
    //
    //   queenAutomationNeedsAttention(status, pendingQueenDecisionCount > 0)
    //     && pendingQueenDecisionCount === 0
    //
    // and that helper's second branch — completed with outcome needs_operator —
    // REQUIRES a pending Queen decision, which the `=== 0` then excludes. So
    // that branch can never contribute, and in practice this counts exactly one
    // case: an uncertain run with no Queen decision pending.
    //
    // Left as it is on purpose. Making the server disagree with the browser
    // about what Needs you holds would be a worse defect than the redundancy,
    // and changing what counts is a product decision rather than a wiring one.
    // Filed rather than fixed here.
    if !(state == "uncertain" && queen_decision_pending == 0) {
        return Ok(Vec::new());
    }
    let _ = outcome;
    Ok(vec![NeedsYouSubject {
        kind: "queen_automation",
        subject_key: format!(
            "queen-automation:{}",
            run_id.unwrap_or_else(|| "none".into())
        ),
        created_at: at,
        urgency: "normal".to_owned(),
    }])
}

/// Work a coordinator refused to hand on, standing long enough to be the
/// operator's problem. One item however many deliveries sit behind it.
fn held_deliveries(
    transaction: &Transaction<'_>,
    now: i64,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let earliest: Option<i64> = transaction.query_row(
        "SELECT MIN(first_observed_at) FROM coordinator_refusals
         WHERE cleared_at IS NULL
           AND ?1 - first_observed_at >= ?2
           AND ?1 - last_observed_at <= ?3",
        params![now, HELD_DELIVERY_GRACE_SECONDS, STALE_REFUSAL_SECONDS],
        |row| row.get(0),
    )?;
    Ok(earliest
        .map(|created_at| NeedsYouSubject {
            kind: "held_delivery",
            subject_key: "held-deliveries".to_owned(),
            created_at,
            urgency: "normal".to_owned(),
        })
        .into_iter()
        .collect())
}

/// Finished work whose requester was never answered.
///
/// The one source where the cost of silence lands on someone who is not the
/// operator: a reply sat unanswered for eleven days before anything noticed.
fn emails_awaiting_a_reply(
    transaction: &Transaction<'_>,
) -> Result<Vec<NeedsYouSubject>, TaskStoreError> {
    let mut statement = transaction.prepare(&format!(
        "SELECT t.id, MIN(link.received_at)
         FROM tasks t
         JOIN email_message_links link ON link.task_id = t.id
         WHERE t.state = 'completed' AND t.removed_at IS NULL
           AND NOT EXISTS (
               SELECT 1 FROM email_reply_deliveries reply
               WHERE reply.task_id = t.id AND reply.state = 'delivered'
           )
           AND NOT EXISTS (
               SELECT 1 FROM email_reply_outcomes outcome WHERE outcome.task_id = t.id
           )
           AND NOT {}
         GROUP BY t.id",
        crate::email::REPLY_BEING_WRITTEN,
    ))?;
    let rows = statement.query_map([], |row| {
        let id: String = row.get(0)?;
        Ok(NeedsYouSubject {
            kind: "email_reply",
            subject_key: format!("email-reply:{id}"),
            created_at: row.get(1)?,
            urgency: "normal".to_owned(),
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}
