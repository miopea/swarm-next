//! The operator's recorded orders (ADR 0247).
//!
//! An order is the operator's own words with an end, such as "only main
//! workers tonight". Swarm records it, the board shows it while it is in
//! force, and Queen cites it by its id whenever she acts on it. Only the
//! operator records or lifts one: on the board, or by pressing the card an
//! agent files when the order was given at its prompt. A rule nobody recorded
//! binds nothing (ADR 0243).
//!
//! This module holds the rules. The clock adapter works out when the next
//! morning is, in the Hive's own time zone, and hands it in.

use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};
use uuid::Uuid;

use crate::DecisionRequestId;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OperatorOrderId(Uuid);

impl OperatorOrderId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for OperatorOrderId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for OperatorOrderId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for OperatorOrderId {
    type Err = uuid::Error;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(value).map(Self)
    }
}

/// The longest order, in characters. An order is a sentence the operator
/// said, not a policy document.
pub const MAX_ORDER_CHARS: usize = 500;

/// The most of the operator's own words an order card shows beside the order.
pub const MAX_ORDER_SAID_CHARS: usize = 2_000;

/// The most orders in force at once. Each one is read at the top of every
/// Queen review, so the list stays short enough to read.
pub const MAX_ORDERS_IN_FORCE: usize = 20;

/// The most order cards one agent may have waiting for the operator.
pub const MAX_PENDING_ORDER_CARDS: usize = 3;

/// The furthest ahead a dated end may be. Longer than this is "until I lift
/// it", which the board keeps listing.
pub const MAX_ORDER_SECONDS: i64 = 366 * 24 * 60 * 60;

/// The order card's one button. Pressing it records the order, by an
/// equality check against this label and never a reading of prose, as a
/// command card's grant does.
pub const RECORD_ORDER_ACTION: &str = "Record this order";

/// Whether an answer offered on a card claims a lift (ADR 0288).
///
/// Pressing an answer records that answer and nothing else, so a card cannot
/// lift an order. The operator lifts one with its Lift button on the board.
/// While an order is in force, an answer reading "Lifted now, try again" is a
/// claim no press can make true, and the operator believes it.
///
/// An answer claims a lift when it says something was lifted or is being
/// lifted ("lifted", "lifting"), or when it starts with "lift" or "lifts", as
/// a button that would do the lift does. An answer that only names a lift to
/// come, such as "Refuse it until I lift the order", claims nothing.
#[must_use]
pub fn claims_a_lift(answer: &str) -> bool {
    let mut words = answer
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let says =
        |word: &str, forms: &[&str]| forms.iter().any(|form| word.eq_ignore_ascii_case(form));
    let Some(first) = words.next() else {
        return false;
    };
    says(first, &["lift", "lifts", "lifted", "lifting"])
        || words.any(|word| says(word, &["lifted", "lifting"]))
}

/// When an order ends, as it is asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrderEnd {
    /// The end of the next Night Watch window, in the Hive's time zone. On a
    /// Hive whose night ends at 07:00 New York time, that is the next 07:00
    /// there. The default when the operator names no end.
    NextMorning,
    /// A moment, in unix seconds.
    At { at: i64 },
    /// Until the operator lifts it.
    UntilLifted,
}

/// The two wordings an order card shows (ADR 0354).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OrderOnCard {
    /// What the operator typed, when the agent passed it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// The order exactly as a press saves it.
    pub saved: String,
}

/// How an order came to be recorded.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderSource {
    /// The operator recorded it on the board.
    Board,
    /// The operator pressed the card an agent filed for it.
    Card,
}

impl OrderSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Board => "board",
            Self::Card => "card",
        }
    }
}

impl FromStr for OrderSource {
    type Err = OrderError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "board" => Ok(Self::Board),
            "card" => Ok(Self::Card),
            _ => Err(OrderError::Unreadable),
        }
    }
}

/// What Swarm itself holds an order to, beyond Queen reading its words
/// (ADR 0250). Most orders have no kind: only Queen reads them.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderKind {
    /// No spare worker is woken while the order is in force, by Queen or by
    /// work being assigned to it. Main workers are not held.
    NoSpareWorkers,
}

impl OrderKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoSpareWorkers => "no_spare_workers",
        }
    }

    /// What the order makes Swarm do, as its card and Queen's review say it.
    #[must_use]
    pub const fn effect(self) -> &'static str {
        match self {
            Self::NoSpareWorkers => {
                "While it is in force, Swarm wakes no spare worker, whether Queen starts it or work is assigned to it. Main workers still run."
            }
        }
    }
}

impl FromStr for OrderKind {
    type Err = OrderError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "no_spare_workers" => Ok(Self::NoSpareWorkers),
            _ => Err(OrderError::Unreadable),
        }
    }
}

/// One recorded order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OperatorOrder {
    pub id: OperatorOrderId,
    /// The operator's words, as recorded.
    pub words: String,
    /// What Swarm itself holds the order to, if anything (ADR 0250).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<OrderKind>,
    pub recorded_at: i64,
    /// `None` is "until the operator lifts it".
    pub ends_at: Option<i64>,
    pub source: OrderSource,
    /// The card whose press recorded it, for a card order.
    pub decision_id: Option<DecisionRequestId>,
    pub lifted_at: Option<i64>,
}

impl OperatorOrder {
    /// Whether the order binds at `now`: recorded, not lifted, and not past
    /// its end.
    #[must_use]
    pub fn in_force(&self, now: i64) -> bool {
        self.lifted_at.is_none() && self.ends_at.is_none_or(|end| now < end)
    }

    /// When it stopped binding, if it has.
    #[must_use]
    pub fn ended_at(&self, now: i64) -> Option<i64> {
        match (self.lifted_at, self.ends_at) {
            (Some(lifted), Some(end)) => Some(lifted.min(end)),
            (Some(lifted), None) => Some(lifted),
            (None, Some(end)) if end <= now => Some(end),
            (None, _) => None,
        }
    }
}

/// Why an order was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OrderError {
    Empty,
    TooLong,
    /// The operator's own words, shown beside the order, are too long.
    SaidTooLong,
    /// A control character, such as a line break. An order is pasted into
    /// Queen's terminal, so it is one line of plain text.
    ControlCharacter,
    /// A dated end that is not ahead of now.
    EndPassed,
    /// A dated end more than [`MAX_ORDER_SECONDS`] ahead.
    EndTooFar,
    /// No end was named and the Hive has no Night Watch hours to end it at.
    NoMorning,
    TooManyInForce,
    TooManyPendingCards,
    NotFound,
    /// Lifting an order that no longer binds.
    NotInForce,
    /// A stored value Swarm cannot read.
    Unreadable,
}

impl OrderError {
    /// The refusal, saying what works instead.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Empty => "An order says what the operator ordered.".to_owned(),
            Self::TooLong => format!("An order is at most {MAX_ORDER_CHARS} characters."),
            Self::SaidTooLong => format!(
                "The operator's own words are at most {MAX_ORDER_SAID_CHARS} characters. Quote the part that gave the order."
            ),
            Self::ControlCharacter => {
                "An order is one line of plain text: no line breaks or control characters."
                    .to_owned()
            }
            Self::EndPassed => "That end has already passed. Name an end still ahead.".to_owned(),
            Self::EndTooFar => {
                "That end is more than a year ahead. Record it until lifted instead.".to_owned()
            }
            Self::NoMorning => "This Hive has no Night Watch hours, so an order cannot end \"next morning\" here. Name its end, or record it until lifted.".to_owned(),
            Self::TooManyInForce => format!(
                "{MAX_ORDERS_IN_FORCE} orders are in force already. The operator lifts one before another is recorded."
            ),
            Self::TooManyPendingCards => format!(
                "You have {MAX_PENDING_ORDER_CARDS} order cards waiting for the operator. Wait for an answer before filing another."
            ),
            Self::NotFound => "No order has that id.".to_owned(),
            Self::NotInForce => "That order is no longer in force.".to_owned(),
            Self::Unreadable => "A stored order could not be read.".to_owned(),
        }
    }
}

impl fmt::Display for OrderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl std::error::Error for OrderError {}

/// The order's words as they are recorded: trimmed, one line, within bounds.
///
/// # Errors
/// Refuses empty words, more than [`MAX_ORDER_CHARS`] characters, or any
/// control character.
pub fn order_words(raw: &str) -> Result<String, OrderError> {
    let words = raw.trim();
    if words.is_empty() {
        return Err(OrderError::Empty);
    }
    if words.chars().any(char::is_control) {
        return Err(OrderError::ControlCharacter);
    }
    if words.chars().count() > MAX_ORDER_CHARS {
        return Err(OrderError::TooLong);
    }
    Ok(words.to_owned())
}

/// What the operator said, as their order card shows it beside the wording to
/// be saved (ADR 0354). It is only shown, never pasted into a terminal, so it
/// keeps its line breaks.
///
/// # Errors
/// Refuses empty words and more than [`MAX_ORDER_SAID_CHARS`] characters.
pub fn order_said(raw: &str) -> Result<String, OrderError> {
    let said: String = raw
        .trim()
        .chars()
        .filter(|character| *character == '\n' || !character.is_control())
        .collect();
    if said.is_empty() {
        return Err(OrderError::Empty);
    }
    if said.chars().count() > MAX_ORDER_SAID_CHARS {
        return Err(OrderError::SaidTooLong);
    }
    Ok(said)
}

/// When an order asked for at `now` ends: `None` until it is lifted.
/// `next_morning` is the clock adapter's answer for this Hive, if it has
/// Night Watch hours.
///
/// # Errors
/// Refuses "next morning" with no Night Watch hours, and a dated end that is
/// not ahead of `now` or more than [`MAX_ORDER_SECONDS`] ahead.
pub fn order_end(
    end: OrderEnd,
    now: i64,
    next_morning: Option<i64>,
) -> Result<Option<i64>, OrderError> {
    match end {
        OrderEnd::NextMorning => next_morning.map(Some).ok_or(OrderError::NoMorning),
        OrderEnd::At { at } if at <= now => Err(OrderError::EndPassed),
        OrderEnd::At { at } if at - now > MAX_ORDER_SECONDS => Err(OrderError::EndTooFar),
        OrderEnd::At { at } => Ok(Some(at)),
        OrderEnd::UntilLifted => Ok(None),
    }
}

/// When an order recorded by the operator's press at `now` ends.
///
/// The card was filed earlier. "Next morning" is the morning after the
/// press, so an order filed in the evening and pressed after midnight still
/// lasts the night. A dated end that passed while the card waited is
/// recorded as it was asked: the order is on the record, already ended.
///
/// # Errors
/// Refuses "next morning" with no Night Watch hours.
pub fn order_end_at_press(
    end: OrderEnd,
    next_morning: Option<i64>,
) -> Result<Option<i64>, OrderError> {
    match end {
        OrderEnd::NextMorning => next_morning.map(Some).ok_or(OrderError::NoMorning),
        OrderEnd::At { at } => Ok(Some(at)),
        OrderEnd::UntilLifted => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_000_000;
    const MORNING: i64 = NOW + 9 * 3600;

    /// ADR 0288: the three answers cards offered the operator on 2026-12-13
    /// claim a lift, and so does a button that says it lifts. The answers
    /// that waited for the operator's own lift claim nothing, nor does a word
    /// that only contains "lift".
    #[test]
    fn an_answer_that_says_lifted_claims_a_lift() {
        for claim in [
            "I've lifted both, start them",
            "Lifted now, try again",
            "I lifted both on the board",
            "Lift it",
            "LIFTS the order",
            "Lifting the order now",
        ] {
            assert!(claims_a_lift(claim), "{claim}");
        }
        for answer in [
            "Refuse it until I lift the order",
            "No, keep the worker asleep until you lift the order",
            "Start them",
            "",
            "Uplift the page",
            "Liftoff",
            "From each gift automatically",
        ] {
            assert!(!claims_a_lift(answer), "{answer}");
        }
    }

    fn order(ends_at: Option<i64>, lifted_at: Option<i64>) -> OperatorOrder {
        OperatorOrder {
            id: OperatorOrderId::new(),
            words: "Only main workers tonight".to_owned(),
            kind: None,
            recorded_at: NOW,
            ends_at,
            source: OrderSource::Board,
            decision_id: None,
            lifted_at,
        }
    }

    #[test]
    fn an_order_binds_until_its_end_or_its_lift_and_never_after() {
        let tonight = order(Some(MORNING), None);
        assert!(tonight.in_force(NOW));
        assert!(tonight.in_force(MORNING - 1));
        assert!(
            !tonight.in_force(MORNING),
            "it ends at its end, not a second later"
        );
        assert_eq!(tonight.ended_at(MORNING - 1), None);
        assert_eq!(tonight.ended_at(MORNING), Some(MORNING));

        let standing = order(None, None);
        assert!(standing.in_force(NOW + MAX_ORDER_SECONDS * 3));
        assert_eq!(standing.ended_at(NOW + MAX_ORDER_SECONDS * 3), None);

        let lifted = order(None, Some(NOW + 60));
        assert!(!lifted.in_force(NOW + 60));
        assert_eq!(lifted.ended_at(NOW + 120), Some(NOW + 60));

        let lifted_early = order(Some(MORNING), Some(NOW + 60));
        assert!(!lifted_early.in_force(NOW + 120));
        assert_eq!(lifted_early.ended_at(MORNING + 10), Some(NOW + 60));
    }

    #[test]
    fn an_order_is_one_line_of_the_operators_words() {
        assert_eq!(
            order_words("  Only main workers tonight  ").unwrap(),
            "Only main workers tonight"
        );
        assert_eq!(order_words("   "), Err(OrderError::Empty));
        assert_eq!(
            order_words("Only main\nworkers"),
            Err(OrderError::ControlCharacter)
        );
        assert_eq!(
            order_words("No releases\r ship it"),
            Err(OrderError::ControlCharacter)
        );
        assert_eq!(
            order_words(&"é".repeat(MAX_ORDER_CHARS))
                .unwrap()
                .chars()
                .count(),
            MAX_ORDER_CHARS,
            "counted in characters, not bytes"
        );
        assert_eq!(
            order_words(&"a".repeat(MAX_ORDER_CHARS + 1)),
            Err(OrderError::TooLong)
        );
    }

    #[test]
    fn an_order_with_no_end_named_lasts_until_the_next_morning_and_no_longer() {
        assert_eq!(
            order_end(OrderEnd::NextMorning, NOW, Some(MORNING)),
            Ok(Some(MORNING))
        );
        assert_eq!(
            order_end(OrderEnd::NextMorning, NOW, None),
            Err(OrderError::NoMorning),
            "no Night Watch hours means no invented bedtime"
        );
        assert_eq!(order_end(OrderEnd::UntilLifted, NOW, None), Ok(None));
        assert_eq!(
            order_end(OrderEnd::At { at: NOW + 60 }, NOW, None),
            Ok(Some(NOW + 60))
        );
        assert_eq!(
            order_end(OrderEnd::At { at: NOW }, NOW, None),
            Err(OrderError::EndPassed)
        );
        assert_eq!(
            order_end(
                OrderEnd::At {
                    at: NOW + MAX_ORDER_SECONDS + 1
                },
                NOW,
                None
            ),
            Err(OrderError::EndTooFar)
        );
    }

    #[test]
    fn a_pressed_card_records_its_end_as_asked_even_once_it_has_passed() {
        assert_eq!(
            order_end_at_press(OrderEnd::At { at: NOW - 60 }, Some(MORNING)),
            Ok(Some(NOW - 60))
        );
        assert_eq!(
            order_end_at_press(OrderEnd::NextMorning, Some(MORNING)),
            Ok(Some(MORNING))
        );
        assert_eq!(
            order_end_at_press(OrderEnd::NextMorning, None),
            Err(OrderError::NoMorning)
        );
    }

    #[test]
    fn an_order_end_reads_as_the_tool_and_the_board_write_it() {
        let parsed: OrderEnd = serde_json::from_str(r#"{"kind":"next_morning"}"#).unwrap();
        assert_eq!(parsed, OrderEnd::NextMorning);
        let parsed: OrderEnd = serde_json::from_str(r#"{"kind":"at","at":1797000000}"#).unwrap();
        assert_eq!(parsed, OrderEnd::At { at: NOW });
        let parsed: OrderEnd = serde_json::from_str(r#"{"kind":"until_lifted"}"#).unwrap();
        assert_eq!(parsed, OrderEnd::UntilLifted);
    }

    #[test]
    fn an_order_kind_is_read_back_as_written_and_nothing_else_is_one() {
        let kind = OrderKind::NoSpareWorkers;
        assert_eq!(OrderKind::from_str(kind.as_str()), Ok(kind));
        assert_eq!(
            serde_json::to_value(kind).unwrap(),
            serde_json::json!("no_spare_workers")
        );
        assert_eq!(
            OrderKind::from_str("no spare workers"),
            Err(OrderError::Unreadable)
        );
        // An order with no kind says nothing about one, so a reader of an
        // older order sees exactly what it saw before.
        let plain = serde_json::to_value(order(None, None)).unwrap();
        assert!(plain.get("kind").is_none());
    }
}
