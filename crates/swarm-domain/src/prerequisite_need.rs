//! Why a task cannot go on without the one it waits on (ADR 0265).
//!
//! Blocked is a wait on another task, and it is easy to use as a queue: the
//! other one matters more, so this one is blocked behind it. That hides work
//! that could start from whoever is free. So a block on a task says what that
//! task makes which this one needs, and one whose only reason is order is
//! refused with the moves that do order work.
//!
//! Active work that only makes way for something else is set aside instead: it
//! goes back to Ready (ADR 0270).

use crate::task_waits::marker;

/// The line of a Blocked note that says it.
pub const PREREQUISITE_NEED_MARKER: &str = "Needs from it:";

/// The most a need may run to: a sentence or two, shown beside the link.
pub const MAX_PREREQUISITE_NEED_BYTES: usize = 500;

/// Words that say which goes first and not what is missing. Each is a phrase,
/// because the bare words also name things: an order for a magazine, a queue
/// of messages, the first page. Read against 30 days of real reasons before
/// they were chosen (ADR 0265).
const ORDER_PHRASES: &[&str] = &[
    "only order",
    "order only",
    "just order",
    "write order",
    "board order",
    "queue order",
    "goes first",
    "go first",
    "going first",
    "comes first",
    "come first",
    "to be done first",
    "should be first",
    "one at a time",
    "higher priority",
    "more important",
    "more urgent",
    "lower priority",
    "its turn",
    "next in line",
    "ahead of this",
    "before this one",
    "taken after",
    "take it after",
];

/// The moves that order work, named by every refusal of an order block.
const ORDER_MOVES: &str = "Leave this one Ready: Swarm hands out Ready work by what matters, and a \
     better-placed task goes first even to a worker that holds Ready work of its own. To move \
     the other one up, say when it is due or who it affects with swarm_propose_task_importance, \
     or have Queen put it first with swarm_promote_task. Active work that must make way goes \
     back to Ready too, with a note saying what goes first, and comes back to its worker by \
     itself.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PrerequisiteNeedError {
    Missing,
    TooLong,
    OnlyOrder(String),
}

impl std::fmt::Display for PrerequisiteNeedError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(
                formatter,
                "Blocking a task on another says what it needs from that one. Add this line to \
                 the note: \"{PREREQUISITE_NEED_MARKER} <what that task makes that this one \
                 cannot go on without>\", for example \"{PREREQUISITE_NEED_MARKER} the column it \
                 adds to orders\". The board shows it beside the link.\n\nIf this one could start \
                 without it, it is not blocked, and order is not a wait. {ORDER_MOVES}"
            ),
            Self::TooLong => write!(
                formatter,
                "\"{PREREQUISITE_NEED_MARKER}\" is longer than {MAX_PREREQUISITE_NEED_BYTES} \
                 bytes. Name the one thing it needs, and keep the rest in the note."
            ),
            Self::OnlyOrder(need) => write!(
                formatter,
                "\"{need}\" says which one goes first, not what is missing, and Blocked is not a \
                 place in the queue (ADR 0265). {ORDER_MOVES}\n\nIf it does need something from \
                 that task, name the thing instead of the order."
            ),
        }
    }
}

impl std::error::Error for PrerequisiteNeedError {}

/// What the note says this task needs from the one it is being blocked on.
///
/// # Errors
/// Refuses a note with no such line, one that is too long, and one that says
/// only which of the two goes first.
pub fn prerequisite_need(note: &str) -> Result<&str, PrerequisiteNeedError> {
    let need = marker(note, PREREQUISITE_NEED_MARKER).ok_or(PrerequisiteNeedError::Missing)?;
    if need.len() > MAX_PREREQUISITE_NEED_BYTES {
        return Err(PrerequisiteNeedError::TooLong);
    }
    refuse_only_order(need)?;
    Ok(need)
}

/// Refuses a reason for a link that says only which of the two goes first: the
/// task could simply be Ready.
///
/// # Errors
/// Refuses it with the moves that order work.
pub fn refuse_only_order(reason: &str) -> Result<(), PrerequisiteNeedError> {
    if says_only_order(reason) {
        return Err(PrerequisiteNeedError::OnlyOrder(reason.trim().to_owned()));
    }
    Ok(())
}

/// Whether the words say which goes first instead of what is missing.
fn says_only_order(reason: &str) -> bool {
    let words = reason
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let words = format!(" {words} ");
    ORDER_PHRASES
        .iter()
        .any(|phrase| words.contains(&format!(" {phrase} ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_says_what_it_needs_from_the_other_task() {
        let note = "The export reads a column that does not exist yet.\n\
                    Needs from it: the paid_at column it adds to orders";
        assert_eq!(
            prerequisite_need(note),
            Ok("the paid_at column it adds to orders")
        );
        // A wait on a person has a Needs line of its own, and it is not this.
        let person = "Waiting on: Queen\nNeeds: which table it goes in";
        assert_eq!(
            prerequisite_need(person),
            Err(PrerequisiteNeedError::Missing)
        );
        let long = format!("Needs from it: {}", "x".repeat(501));
        assert_eq!(
            prerequisite_need(&long),
            Err(PrerequisiteNeedError::TooLong)
        );
    }

    #[test]
    fn a_block_that_only_orders_work_is_refused_with_the_moves_that_do() {
        for need in [
            "nothing, the other one goes first",
            "Taken after the follow-up cards, so string rounds stay one at a time.",
            "Parked behind pinned posts, in write order",
            "It is higher-priority work",
        ] {
            let note = format!("Needs from it: {need}");
            let refused = prerequisite_need(&note).expect_err(need).to_string();
            assert!(refused.contains(need), "{refused}");
            // Where Active work that must make way goes instead (ADR 0270).
            assert!(refused.contains("goes back to Ready too"), "{refused}");
            assert!(refused.contains("swarm_promote_task"), "{refused}");
            assert!(
                refused.contains("swarm_propose_task_importance"),
                "{refused}"
            );
        }
    }

    /// The bare words name things too, and a need that uses one is a need.
    #[test]
    fn a_need_that_mentions_an_order_or_a_queue_is_still_a_need() {
        for need in [
            "the order confirmation email it adds",
            "the message queue it creates",
            "the first page's new address",
            "the migration it ships first, which adds the column this reads",
            "the priority field it adds to the form",
        ] {
            assert_eq!(
                prerequisite_need(&format!("Needs from it: {need}")),
                Ok(need)
            );
        }
    }
}
