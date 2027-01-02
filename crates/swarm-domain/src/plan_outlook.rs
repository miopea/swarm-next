//! How fast a plan's limit window is being used, and when that would use it up
//! (ADR 0365).
//!
//! Everything here is about ONE window of ONE account: from its start to its
//! reset. Two accounts, or two weeks, are two [`PlanPeriod`]s and are never
//! joined.
//!
//! Readings are whole percents, and only come while a Claude worker is working.
//! A period keeps one mark for each new high. A lower reading is not a mark:
//! workers' sessions lag each other, and 89, 88, 89 within fifteen seconds is
//! one session behind another, not a point given back and used again.
use serde::Serialize;

const HOUR: i64 = 3_600;
/// A longer silence than this between two marks means nobody saw when the
/// points between them were used.
const GAP_SECONDS: i64 = 15 * 60;
/// A reading older than this says nothing about the pace now.
const FRESH_SECONDS: i64 = HOUR;
/// How far back a period's start may be from its first reading and still count
/// as a reading of nothing used.
const START_COUNTS_SECONDS: i64 = 24 * HOUR;

/// Which of the plan's two limits.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanWindow {
    FiveHour,
    SevenDay,
}

impl PlanWindow {
    /// How long the window runs, from its start to its reset.
    #[must_use]
    pub const fn seconds(self) -> i64 {
        match self {
            Self::FiveHour => 5 * HOUR,
            Self::SevenDay => 7 * 24 * HOUR,
        }
    }

    /// How much of the recent past the pace is taken from. The pace changes
    /// between day and night, so a week is judged by its last few hours.
    const fn lookback(self) -> i64 {
        match self {
            Self::FiveHour => HOUR,
            Self::SevenDay => 5 * HOUR,
        }
    }

    /// The shortest stretch of readings a pace is taken from.
    const fn shortest(self) -> i64 {
        match self {
            Self::FiveHour => 20 * 60,
            Self::SevenDay => HOUR,
        }
    }
}

/// One new high, and how long it was still being read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlanMark {
    pub used_percent: u8,
    pub first_read_at: i64,
    pub last_read_at: i64,
}

/// One account's window, from its start to its reset.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlanPeriod {
    pub window: PlanWindow,
    pub resets_at: i64,
    /// Oldest first, each higher than the one before.
    pub marks: Vec<PlanMark>,
}

/// What one clock hour used.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PlanHour {
    pub starts_at: i64,
    /// Points of the limit, to a tenth.
    pub points: f64,
    /// Some of it was used while nothing was being read, and is spread evenly
    /// over that time.
    pub spread: bool,
}

/// Whether the limit lasts, at the pace of the last few hours.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PlanOutlook {
    /// Used up before it resets.
    RunsOut {
        at: i64,
        points_per_hour: f64,
        over_seconds: i64,
    },
    LastsUntilReset {
        points_per_hour: f64,
        over_seconds: i64,
    },
    /// Nothing is left.
    UsedUp,
    /// Too short a stretch of readings, or too little use in it, to say.
    TooFewReadings,
    /// The newest reading is too old to say anything about now.
    NoRecentReading,
}

/// Tenths of a point as a number, from thousandths.
fn points(thousandths: i64) -> f64 {
    f64::from(i32::try_from((thousandths + 50) / 100).unwrap_or(i32::MAX)) / 10.0
}

impl PlanPeriod {
    /// The marks, opening with the window's own start when the first reading
    /// came soon enough after it: a window starts with nothing used.
    fn steps(&self) -> Vec<PlanMark> {
        let starts_at = self.resets_at - self.window.seconds();
        let mut steps = Vec::with_capacity(self.marks.len() + 1);
        if let Some(first) = self.marks.first()
            && first.used_percent > 0
            && (1..=START_COUNTS_SECONDS).contains(&(first.first_read_at - starts_at))
        {
            steps.push(PlanMark {
                used_percent: 0,
                first_read_at: starts_at,
                last_read_at: starts_at,
            });
        }
        steps.extend(&self.marks);
        steps
    }

    /// Thousandths of a point used from `from` to `to`, and whether any of it
    /// fell in a silence. What was used between two marks is spread evenly over
    /// the time between them.
    fn used_between(steps: &[PlanMark], from: i64, to: i64) -> (i64, bool) {
        let mut used = 0;
        let mut spread = false;
        for pair in steps.windows(2) {
            let (start, end) = (pair[0].last_read_at, pair[1].first_read_at);
            let rise =
                1_000 * (i64::from(pair[1].used_percent) - i64::from(pair[0].used_percent)).max(0);
            if end <= start {
                if (from..to).contains(&end) {
                    used += rise;
                }
                continue;
            }
            let shared = end.min(to) - start.max(from);
            if shared <= 0 {
                continue;
            }
            let share = rise * shared / (end - start);
            used += share;
            spread |= share > 0 && end - start > GAP_SECONDS;
        }
        (used, spread)
    }

    /// When the readings start, or the window itself where that is known.
    #[must_use]
    pub fn recorded_from(&self) -> Option<i64> {
        self.steps().first().map(|mark| mark.first_read_at)
    }

    /// What each clock hour used, oldest first, from the first reading to the
    /// newest. An hour nothing was recorded for is absent, not zero.
    #[must_use]
    pub fn hours(&self) -> Vec<PlanHour> {
        let steps = self.steps();
        let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
            return Vec::new();
        };
        // A window is at most a week long, whatever a reading claims.
        let most = self.window.seconds() / HOUR + 1;
        let end = last.last_read_at.div_euclid(HOUR);
        let start = first.first_read_at.div_euclid(HOUR).max(end - most);
        (start..=end)
            .map(|hour| {
                let starts_at = hour * HOUR;
                let (used, spread) = Self::used_between(&steps, starts_at, starts_at + HOUR);
                PlanHour {
                    starts_at,
                    points: points(used),
                    spread,
                }
            })
            .collect()
    }

    /// Whether the limit lasts until its reset at the recent pace.
    #[must_use]
    pub fn outlook(&self, now: i64) -> PlanOutlook {
        let steps = self.steps();
        let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
            return PlanOutlook::TooFewReadings;
        };
        if last.used_percent >= 100 {
            return PlanOutlook::UsedUp;
        }
        let read_at = last.last_read_at;
        if now - read_at > FRESH_SECONDS {
            return PlanOutlook::NoRecentReading;
        }
        let from = first.first_read_at.max(read_at - self.window.lookback());
        let over_seconds = read_at - from;
        if over_seconds < self.window.shortest() {
            return PlanOutlook::TooFewReadings;
        }
        let (used, _) = Self::used_between(&steps, from, read_at + 1);
        let left = 1_000 * (100 - i64::from(last.used_percent));
        let until_reset = self.resets_at - read_at;
        let lasts = PlanOutlook::LastsUntilReset {
            points_per_hour: points(used * HOUR / over_seconds),
            over_seconds,
        };
        if used < 1_000 {
            // Less than one whole point was seen, so the true use may be a
            // point more. Only say it lasts when that would last too.
            return if left * over_seconds / (used + 1_000) >= until_reset {
                lasts
            } else {
                PlanOutlook::TooFewReadings
            };
        }
        let lasts_for = left * over_seconds / used;
        if lasts_for >= until_reset {
            lasts
        } else {
            PlanOutlook::RunsOut {
                at: read_at + lasts_for,
                points_per_hour: points(used * HOUR / over_seconds),
                over_seconds,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An hour boundary, far enough on that a week fits before it.
    const T: i64 = 500_000 * HOUR;

    fn mark(used_percent: u8, first: i64, last: i64) -> PlanMark {
        PlanMark {
            used_percent,
            first_read_at: first,
            last_read_at: last,
        }
    }

    fn week(resets_at: i64, marks: Vec<PlanMark>) -> PlanPeriod {
        PlanPeriod {
            window: PlanWindow::SevenDay,
            resets_at,
            marks,
        }
    }

    /// Two points an hour, read all the time, from `from` percent at `T`.
    fn steady(from: u8, hours: u8) -> Vec<PlanMark> {
        (0..=hours * 2)
            .map(|step| {
                let at = T + i64::from(step) * 1_800;
                let last = if step == hours * 2 { at } else { at + 1_799 };
                mark(from + step, at, last)
            })
            .collect()
    }

    #[test]
    fn a_steady_pace_gives_each_hour_its_points_and_a_time_it_runs_out() {
        let period = week(T + 100 * HOUR, steady(76, 5));
        let hours = period.hours();
        assert_eq!(hours.len(), 6);
        assert!(hours[1..5].iter().all(|hour| !hour.spread));
        let total: f64 = hours.iter().map(|hour| hour.points).sum();
        assert!((total - 10.0).abs() < 0.3, "{hours:?}");
        // 86% at T+5h, two an hour: the last 14 take seven hours.
        let PlanOutlook::RunsOut {
            at,
            points_per_hour,
            over_seconds,
        } = period.outlook(T + 5 * HOUR)
        else {
            panic!("{:?}", period.outlook(T + 5 * HOUR));
        };
        assert!((at - (T + 12 * HOUR)).abs() < 300, "{at}");
        assert!((points_per_hour - 2.0).abs() < 0.11);
        assert_eq!(over_seconds, 5 * HOUR);
    }

    #[test]
    fn the_same_pace_lasts_when_the_reset_comes_first() {
        let period = week(T + 11 * HOUR, steady(76, 5));
        assert!(matches!(
            period.outlook(T + 5 * HOUR),
            PlanOutlook::LastsUntilReset { .. }
        ));
    }

    #[test]
    fn the_pace_is_the_last_few_hours_and_not_the_whole_week() {
        // Forty points in an hour, a day ago, then two an hour.
        let mut marks = vec![
            mark(10, T - 25 * HOUR, T - 25 * HOUR),
            mark(50, T - 24 * HOUR, T - 1),
        ];
        marks.extend(steady(51, 5));
        let PlanOutlook::RunsOut {
            points_per_hour, ..
        } = week(T + 100 * HOUR, marks).outlook(T + 5 * HOUR)
        else {
            panic!("it runs out");
        };
        assert!((points_per_hour - 2.0).abs() < 0.11, "{points_per_hour}");
    }

    #[test]
    fn what_was_used_in_a_silence_is_spread_over_it_and_says_so() {
        let period = week(
            T + 100 * HOUR,
            vec![
                mark(20, T - HOUR, T),
                mark(26, T + 3 * HOUR, T + 3 * HOUR + 60),
            ],
        );
        let hours = period.hours();
        assert_eq!(hours.len(), 5);
        assert_eq!((hours[0].points, hours[0].spread), (0.0, false));
        for hour in &hours[1..4] {
            assert_eq!((hour.points, hour.spread), (2.0, true));
        }
        assert_eq!((hours[4].points, hours[4].spread), (0.0, false));
    }

    #[test]
    fn a_new_week_starts_from_nothing_used() {
        let starts = T;
        let fresh = |first: i64| {
            week(
                starts + PlanWindow::SevenDay.seconds(),
                vec![mark(4, first, first)],
            )
        };
        let seen_soon = fresh(starts + 2 * HOUR);
        assert_eq!(seen_soon.recorded_from(), Some(starts));
        let total: f64 = seen_soon.hours().iter().map(|hour| hour.points).sum();
        assert!((total - 4.0).abs() < 0.1);
        // First seen two days in: what came before is not known, not spread.
        let seen_late = fresh(starts + 48 * HOUR);
        assert_eq!(seen_late.recorded_from(), Some(starts + 48 * HOUR));
        assert_eq!(seen_late.hours().len(), 1);
        assert!(seen_late.hours()[0].points.abs() < f64::EPSILON);
    }

    #[test]
    fn it_says_when_it_cannot_say() {
        let resets_at = T + 100 * HOUR;
        assert_eq!(
            week(resets_at, Vec::new()).outlook(T),
            PlanOutlook::TooFewReadings
        );
        // Half an hour of readings.
        assert_eq!(
            week(
                resets_at,
                vec![mark(80, T, T + 60), mark(82, T + 1_800, T + 1_800)]
            )
            .outlook(T + 1_800),
            PlanOutlook::TooFewReadings
        );
        // Five hours without a whole point: 1 point might be missing, and at
        // 90% that would not last the hundred hours.
        assert_eq!(
            week(resets_at, vec![mark(90, T - 5 * HOUR, T)]).outlook(T),
            PlanOutlook::TooFewReadings
        );
        // With most of it left, it lasts even so.
        assert!(matches!(
            week(resets_at, vec![mark(10, T - 5 * HOUR, T)]).outlook(T),
            PlanOutlook::LastsUntilReset { .. }
        ));
        assert_eq!(
            week(resets_at, steady(76, 5)).outlook(T + 7 * HOUR),
            PlanOutlook::NoRecentReading
        );
        assert_eq!(
            week(resets_at, vec![mark(100, T, T)]).outlook(T + 9 * HOUR),
            PlanOutlook::UsedUp
        );
    }

    #[test]
    fn the_five_hour_limit_is_judged_by_its_last_hour() {
        let period = PlanPeriod {
            window: PlanWindow::FiveHour,
            resets_at: T + 5 * HOUR,
            marks: vec![
                mark(20, T, T + 1_799),
                mark(30, T + 1_800, T + 3_599),
                mark(40, T + HOUR, T + HOUR),
            ],
        };
        let PlanOutlook::RunsOut {
            at, over_seconds, ..
        } = period.outlook(T + HOUR)
        else {
            panic!("it runs out");
        };
        assert_eq!(over_seconds, HOUR);
        assert!((at - (T + 4 * HOUR)).abs() < 60, "60 points at 20 an hour");
    }
}
