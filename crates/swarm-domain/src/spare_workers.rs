//! When a spare worker may run (ADR 0250).
//!
//! A repository's oldest worker is its main worker, and it always runs. Every
//! later worker of the same repository is spare: the operator chose that on
//! 2026-12-11, over marking each one by hand. A worker alone on its
//! repository is main.
//!
//! A spare worker is woken only when all three hold, as the confirmed scope
//! says:
//!
//! - its repository's queue head is past its limit (ADR 0244);
//! - no order of the kind "no spare workers" is in force;
//! - the plan's weekly window is under the operator's run limit.
//!
//! Above the stand-down limit, a spare worker that holds no Active work is
//! stood down.
//!
//! A reading Swarm cannot trust counts as no reading, and no reading wakes no
//! spare worker. It is the operator's money, so an unknown answer is "no".

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::OperatorOrderId;

/// The weekly usage under which spare workers may be woken, by default.
pub const DEFAULT_RUN_BELOW_PERCENT: u8 = 70;

/// The weekly usage above which resting spare workers are stood down, by
/// default.
pub const DEFAULT_STAND_DOWN_ABOVE_PERCENT: u8 = 85;

/// The oldest reading trusted, in seconds.
///
/// Claude refreshes the reading after each assistant message on any worker,
/// so a Hive with work moving reads it every few minutes. An hour with no
/// reading means nobody is talking, which is no time to start spending.
pub const MAX_READING_AGE_SECONDS: i64 = 60 * 60;

/// How long a repository's queue head waits Ready before a spare worker may
/// be woken for it. The same two hours after which the head is Queen's to
/// move while a worker of its repository sleeps (ADR 0244).
pub const QUEUE_HEAD_LIMIT_SECONDS: i64 = 2 * 60 * 60;

/// What Swarm knows about a spare worker's repository when it is asked to wake
/// that worker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpareWorkerFacts {
    /// The repository's main worker: its oldest.
    pub main_worker: String,
    /// The oldest order in force of the kind "no spare workers", if any.
    pub order: Option<OperatorOrderId>,
    /// When the repository's queue head last became Ready, if its queue has
    /// one.
    pub head_ready_since: Option<i64>,
}

/// Why a spare worker is not woken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpareHold {
    /// The operator's order says no spare workers.
    Order { order: OperatorOrderId },
    /// Its repository's queue head has not waited past its limit, or there
    /// is no head.
    QueueHead { head_ready_since: Option<i64> },
    /// The plan's usage does not allow it.
    Usage(UsageHold),
}

impl SpareHold {
    /// The reason, as a refusal says it after "was not started: ".
    #[must_use]
    pub fn message(&self, facts: &SpareWorkerFacts, now: i64) -> String {
        let main = &facts.main_worker;
        match self {
            Self::Order { .. } => format!(
                "an order from the operator is in force that wakes no spare worker, until it ends or the operator lifts it on the board. {main}, this repository's main worker, still runs"
            ),
            Self::QueueHead {
                head_ready_since: None,
            } => format!(
                "nothing waits in its repository's shared queue, so {main}, the main worker, has it all"
            ),
            Self::QueueHead {
                head_ready_since: Some(since),
            } => format!(
                "its repository's queue head has waited Ready {} minutes, and a spare worker is woken only once the head has waited {} minutes. Until then {main}, the main worker, has it",
                (now - since).max(0) / 60,
                QUEUE_HEAD_LIMIT_SECONDS / 60
            ),
            Self::Usage(hold) => hold.message(now),
        }
    }
}

/// Whether a spare worker may be woken at `now`.
///
/// The operator's order is read first, because it is theirs; then the queue,
/// because without work past its limit there is nothing for a spare worker to
/// do; then usage.
///
/// # Errors
/// Returns the first hold that applies.
pub fn spare_wake(
    facts: &SpareWorkerFacts,
    usage: Option<WeeklyUsage>,
    limits: SpareWorkerLimits,
    now: i64,
) -> Result<(), SpareHold> {
    if let Some(order) = facts.order {
        return Err(SpareHold::Order { order });
    }
    match facts.head_ready_since {
        Some(since) if now - since >= QUEUE_HEAD_LIMIT_SECONDS => {}
        head_ready_since => return Err(SpareHold::QueueHead { head_ready_since }),
    }
    spare_usage(usage, now, limits)
        .map(|_| ())
        .map_err(SpareHold::Usage)
}

/// The operator's two numbers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SpareWorkerLimits {
    /// Spare workers are woken only while weekly usage is under this.
    pub run_below_percent: u8,
    /// Resting spare workers are stood down while weekly usage is above this.
    pub stand_down_above_percent: u8,
}

impl Default for SpareWorkerLimits {
    fn default() -> Self {
        Self {
            run_below_percent: DEFAULT_RUN_BELOW_PERCENT,
            stand_down_above_percent: DEFAULT_STAND_DOWN_ABOVE_PERCENT,
        }
    }
}

/// Why a pair of limits was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpareLimitsError {
    /// A limit outside 1 to 100.
    OutOfRange,
    /// A run limit above the stand-down limit, which would wake a worker only
    /// to stand it down.
    RunAboveStandDown,
}

impl fmt::Display for SpareLimitsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::OutOfRange => "Each limit is a whole percent from 1 to 100.",
            Self::RunAboveStandDown => {
                "The run limit is at most the stand-down limit; otherwise a spare worker would be woken only to be stood down."
            }
        })
    }
}

impl std::error::Error for SpareLimitsError {}

impl SpareWorkerLimits {
    /// The operator's numbers, checked.
    ///
    /// # Errors
    /// Refuses a limit outside 1 to 100, and a run limit above the stand-down
    /// limit.
    pub fn new(
        run_below_percent: u8,
        stand_down_above_percent: u8,
    ) -> Result<Self, SpareLimitsError> {
        if !(1..=100).contains(&run_below_percent) || !(1..=100).contains(&stand_down_above_percent)
        {
            return Err(SpareLimitsError::OutOfRange);
        }
        if run_below_percent > stand_down_above_percent {
            return Err(SpareLimitsError::RunAboveStandDown);
        }
        Ok(Self {
            run_below_percent,
            stand_down_above_percent,
        })
    }
}

/// The plan's weekly window as Swarm last read it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeeklyUsage {
    pub used_percent: u8,
    /// When a worker's status line gave it, unix seconds.
    pub read_at: i64,
    /// When the window resets, unix seconds.
    pub resets_at: i64,
}

/// Why usage holds a spare worker asleep.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsageHold {
    /// No worker's status line has given a weekly reading.
    NoReading,
    /// The newest reading is older than [`MAX_READING_AGE_SECONDS`].
    Stale { read_at: i64 },
    /// The window the reading measured has reset since, so it says nothing
    /// about now.
    Reset { resets_at: i64 },
    /// The window is at or above the run limit.
    AtLimit {
        used_percent: u8,
        run_below_percent: u8,
    },
}

impl UsageHold {
    /// The reason, as a refusal or the board says it.
    #[must_use]
    pub fn message(&self, now: i64) -> String {
        match *self {
            Self::NoReading => {
                "no worker has read the plan's weekly usage yet, and a spare worker is woken only on a reading".to_owned()
            }
            Self::Stale { read_at } => format!(
                "the plan's weekly usage was last read {} minutes ago, and a spare worker is woken only on a reading from the last hour",
                (now - read_at).max(0) / 60
            ),
            Self::Reset { .. } => {
                "the plan's weekly window has reset since it was last read, so its usage is not known yet".to_owned()
            }
            Self::AtLimit {
                used_percent,
                run_below_percent,
            } => format!(
                "the plan's weekly usage is at {used_percent}%, and spare workers are woken only under {run_below_percent}%"
            ),
        }
    }
}

/// Whether usage lets a spare worker be woken at `now`, with the usage it
/// read.
///
/// # Errors
/// Returns the hold: no reading, a stale one, one whose window has reset, or
/// usage at or above the run limit.
pub fn spare_usage(
    reading: Option<WeeklyUsage>,
    now: i64,
    limits: SpareWorkerLimits,
) -> Result<u8, UsageHold> {
    let reading = trusted(reading, now)?;
    if reading.used_percent >= limits.run_below_percent {
        return Err(UsageHold::AtLimit {
            used_percent: reading.used_percent,
            run_below_percent: limits.run_below_percent,
        });
    }
    Ok(reading.used_percent)
}

/// The usage at which resting spare workers are stood down at `now`, or
/// `None` while they may stay.
///
/// Only a trusted reading stands a worker down. An unknown reading wakes
/// nobody, and it stops nobody either: a worker already running finishes on
/// the reading it started under.
#[must_use]
pub fn stand_down_usage(
    reading: Option<WeeklyUsage>,
    now: i64,
    limits: SpareWorkerLimits,
) -> Option<u8> {
    trusted(reading, now)
        .ok()
        .map(|reading| reading.used_percent)
        .filter(|used| *used > limits.stand_down_above_percent)
}

fn trusted(reading: Option<WeeklyUsage>, now: i64) -> Result<WeeklyUsage, UsageHold> {
    let reading = reading.ok_or(UsageHold::NoReading)?;
    if now - reading.read_at > MAX_READING_AGE_SECONDS {
        return Err(UsageHold::Stale {
            read_at: reading.read_at,
        });
    }
    if reading.resets_at <= now {
        return Err(UsageHold::Reset {
            resets_at: reading.resets_at,
        });
    }
    Ok(reading)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_000_000;

    fn read(used_percent: u8, minutes_ago: i64) -> WeeklyUsage {
        WeeklyUsage {
            used_percent,
            read_at: NOW - minutes_ago * 60,
            resets_at: NOW + 3 * 24 * 3600,
        }
    }

    #[test]
    fn a_spare_worker_is_woken_only_under_the_run_limit_on_a_fresh_reading() {
        let limits = SpareWorkerLimits::default();
        assert_eq!(spare_usage(Some(read(69, 5)), NOW, limits), Ok(69));
        assert_eq!(
            spare_usage(Some(read(70, 5)), NOW, limits),
            Err(UsageHold::AtLimit {
                used_percent: 70,
                run_below_percent: 70
            })
        );
        assert_eq!(spare_usage(None, NOW, limits), Err(UsageHold::NoReading));
        assert_eq!(
            spare_usage(Some(read(10, 61)), NOW, limits),
            Err(UsageHold::Stale {
                read_at: NOW - 61 * 60
            })
        );
        let reset = Some(WeeklyUsage {
            used_percent: 10,
            read_at: NOW - 60,
            resets_at: NOW,
        });
        assert_eq!(
            spare_usage(reset, NOW, limits),
            Err(UsageHold::Reset { resets_at: NOW })
        );
    }

    #[test]
    fn resting_spare_workers_stand_down_only_above_the_limit_on_a_trusted_reading() {
        let limits = SpareWorkerLimits::default();
        assert_eq!(stand_down_usage(Some(read(86, 5)), NOW, limits), Some(86));
        assert_eq!(stand_down_usage(Some(read(85, 5)), NOW, limits), None);
        // Unknown stops nobody: it is no reason to spend, and none to stop.
        assert_eq!(stand_down_usage(Some(read(99, 61)), NOW, limits), None);
        assert_eq!(stand_down_usage(None, NOW, limits), None);
    }

    fn facts(order: bool, head_minutes_ago: Option<i64>) -> SpareWorkerFacts {
        SpareWorkerFacts {
            main_worker: "Main".to_owned(),
            order: order.then(OperatorOrderId::new),
            head_ready_since: head_minutes_ago.map(|minutes| NOW - minutes * 60),
        }
    }

    #[test]
    fn a_spare_worker_wakes_only_for_a_late_head_with_no_order_and_usage_under_the_limit() {
        let limits = SpareWorkerLimits::default();
        assert_eq!(
            spare_wake(&facts(false, Some(120)), Some(read(69, 5)), limits, NOW),
            Ok(())
        );
        // The order wins over everything else, whatever usage says.
        let ordered = facts(true, Some(600));
        assert!(matches!(
            spare_wake(&ordered, Some(read(1, 5)), limits, NOW),
            Err(SpareHold::Order { order }) if Some(order) == ordered.order
        ));
        assert_eq!(
            spare_wake(&facts(false, Some(119)), Some(read(10, 5)), limits, NOW),
            Err(SpareHold::QueueHead {
                head_ready_since: Some(NOW - 119 * 60)
            })
        );
        assert_eq!(
            spare_wake(&facts(false, None), Some(read(10, 5)), limits, NOW),
            Err(SpareHold::QueueHead {
                head_ready_since: None
            })
        );
        assert_eq!(
            spare_wake(&facts(false, Some(600)), None, limits, NOW),
            Err(SpareHold::Usage(UsageHold::NoReading))
        );
        assert_eq!(
            spare_wake(&facts(false, Some(600)), Some(read(70, 5)), limits, NOW),
            Err(SpareHold::Usage(UsageHold::AtLimit {
                used_percent: 70,
                run_below_percent: 70
            }))
        );
    }

    #[test]
    fn each_hold_names_the_main_worker_or_the_number_behind_it() {
        let held = facts(false, Some(30));
        let message = SpareHold::QueueHead {
            head_ready_since: held.head_ready_since,
        }
        .message(&held, NOW);
        assert!(message.contains("30 minutes"), "{message}");
        assert!(message.contains("120 minutes"), "{message}");
        assert!(message.contains("Main"), "{message}");
        let ordered = facts(true, None);
        let message = SpareHold::Order {
            order: ordered.order.unwrap(),
        }
        .message(&ordered, NOW);
        assert!(message.contains("lifts it on the board"), "{message}");
        let message = SpareHold::Usage(UsageHold::AtLimit {
            used_percent: 72,
            run_below_percent: 70,
        })
        .message(&held, NOW);
        assert!(
            message.contains("72%") && message.contains("70%"),
            "{message}"
        );
    }

    #[test]
    fn the_operators_limits_are_checked() {
        assert_eq!(
            SpareWorkerLimits::new(60, 90),
            Ok(SpareWorkerLimits {
                run_below_percent: 60,
                stand_down_above_percent: 90
            })
        );
        assert_eq!(
            SpareWorkerLimits::new(90, 60),
            Err(SpareLimitsError::RunAboveStandDown)
        );
        assert_eq!(
            SpareWorkerLimits::new(0, 60),
            Err(SpareLimitsError::OutOfRange)
        );
        assert_eq!(
            SpareWorkerLimits::new(70, 101),
            Err(SpareLimitsError::OutOfRange)
        );
        let custom = SpareWorkerLimits::new(50, 60).unwrap();
        assert!(spare_usage(Some(read(55, 5)), NOW, custom).is_err());
        assert_eq!(stand_down_usage(Some(read(61, 5)), NOW, custom), Some(61));
    }
}
