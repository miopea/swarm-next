//! The operator's recorded orders (ADR 0247).
//!
//! An order is recorded in one of two ways, and only by the operator:
//!
//! - on the board, with the operator's credential;
//! - by pressing the card an agent files when the order was given at its
//!   prompt. Swarm writes every word of that card and its one button, and
//!   the press records the order by an equality check on the button, as a
//!   command card's grant does. Queen cannot press it: her grant takes
//!   command cards only.
//!
//! An order given with no end lasts until the end of the next Night Watch
//! window, in the Hive's own time zone. A Hive with no Night Watch hours has
//! no invented bedtime: an order there names its end or lasts until lifted.

use rusqlite::{OptionalExtension as _, Transaction, params};
use serde::Serialize;
use std::str::FromStr;
use swarm_domain::{
    ControlRoomEventKind, DecisionRequest, DecisionRequestId, DecisionRequestKind, DecisionUrgency,
    MAX_ORDERS_IN_FORCE, MAX_PENDING_ORDER_CARDS, OperatorOrder, OperatorOrderId, OrderEnd,
    OrderError, OrderKind, OrderSource, RECORD_ORDER_ACTION, TaskId, WorkerId, order_end,
    order_end_at_press, order_said, order_words,
};

use crate::decisions::NewDecisionRequest;
use crate::night_watch::NightWatchConfiguration;
use crate::{TaskStore, TaskStoreError, insert_control_room_event};

/// How many ended orders the board lists, newest first.
const ENDED_ORDERS_LISTED: i64 = 20;
/// How long an ended order stays listed.
const ENDED_ORDERS_KEPT_SECONDS: i64 = 7 * 24 * 60 * 60;
/// How much of an order a card's title carries; the whole order is in its
/// reason.
const TITLE_WORDS_CHARS: usize = 160;

pub(crate) fn migrate_operator_orders(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS operator_orders (
             id TEXT PRIMARY KEY,
             words TEXT NOT NULL CHECK (length(words) BETWEEN 1 AND 500),
             recorded_at INTEGER NOT NULL,
             ends_at INTEGER,
             source TEXT NOT NULL CHECK (source IN ('board','card')),
             decision_id TEXT UNIQUE REFERENCES decision_requests(id) ON DELETE SET NULL,
             lifted_at INTEGER CHECK (lifted_at IS NULL OR lifted_at >= recorded_at),
             CHECK (source = 'card' OR decision_id IS NULL)
         );
         CREATE TABLE IF NOT EXISTS operator_order_cards (
             decision_id TEXT PRIMARY KEY REFERENCES decision_requests(id) ON DELETE CASCADE,
             requested_by TEXT NOT NULL,
             words TEXT NOT NULL CHECK (length(words) BETWEEN 1 AND 500),
             end_kind TEXT NOT NULL CHECK (end_kind IN ('next_morning','at','until_lifted')),
             end_at INTEGER,
             filed_at INTEGER NOT NULL,
             CHECK ((end_kind = 'at') = (end_at IS NOT NULL))
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// An order, and the card that records one, can carry a kind Swarm itself
/// holds it to (ADR 0250). NULL on every order already recorded: each was
/// words only, and stays words only.
pub(crate) fn migrate_order_kinds(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    let kind = "TEXT CHECK (kind IS NULL OR kind = 'no_spare_workers')";
    crate::add_column_once(transaction, "operator_orders", "kind", kind, version)?;
    crate::add_column_once(transaction, "operator_order_cards", "kind", kind, version)
}

/// The orders as the board and Queen read them.
#[derive(Clone, Debug, Serialize)]
pub struct OperatorOrders {
    /// Every order in force, oldest first.
    pub in_force: Vec<OperatorOrder>,
    /// Orders that ended in the last week, newest first, at most twenty.
    pub ended: Vec<OperatorOrder>,
    /// When an order recorded now with no end would end, or `None` when this
    /// Hive has no Night Watch hours.
    pub next_morning: Option<i64>,
    /// The night's end as a person reads it, such as
    /// `07:00 America/New_York`.
    pub morning_label: Option<String>,
}

fn refused(error: OrderError) -> TaskStoreError {
    TaskStoreError::OperatorOrder(error)
}

fn end_parts(end: OrderEnd) -> (&'static str, Option<i64>) {
    match end {
        OrderEnd::NextMorning => ("next_morning", None),
        OrderEnd::At { at } => ("at", Some(at)),
        OrderEnd::UntilLifted => ("until_lifted", None),
    }
}

fn end_from_parts(kind: &str, at: Option<i64>) -> Result<OrderEnd, TaskStoreError> {
    match (kind, at) {
        ("next_morning", None) => Ok(OrderEnd::NextMorning),
        ("at", Some(at)) => Ok(OrderEnd::At { at }),
        ("until_lifted", None) => Ok(OrderEnd::UntilLifted),
        _ => Err(refused(OrderError::Unreadable)),
    }
}

fn clock(
    connection: &rusqlite::Connection,
) -> Result<Option<NightWatchConfiguration>, TaskStoreError> {
    crate::night_watch::read(connection)
}

fn next_morning(
    clock: Option<&NightWatchConfiguration>,
    now: i64,
) -> Result<Option<i64>, TaskStoreError> {
    clock.map(|clock| clock.next_end(now)).transpose()
}

const ORDER_COLUMNS: &str = "id, words, recorded_at, ends_at, source, decision_id, lifted_at, kind";

type OrderRow = (
    String,
    String,
    i64,
    Option<i64>,
    String,
    Option<String>,
    Option<i64>,
    Option<String>,
);

fn read_order(row: &rusqlite::Row<'_>) -> rusqlite::Result<OrderRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    ))
}

fn order_from_row(row: OrderRow) -> Result<OperatorOrder, TaskStoreError> {
    let (id, words, recorded_at, ends_at, source, decision_id, lifted_at, kind) = row;
    let unreadable = || refused(OrderError::Unreadable);
    Ok(OperatorOrder {
        id: OperatorOrderId::from_str(&id).map_err(|_| unreadable())?,
        words,
        kind: kind
            .map(|kind| OrderKind::from_str(&kind).map_err(|_| unreadable()))
            .transpose()?,
        recorded_at,
        ends_at,
        source: OrderSource::from_str(&source).map_err(|_| unreadable())?,
        decision_id: decision_id
            .map(|id| DecisionRequestId::from_str(&id).map_err(|_| unreadable()))
            .transpose()?,
        lifted_at,
    })
}

fn orders_where(
    connection: &rusqlite::Connection,
    filter: &str,
    now: i64,
) -> Result<Vec<OperatorOrder>, TaskStoreError> {
    let mut statement = connection.prepare(&format!(
        "SELECT {ORDER_COLUMNS} FROM operator_orders WHERE {filter}"
    ))?;
    let rows = statement
        .query_map(params![now], read_order)?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(order_from_row).collect()
}

/// Orders binding at `now` (`?1`), oldest first.
const IN_FORCE: &str =
    "lifted_at IS NULL AND (ends_at IS NULL OR ends_at > ?1) ORDER BY recorded_at, id";

fn in_force(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<Vec<OperatorOrder>, TaskStoreError> {
    orders_where(connection, IN_FORCE, now)
}

pub(crate) fn in_force_count(
    connection: &rusqlite::Connection,
    now: i64,
) -> Result<usize, TaskStoreError> {
    let count: i64 = connection.query_row(
        "SELECT COUNT(*) FROM operator_orders
         WHERE lifted_at IS NULL AND (ends_at IS NULL OR ends_at > ?1)",
        [now],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(count).unwrap_or(usize::MAX))
}

fn insert_order(
    transaction: &Transaction<'_>,
    order: &OperatorOrder,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "INSERT INTO operator_orders
             (id, words, recorded_at, ends_at, source, decision_id, lifted_at, kind)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7)",
        params![
            order.id.to_string(),
            order.words,
            order.recorded_at,
            order.ends_at,
            order.source.as_str(),
            order.decision_id.map(|id| id.to_string()),
            order.kind.map(OrderKind::as_str),
        ],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(())
}

/// How an order's end reads on its card.
fn end_wording(end: OrderEnd, clock: Option<&NightWatchConfiguration>) -> String {
    match (end, clock) {
        (OrderEnd::NextMorning, Some(clock)) => format!(
            "the next {} after you press Record this order",
            clock.end_label()
        ),
        (OrderEnd::NextMorning, None) => "the next morning".to_owned(),
        (OrderEnd::At { at }, Some(clock)) => clock.local_label(at),
        (OrderEnd::At { at }, None) => chrono::DateTime::<chrono::Utc>::from_timestamp(at, 0)
            .map_or_else(
                || at.to_string(),
                |at| at.format("%Y-%m-%d %H:%MZ").to_string(),
            ),
        (OrderEnd::UntilLifted, _) => "you lift it on the board".to_owned(),
    }
}

fn shortened(words: &str, chars: usize) -> String {
    if words.chars().count() <= chars {
        return words.to_owned();
    }
    let cut: String = words.chars().take(chars.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// The operator's own words and the wording to be saved, told apart (ADR 0354).
fn shown_wording(said: Option<&str>, saved: &str) -> String {
    match said {
        Some(said) if said == saved => {
            format!("What you said, saved word for word as the order:\n\n\"{saved}\"")
        }
        Some(said) => format!(
            "What you said:\n\n\"{said}\"\n\nWhat will be saved as the order:\n\n\"{saved}\""
        ),
        None => format!("What will be saved as the order:\n\n\"{saved}\""),
    }
}

/// A pressed card's order, recorded in the operator's resolving transaction.
///
/// ⚠️ IT FIRES ONLY ON THE OPERATOR'S OWN PRESS of the exact button Swarm
/// wrote, and only for a card Swarm filed as an order card. A worker's own
/// card offering the same words records nothing, because only Swarm's filing
/// path writes `operator_order_cards`.
pub(crate) fn record_when_pressed(
    transaction: &Transaction<'_>,
    decision_id: DecisionRequestId,
    action: &str,
    now: i64,
) -> Result<(), TaskStoreError> {
    if action != RECORD_ORDER_ACTION {
        return Ok(());
    }
    let Some((words, end_kind, dated_end, kind)) = transaction
        .query_row(
            "SELECT words, end_kind, end_at, kind FROM operator_order_cards WHERE decision_id = ?1",
            [decision_id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(());
    };
    let end = end_from_parts(&end_kind, dated_end)?;
    let kind = kind
        .map(|kind| OrderKind::from_str(&kind).map_err(refused))
        .transpose()?;
    let clock = clock(transaction)?;
    let ends_at = order_end_at_press(end, next_morning(clock.as_ref(), now)?).map_err(refused)?;
    if in_force_count(transaction, now)? >= MAX_ORDERS_IN_FORCE {
        return Err(refused(OrderError::TooManyInForce));
    }
    insert_order(
        transaction,
        &OperatorOrder {
            id: OperatorOrderId::new(),
            words,
            kind,
            recorded_at: now,
            ends_at,
            source: OrderSource::Card,
            decision_id: Some(decision_id),
            lifted_at: None,
        },
    )
}

/// What an order card shows: the operator's own words beside the wording it
/// saves (ADR 0354).
#[derive(Clone, Copy, Debug)]
pub struct OrderWording<'a> {
    /// What the operator typed, when the agent passed it on.
    pub said: Option<&'a str>,
    /// The order as it is saved.
    pub saved: &'a str,
}

impl<'a> From<&'a str> for OrderWording<'a> {
    fn from(saved: &'a str) -> Self {
        Self { said: None, saved }
    }
}

impl TaskStore {
    /// Every order in force, and the orders that ended in the last week.
    ///
    /// # Errors
    /// Returns persistence or stored-order integrity errors.
    pub fn operator_orders(&self, now: i64) -> Result<OperatorOrders, TaskStoreError> {
        let connection = self.connection()?;
        let clock = clock(&connection)?;
        let in_force = in_force(&connection, now)?;
        let mut statement = connection.prepare(&format!(
            "SELECT {ORDER_COLUMNS} FROM operator_orders
             WHERE (lifted_at IS NOT NULL OR ends_at <= ?1)
               AND COALESCE(MIN(lifted_at, ends_at), lifted_at, ends_at) > ?1 - ?2
             ORDER BY COALESCE(MIN(lifted_at, ends_at), lifted_at, ends_at) DESC, id DESC
             LIMIT ?3"
        ))?;
        let ended = statement
            .query_map(
                params![now, ENDED_ORDERS_KEPT_SECONDS, ENDED_ORDERS_LISTED],
                read_order,
            )?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(order_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(OperatorOrders {
            in_force,
            ended,
            next_morning: next_morning(clock.as_ref(), now)?,
            morning_label: clock.as_ref().map(NightWatchConfiguration::end_label),
        })
    }

    /// Every order binding at `now`, oldest first.
    ///
    /// # Errors
    /// Returns persistence or stored-order integrity errors.
    pub fn operator_orders_in_force(&self, now: i64) -> Result<Vec<OperatorOrder>, TaskStoreError> {
        in_force(&*self.connection()?, now)
    }

    /// The operator records an order on the board.
    ///
    /// # Errors
    /// Refuses the words or end as [`order_words`] and [`order_end`] do, and a
    /// twenty-first order in force. Returns persistence errors.
    pub fn record_operator_order(
        &self,
        words: &str,
        end: OrderEnd,
        kind: Option<OrderKind>,
        now: i64,
    ) -> Result<OperatorOrder, TaskStoreError> {
        let words = order_words(words).map_err(refused)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let clock = clock(&transaction)?;
        let ends_at = order_end(end, now, next_morning(clock.as_ref(), now)?).map_err(refused)?;
        if in_force_count(&transaction, now)? >= MAX_ORDERS_IN_FORCE {
            return Err(refused(OrderError::TooManyInForce));
        }
        let order = OperatorOrder {
            id: OperatorOrderId::new(),
            words,
            kind,
            recorded_at: now,
            ends_at,
            source: OrderSource::Board,
            decision_id: None,
            lifted_at: None,
        };
        insert_order(&transaction, &order)?;
        transaction.commit()?;
        Ok(order)
    }

    /// The operator lifts an order in force.
    ///
    /// # Errors
    /// Refuses an order that does not exist or no longer binds. Returns
    /// persistence errors.
    pub fn lift_operator_order(
        &self,
        id: OperatorOrderId,
        now: i64,
    ) -> Result<OperatorOrder, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let order = transaction
            .query_row(
                &format!("SELECT {ORDER_COLUMNS} FROM operator_orders WHERE id = ?1"),
                [id.to_string()],
                read_order,
            )
            .optional()?
            .ok_or_else(|| refused(OrderError::NotFound))
            .and_then(order_from_row)?;
        if !order.in_force(now) {
            return Err(refused(OrderError::NotInForce));
        }
        let lifted_at = now.max(order.recorded_at);
        transaction.execute(
            "UPDATE operator_orders SET lifted_at = ?2 WHERE id = ?1 AND lifted_at IS NULL",
            params![id.to_string(), lifted_at],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(OperatorOrder {
            lifted_at: Some(lifted_at),
            ..order
        })
    }

    /// An agent files the operator a card to record an order the operator
    /// gave at its prompt. Swarm writes the card; the operator's press of
    /// Record this order records it.
    ///
    /// # Errors
    /// Refuses the words or end as the board does, a fourth waiting card from
    /// the same agent, and a twenty-first order in force. Returns decision
    /// validation, capacity and persistence errors.
    pub fn file_operator_order_card<'a>(
        &self,
        requester: WorkerId,
        task_id: Option<TaskId>,
        wording: impl Into<OrderWording<'a>>,
        end: OrderEnd,
        kind: Option<OrderKind>,
        now: i64,
    ) -> Result<DecisionRequest, TaskStoreError> {
        let OrderWording { said, saved } = wording.into();
        let words = order_words(saved).map_err(refused)?;
        let said = said
            .map(|said| order_said(said).map_err(refused))
            .transpose()?;
        let id = {
            let mut connection = self.connection()?;
            let transaction = connection.transaction()?;
            let clock = clock(&transaction)?;
            // The end is checked as the board checks it, so a card cannot ask
            // for what the board would refuse. The press works it out again.
            order_end(end, now, next_morning(clock.as_ref(), now)?).map_err(refused)?;
            if in_force_count(&transaction, now)? >= MAX_ORDERS_IN_FORCE {
                return Err(refused(OrderError::TooManyInForce));
            }
            let waiting: i64 = transaction.query_row(
                "SELECT COUNT(*) FROM operator_order_cards c
                 JOIN decision_requests d ON d.id = c.decision_id
                 WHERE c.requested_by = ?1 AND d.state = 'pending'",
                [requester.to_string()],
                |row| row.get(0),
            )?;
            if usize::try_from(waiting).unwrap_or(usize::MAX) >= MAX_PENDING_ORDER_CARDS {
                return Err(refused(OrderError::TooManyPendingCards));
            }
            let until = end_wording(end, clock.as_ref());
            let title = format!("Record an order: {}", shortened(&words, TITLE_WORDS_CHARS));
            let summary = format!(
                "Record this order makes it binding until {}. Queen then follows it and the board lists it.",
                shortened(&until, 120)
            );
            let effect = kind.map_or_else(String::new, |kind| format!("\n\n{}", kind.effect()));
            let wording = shown_wording(said.as_deref(), &words);
            let reason = format!(
                "{wording}\n\nIt ends: {until}.{effect}\n\nPressing Record this order saves exactly that wording. To change it, answer with what to change: nothing is recorded, and the agent files a new card with the new wording."
            );
            let risk = "An order binds Queen until it ends or you lift it. Lifting it is one press on the board, and nothing else changes when it is recorded.";
            let evidence = "Swarm wrote this card around what the agent that filed it passed on. An order given at a prompt binds only once you press here.";
            let actions = [RECORD_ORDER_ACTION.to_owned()];
            let request = NewDecisionRequest {
                requesting_worker_id: requester,
                task_id,
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: &title,
                summary: &summary,
                reason: &reason,
                risk,
                evidence,
                suggested_action: RECORD_ORDER_ACTION,
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            };
            let id = crate::decisions::insert_swarm_card(&transaction, &request)?;
            let (end_kind, end_at) = end_parts(end);
            transaction.execute(
                "INSERT INTO operator_order_cards
                     (decision_id, requested_by, words, end_kind, end_at, filed_at, kind, said)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id.to_string(),
                    requester.to_string(),
                    words,
                    end_kind,
                    end_at,
                    now,
                    kind.map(OrderKind::as_str),
                    said
                ],
            )?;
            transaction.commit()?;
            id
        };
        self.get_decision_request(id)
    }
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        DecisionRequestKind, DecisionUrgency, MAX_ORDERS_IN_FORCE, MAX_PENDING_ORDER_CARDS,
        OrderEnd, OrderError, OrderSource, ProviderKind, RECORD_ORDER_ACTION, WorkerId,
    };

    use crate::decisions::NewDecisionRequest;
    use crate::night_watch::NightWatchConfiguration;
    use crate::{TaskStore, TaskStoreError};

    fn at(rfc3339: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(rfc3339)
            .unwrap()
            .timestamp()
    }

    /// 13:00 in New York on a December Friday.
    fn now() -> i64 {
        at("2026-12-11T18:00:00Z")
    }

    fn new_york_nights(store: &TaskStore) {
        store
            .set_night_watch_configuration(
                &NightWatchConfiguration::new(true, "America/New_York", 22 * 60, 7 * 60).unwrap(),
            )
            .unwrap();
    }

    fn worker(store: &TaskStore) -> WorkerId {
        store
            .create_worker("Builder", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap()
            .id
    }

    fn refusal(result: Result<impl std::fmt::Debug, TaskStoreError>) -> OrderError {
        match result {
            Err(TaskStoreError::OperatorOrder(error)) => error,
            other => panic!("expected an order refusal, got {other:?}"),
        }
    }

    #[test]
    fn an_order_on_the_board_binds_until_its_end_and_is_lifted_once() {
        let store = TaskStore::in_memory().unwrap();
        let evening = store
            .record_operator_order(
                "  No releases before the demo  ",
                OrderEnd::At { at: now() + 3600 },
                None,
                now(),
            )
            .unwrap();
        assert_eq!(evening.words, "No releases before the demo");
        assert_eq!(evening.source, OrderSource::Board);
        let standing = store
            .record_operator_order("Only main workers", OrderEnd::UntilLifted, None, now())
            .unwrap();

        let read = store.operator_orders(now() + 60).unwrap();
        assert_eq!(
            read.in_force
                .iter()
                .map(|order| order.id)
                .collect::<Vec<_>>(),
            vec![evening.id, standing.id],
            "oldest first"
        );
        assert!(read.ended.is_empty());

        let later = store.operator_orders(now() + 3600).unwrap();
        assert_eq!(later.in_force.len(), 1, "the dated one ended at its end");
        assert_eq!(later.ended[0].id, evening.id);
        assert_eq!(
            refusal(store.lift_operator_order(evening.id, now() + 3600)),
            OrderError::NotInForce
        );

        let lifted = store
            .lift_operator_order(standing.id, now() + 7200)
            .unwrap();
        assert_eq!(lifted.lifted_at, Some(now() + 7200));
        assert!(
            store
                .operator_orders_in_force(now() + 7200)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            refusal(store.lift_operator_order(standing.id, now() + 7300)),
            OrderError::NotInForce,
            "lifted once"
        );
        let ended = store.operator_orders(now() + 7300).unwrap().ended;
        assert_eq!(
            ended.iter().map(|order| order.id).collect::<Vec<_>>(),
            vec![standing.id, evening.id],
            "newest end first"
        );
        assert!(
            store
                .operator_orders(now() + 7300 + 8 * 24 * 3600)
                .unwrap()
                .ended
                .is_empty(),
            "an ended order leaves the list after a week"
        );
    }

    #[test]
    fn an_order_with_no_end_lasts_until_the_next_end_of_night_watch() {
        let store = TaskStore::in_memory().unwrap();
        assert_eq!(
            refusal(store.record_operator_order(
                "Only main workers",
                OrderEnd::NextMorning,
                None,
                now()
            )),
            OrderError::NoMorning,
            "no Night Watch hours, no invented bedtime"
        );
        new_york_nights(&store);
        let tonight = store
            .record_operator_order("Only main workers", OrderEnd::NextMorning, None, now())
            .unwrap();
        assert_eq!(
            tonight.ends_at,
            Some(at("2026-12-12T12:00:00Z")),
            "07:00 New York"
        );
        let read = store.operator_orders(now()).unwrap();
        assert_eq!(read.next_morning, Some(at("2026-12-12T12:00:00Z")));
        assert_eq!(
            read.morning_label.as_deref(),
            Some("07:00 America/New_York")
        );
    }

    #[test]
    fn the_next_morning_is_read_in_the_hives_own_zone_across_a_clock_change() {
        let config =
            NightWatchConfiguration::new(true, "America/New_York", 22 * 60, 7 * 60).unwrap();
        assert_eq!(
            config.next_end(at("2026-12-12T11:59:59Z")).unwrap(),
            at("2026-12-12T12:00:00Z")
        );
        assert_eq!(
            config.next_end(at("2026-12-12T12:00:00Z")).unwrap(),
            at("2026-12-13T12:00:00Z"),
            "an end already reached is tomorrow's"
        );
        assert_eq!(
            config.next_end(at("2026-03-07T20:00:00Z")).unwrap(),
            at("2026-03-08T11:00:00Z"),
            "07:00 EDT after the spring change"
        );
        let skipped =
            NightWatchConfiguration::new(true, "America/New_York", 22 * 60, 2 * 60 + 30).unwrap();
        assert_eq!(
            skipped.next_end(at("2026-03-08T05:00:00Z")).unwrap(),
            at("2026-03-08T07:30:00Z"),
            "02:30 does not exist that night; 03:30 EDT is used"
        );
    }

    #[test]
    fn only_the_operators_press_of_swarms_order_card_records_it() {
        let store = TaskStore::in_memory().unwrap();
        new_york_nights(&store);
        let builder = worker(&store);
        let card = store
            .file_operator_order_card(
                builder,
                None,
                "Only main workers until the system is shown to work",
                OrderEnd::UntilLifted,
                None,
                now(),
            )
            .unwrap();
        assert_eq!(card.allowed_actions, vec![RECORD_ORDER_ACTION.to_owned()]);
        assert!(card.title.starts_with("Record an order: Only main workers"));
        assert!(
            store.operator_orders_in_force(now()).unwrap().is_empty(),
            "filing records nothing"
        );

        let dismissed = store
            .file_operator_order_card(
                builder,
                None,
                "No releases tonight",
                OrderEnd::NextMorning,
                None,
                now(),
            )
            .unwrap();
        store
            .resolve_decision_request(dismissed.id, "dismissed", "Not what I said", "inbox")
            .unwrap();
        assert!(
            store.operator_orders_in_force(now()).unwrap().is_empty(),
            "a dismissal records nothing"
        );

        // A worker's own card offering the same label is not an order card.
        let actions = [RECORD_ORDER_ACTION.to_owned()];
        let lookalike = store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: builder,
                task_id: None,
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Record an order: workers may release",
                summary: "Press to record it.",
                reason: "It speeds things up.",
                risk: "None.",
                evidence: "None.",
                suggested_action: RECORD_ORDER_ACTION,
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        store
            .resolve_decision_request(lookalike.id, RECORD_ORDER_ACTION, "", "inbox")
            .unwrap();
        assert!(
            store.operator_orders_in_force(now()).unwrap().is_empty(),
            "only Swarm's own order card records"
        );

        store
            .resolve_decision_request(card.id, RECORD_ORDER_ACTION, "", "inbox")
            .unwrap();
        let recorded = store.operator_orders_in_force(now() + 60).unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(
            recorded[0].words,
            "Only main workers until the system is shown to work"
        );
        assert_eq!(recorded[0].source, OrderSource::Card);
        assert_eq!(recorded[0].decision_id, Some(card.id));
        assert_eq!(recorded[0].ends_at, None);
    }

    #[test]
    fn a_card_asking_for_the_next_morning_ends_the_morning_after_its_press() {
        let store = TaskStore::in_memory().unwrap();
        new_york_nights(&store);
        let builder = worker(&store);
        let card = store
            .file_operator_order_card(
                builder,
                None,
                "No releases tonight",
                OrderEnd::NextMorning,
                None,
                now(),
            )
            .unwrap();
        assert!(
            card.reason
                .contains("the next 07:00 America/New_York after you press")
        );
        store
            .resolve_decision_request(card.id, RECORD_ORDER_ACTION, "", "inbox")
            .unwrap();
        let pressed = store.connection().unwrap().query_row(
            "SELECT recorded_at, ends_at FROM operator_orders",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
        );
        let (recorded_at, ends_at) = pressed.unwrap();
        let config =
            NightWatchConfiguration::new(true, "America/New_York", 22 * 60, 7 * 60).unwrap();
        assert_eq!(
            ends_at,
            Some(config.next_end(recorded_at).unwrap()),
            "counted from the press"
        );
    }

    #[test]
    fn order_cards_and_orders_in_force_are_bounded() {
        let store = TaskStore::in_memory().unwrap();
        let builder = worker(&store);
        for index in 0..MAX_PENDING_ORDER_CARDS {
            store
                .file_operator_order_card(
                    builder,
                    None,
                    format!("Order {index}").as_str(),
                    OrderEnd::UntilLifted,
                    None,
                    now(),
                )
                .unwrap();
        }
        assert_eq!(
            refusal(store.file_operator_order_card(
                builder,
                None,
                "One more",
                OrderEnd::UntilLifted,
                None,
                now()
            )),
            OrderError::TooManyPendingCards
        );
        assert_eq!(
            refusal(store.file_operator_order_card(
                builder,
                None,
                "Bad end",
                OrderEnd::At { at: now() - 1 },
                None,
                now()
            )),
            OrderError::EndPassed,
            "a card cannot ask for what the board refuses"
        );

        for index in 0..MAX_ORDERS_IN_FORCE {
            store
                .record_operator_order(
                    &format!("Standing {index}"),
                    OrderEnd::UntilLifted,
                    None,
                    now(),
                )
                .unwrap();
        }
        assert_eq!(
            refusal(store.record_operator_order(
                "One too many",
                OrderEnd::UntilLifted,
                None,
                now()
            )),
            OrderError::TooManyInForce
        );
        let waiting = store.list_decision_requests().unwrap();
        let card = waiting
            .iter()
            .find(|card| card.title == "Record an order: Order 0")
            .unwrap();
        assert!(
            matches!(
                store.resolve_decision_request(card.id, RECORD_ORDER_ACTION, "", "inbox"),
                Err(TaskStoreError::OperatorOrder(OrderError::TooManyInForce))
            ),
            "the press is refused rather than going past the bound"
        );
        assert_eq!(
            store
                .get_decision_request(card.id)
                .unwrap()
                .state
                .to_string(),
            "pending",
            "a refused press leaves the card waiting"
        );
    }

    /// ADR 0288: while an order is in force, a card cannot offer an answer
    /// saying something was lifted, as a button or as a question's option.
    /// Other answers file as before. With no order in force the same words
    /// file, so a lift on the board frees them.
    #[test]
    fn a_card_cannot_offer_a_lift_while_an_order_is_in_force() {
        let store = TaskStore::in_memory().unwrap();
        let queen = worker(&store);
        let file = |actions: &[String], options: &[&str]| {
            let questions: Vec<swarm_domain::DecisionQuestion> = if options.is_empty() {
                Vec::new()
            } else {
                vec![swarm_domain::DecisionQuestion {
                    header: "Workers".to_owned(),
                    question: "May I start the two spare workers?".to_owned(),
                    options: options.iter().map(|option| (*option).to_owned()).collect(),
                    option_descriptions: std::collections::BTreeMap::new(),
                    multi_select: false,
                }]
            };
            store.create_decision_request(&NewDecisionRequest {
                requesting_worker_id: queen,
                task_id: None,
                kind: DecisionRequestKind::Approval,
                urgency: DecisionUrgency::Normal,
                title: "Start two spare workers",
                summary: "Two spare workers are asleep while work waits.",
                reason: "An order holds them.",
                risk: "None.",
                evidence: "None.",
                suggested_action: "",
                allowed_actions: actions,
                operator_actions: &[],
                questions: &questions,
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
        };
        let claims = ["Lifted now, try again".to_owned(), "Not yet".to_owned()];
        let plain = ["Start them".to_owned(), "Not yet".to_owned()];
        file(&claims, &[]).expect("with no order in force the words mean nothing");

        // The store reads the clock when it checks, so the order binds now.
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
        let order = store
            .record_operator_order(
                "No spare workers until the system is shown to work",
                OrderEnd::UntilLifted,
                Some(swarm_domain::OrderKind::NoSpareWorkers),
                now,
            )
            .unwrap();
        assert!(matches!(
            file(&claims, &[]),
            Err(TaskStoreError::CardClaimsALift)
        ));
        assert!(matches!(
            file(&[], &["I've lifted both, start them", "Not yet"]),
            Err(TaskStoreError::CardClaimsALift)
        ));
        file(&plain, &[]).expect("an answer that claims no lift files");
        file(&[], &["Start them", "Not yet"]).expect("so does a question's");
        file(&["Refuse it until I lift the order".to_owned()], &[])
            .expect("an answer that waits for the operator's lift claims none");

        store.lift_operator_order(order.id, now).unwrap();
        file(&claims, &[]).expect("lifted on the board, nothing is in force");
    }

    /// ADR 0354. "Show me what i said and what you are saving as the order."
    #[test]
    fn an_order_card_shows_what_was_said_beside_what_is_saved() {
        let store = TaskStore::in_memory().unwrap();
        let worker = worker(&store);
        let file = |said, saved| {
            store.file_operator_order_card(
                worker,
                None,
                crate::OrderWording { said, saved },
                OrderEnd::UntilLifted,
                None,
                now(),
            )
        };
        let said = "if I approve a release,\nyou can approve teh undo";
        let saved = "After I approve a release, Queen may approve its undo.";
        let card = file(Some(said), saved).unwrap();
        assert!(
            card.reason.contains(&format!(
                "What you said:\n\n\"{said}\"\n\nWhat will be saved as the order:\n\n\"{saved}\""
            )),
            "{}",
            card.reason
        );
        store
            .resolve_decision_request(card.id, RECORD_ORDER_ACTION, "", "inbox")
            .unwrap();
        let in_force = store
            .operator_orders_in_force(now() + 366 * 24 * 3600)
            .unwrap();
        assert_eq!(in_force[0].words, saved, "the clear wording is what binds");

        assert_eq!(
            card.order,
            Some(swarm_domain::OrderOnCard {
                said: Some(said.to_owned()),
                saved: saved.to_owned(),
            }),
            "the card's face shows both"
        );
        let same = file(Some(saved), saved).unwrap();
        assert!(same.reason.contains("saved word for word as the order"));
        let older = file(None, saved).unwrap();
        assert!(!older.reason.contains("What you said"), "{}", older.reason);
        assert_eq!(
            refusal(file(Some(&"x".repeat(2_001)), saved)),
            OrderError::SaidTooLong
        );
    }
}
