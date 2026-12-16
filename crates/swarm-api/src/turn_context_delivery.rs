//! Hands a busy Claude worker its waiting task messages after its next batch
//! of tool calls, through the engine (ADR 0305).
//!
//! Each pass first ends every hold the last one made: what the worker's hook
//! took is delivered, and what it did not comes back to the queue. The pass
//! then decides each message afresh. A resting terminal is typed into as
//! always; a busy one has its messages held again, so a hold never outlives
//! one pass, and the API never types a message the engine still holds.

use std::fmt::Write as _;

use swarm_domain::WorkerSessionId;
use swarm_persistence::{ClaimedTaskMessage, HeadsUpCandidate, TaskStore, TurnContextHoldEnd};
use swarm_terminal::{
    HostClient, HostRequest, HostResponse, MAX_TURN_CONTEXT_CHARS, TurnContextSettlement,
};

/// The one instruction held text arrives with.
pub(super) const TURN_CONTEXT_INSTRUCTION: &str = "[Swarm: this arrived while you were working. \
     Finish the step you are on, then act on it, unless it changes what you are doing now.]";

/// Heads the lines that name messages held behind the worker's Active task.
pub(super) const HEADS_UP_INSTRUCTION: &str = "[Swarm: heads-up only, nothing to do now. \
     These messages wait until you finish or set aside your Active task, and reach you in full \
     then:]";

/// How many held messages one heads-up names. The rest are named by a later
/// one, once these are.
const MAX_HEADS_UP_LINES: usize = 10;

/// What the running engine can do with held text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EngineHolds {
    /// It speaks protocol 20: it holds text for a session's next batch.
    Text,
    /// It is older, so it holds nothing, and never held anything.
    Nothing,
    /// It did not answer. Whatever it holds stays held until it does.
    Unknown,
}

/// Asks the engine its protocol, with the status request every engine answers.
pub(super) async fn engine_holds(client: &HostClient) -> EngineHolds {
    match client.request(&HostRequest::HostStatus).await {
        Ok(HostResponse::HostStatus { status })
            if swarm_terminal::supports_turn_context(status.protocol_version) =>
        {
            EngineHolds::Text
        }
        Ok(HostResponse::HostStatus { .. }) => EngineHolds::Nothing,
        _ => EngineHolds::Unknown,
    }
}

/// Ends every hold the last pass made, as the engine says it ended. Returns
/// whether a message was delivered or became uncertain.
///
/// An engine too old to hold text cannot have these: the one that held them
/// is gone, so whether the worker read them is unknown. An engine that does
/// not answer may still hand one over, so nothing is decided until it does.
pub(super) async fn end_holds(store: &TaskStore, client: &HostClient, engine: EngineHolds) -> bool {
    if engine == EngineHolds::Unknown {
        return false;
    }
    let holds = match store.turn_context_holds() {
        Ok(holds) => holds,
        Err(error) => {
            tracing::warn!(message = %error, "held task messages could not be read");
            return false;
        }
    };
    let mut changed = false;
    for hold in holds {
        let end = if engine == EngineHolds::Nothing {
            TurnContextHoldEnd::Unknown
        } else {
            let request = HostRequest::SettleTurnContext {
                session_id: hold.session_id,
                hold_id: hold.hold_id.clone(),
                withdraw: true,
            };
            match client.request(&request).await {
                Ok(HostResponse::TurnContextSettled { settlement }) => match settlement {
                    TurnContextSettlement::Taken { at } => TurnContextHoldEnd::Taken { at },
                    TurnContextSettlement::Withdrawn => TurnContextHoldEnd::Withdrawn,
                    TurnContextSettlement::Unknown => TurnContextHoldEnd::Unknown,
                    // Only a settle that does not withdraw leaves it held.
                    TurnContextSettlement::Held => continue,
                },
                other => {
                    tracing::warn!(session_id = %hold.session_id, response = ?other.map(|_| ()), "held task messages could not be settled; they stay held");
                    continue;
                }
            }
        };
        match store.settle_turn_context_hold(&hold.hold_id, end, crate::unix_timestamp()) {
            Ok(settled) => changed |= settled && end != TurnContextHoldEnd::Withdrawn,
            Err(error) => {
                tracing::warn!(session_id = %hold.session_id, message = %error, "a held task message's end could not be recorded");
            }
        }
    }
    changed
}

/// What became of an attempt to hold text for a session's next batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HoldOutcome {
    /// The engine holds it, or may: its claims stay in flight until the next
    /// pass asks the engine how it ended.
    Held,
    /// Nothing is held. Its claims wait for rest, as they did before.
    NotHeld,
}

/// Holds a busy worker's claimed messages for its next batch, with one line
/// for each message held behind its Active task.
pub(super) async fn hold_messages(
    store: &TaskStore,
    client: &HostClient,
    group: &[ClaimedTaskMessage],
    heads_up: &[HeadsUpCandidate],
) -> HoldOutcome {
    let Some(first) = group.first() else {
        return HoldOutcome::NotHeld;
    };
    // One claim per terminal, so every message in the group carries it, and
    // it names the hold.
    let hold_id = first.claim_id.as_str();
    let session = first.message.session_id;
    if group.iter().any(|claim| claim.claim_id != hold_id)
        || !store.takes_turn_context(session).unwrap_or(false)
    {
        return HoldOutcome::NotHeld;
    }
    let messages = group
        .iter()
        .map(|claim| claim.message.clone())
        .collect::<Vec<_>>();
    let message = crate::coordination_delivery::task_message_message(&messages);
    let Ok(body) = String::from_utf8(message.bytes) else {
        return HoldOutcome::NotHeld;
    };
    // The heads-up lines go only if everything fits; the messages come first.
    let (text, named) = match turn_context_text(Some(&body), heads_up) {
        Some(text) => (text, heads_up),
        None => match turn_context_text(Some(&body), &[]) {
            Some(text) => (text, &[][..]),
            None => return HoldOutcome::NotHeld,
        },
    };
    hold(store, client, session, hold_id, text, named).await
}

/// Holds a heads-up alone, for a worker whose messages all wait behind its
/// Active task.
pub(super) async fn hold_heads_up(
    store: &TaskStore,
    client: &HostClient,
    session: WorkerSessionId,
    heads_up: &[HeadsUpCandidate],
) -> HoldOutcome {
    let Some(text) = turn_context_text(None, heads_up) else {
        return HoldOutcome::NotHeld;
    };
    let hold_id = uuid::Uuid::now_v7().to_string();
    hold(store, client, session, &hold_id, text, heads_up).await
}

async fn hold(
    store: &TaskStore,
    client: &HostClient,
    session: WorkerSessionId,
    hold_id: &str,
    text: String,
    heads_up: &[HeadsUpCandidate],
) -> HoldOutcome {
    let named = heads_up
        .iter()
        .take(MAX_HEADS_UP_LINES)
        .map(|candidate| candidate.message_id.clone())
        .collect::<Vec<_>>();
    // RECORDED BEFORE IT IS HELD. A hold the engine had and this store did not
    // know would be handed over while its messages still waited to be typed.
    if let Err(error) =
        store.record_turn_context_hold(hold_id, session, &named, crate::unix_timestamp())
    {
        tracing::warn!(session_id = %session, message = %error, "a busy worker's message could not be held");
        return HoldOutcome::NotHeld;
    }
    let request = HostRequest::HoldTurnContext {
        session_id: session,
        hold_id: hold_id.to_owned(),
        text,
    };
    match client.request(&request).await {
        Ok(HostResponse::Acknowledged) => HoldOutcome::Held,
        // The engine said no, so it holds nothing: the record goes.
        Ok(response) => {
            tracing::warn!(session_id = %session, ?response, "the engine did not hold a busy worker's message");
            if let Err(error) = store.forget_turn_context_hold(hold_id) {
                tracing::warn!(session_id = %session, message = %error, "a refused hold could not be forgotten; the next pass settles it");
                return HoldOutcome::Held;
            }
            HoldOutcome::NotHeld
        }
        // No answer: the engine may hold it, and the next pass asks.
        Err(error) => {
            tracing::warn!(session_id = %session, message = %error, "whether the engine held a busy worker's message is unknown");
            HoldOutcome::Held
        }
    }
}

/// The text a worker's hook prints: the messages in full under the one
/// instruction, then a line for each held message. `None` when there is
/// nothing to say or it would not fit.
pub(super) fn turn_context_text(
    messages: Option<&str>,
    heads_up: &[HeadsUpCandidate],
) -> Option<String> {
    let mut text = String::new();
    if let Some(messages) = messages {
        text.push_str(TURN_CONTEXT_INSTRUCTION);
        text.push('\n');
        // The `\r` that would press Enter after typing has no place here.
        text.push_str(messages.trim_end_matches('\r'));
    }
    if !heads_up.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(HEADS_UP_INSTRUCTION);
        for candidate in heads_up.iter().take(MAX_HEADS_UP_LINES) {
            let _ = write!(
                text,
                "\n- From {} on task {} \"{}\" (message {})",
                sender(&candidate.sender),
                candidate.task_id,
                candidate.task_title,
                candidate.message_id
            );
        }
    }
    (!text.is_empty() && text.chars().count() <= MAX_TURN_CONTEXT_CHARS).then_some(text)
}

fn sender(stored: &str) -> &'static str {
    match stored {
        "queen" => "Queen",
        "operator" => "the operator",
        _ => "a worker",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(n: usize) -> HeadsUpCandidate {
        HeadsUpCandidate {
            message_id: format!("m{n}"),
            session_id: WorkerSessionId::new(),
            task_id: format!("t{n}"),
            task_title: "Later".into(),
            sender: "queen".into(),
        }
    }

    #[test]
    fn held_text_is_the_typed_message_under_one_instruction_then_the_heads_up() {
        let text = turn_context_text(
            Some("[Message via Swarm · m0]\nGo on #12\r"),
            &[candidate(1)],
        )
        .unwrap();
        assert_eq!(
            text,
            format!(
                "{TURN_CONTEXT_INSTRUCTION}\n[Message via Swarm · m0]\nGo on #12\n\n\
                 {HEADS_UP_INSTRUCTION}\n- From Queen on task t1 \"Later\" (message m1)"
            )
        );
        assert!(
            turn_context_text(None, &[]).is_none(),
            "nothing to say is no hold"
        );
    }

    #[test]
    fn text_longer_than_claude_shows_whole_is_not_held_and_a_heads_up_is_bounded() {
        let long = "x".repeat(MAX_TURN_CONTEXT_CHARS);
        assert!(turn_context_text(Some(&long), &[]).is_none());
        let many = (0..MAX_HEADS_UP_LINES + 5)
            .map(candidate)
            .collect::<Vec<_>>();
        let text = turn_context_text(None, &many).unwrap();
        assert_eq!(text.matches("\n- From").count(), MAX_HEADS_UP_LINES);
    }
}
