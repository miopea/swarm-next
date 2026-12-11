//! How long work may wait on Queen before it is the operator's to see
//! (ADR 0249).
//!
//! The day and the night are the operator's Night Watch hours. This module
//! never reads a zone: a [`QueenClock`] answers whether a moment falls in the
//! night and when the night after it ends.

/// A command card Queen may grant waits this long by day.
pub const CARD_LIMIT_BY_DAY_SECONDS: i64 = 30 * 60;
/// A command card Queen may grant waits this long when it arrives at night.
pub const CARD_LIMIT_AT_NIGHT_SECONDS: i64 = 2 * 60 * 60;
/// A draft or review of hers may stay untouched this long by day.
pub const WORK_LIMIT_BY_DAY_SECONDS: i64 = 2 * 60 * 60;
/// A draft or review still untouched this long after the night ends is late:
/// 08:00 when the night ends at 07:00.
pub const WORK_LIMIT_AFTER_NIGHT_SECONDS: i64 = 60 * 60;

/// What waits on Queen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueenWork {
    /// A command card that names none of the operator's reasons (ADR 0203).
    Card,
    /// A draft to route or a review to judge.
    DraftOrReview,
}

/// The operator's night, as the Hive's clock reads it.
pub trait QueenClock {
    /// Whether `at` falls inside the Night Watch hours. `None` when the clock
    /// cannot read it, which counts as day.
    fn is_night(&self, at: i64) -> Option<bool>;

    /// The first end of the Night Watch hours after `at`. `None` when the
    /// clock cannot read it.
    fn next_night_end(&self, at: i64) -> Option<i64>;
}

/// When work that began waiting on Queen at `since` is past her limit.
///
/// With no clock (no Night Watch hours set), every hour is day.
///
/// - A card: 30 minutes when it arrives by day, 2 hours when it arrives at
///   night.
/// - A draft or review: 2 hours untouched by day. When those 2 hours end at
///   night, or it waits from the night, it is late if still untouched an hour
///   after the night ends.
#[must_use]
pub fn queen_due(work: QueenWork, since: i64, clock: Option<&dyn QueenClock>) -> i64 {
    let night = |at: i64| clock.and_then(|clock| clock.is_night(at)) == Some(true);
    match work {
        QueenWork::Card if night(since) => since + CARD_LIMIT_AT_NIGHT_SECONDS,
        QueenWork::Card => since + CARD_LIMIT_BY_DAY_SECONDS,
        QueenWork::DraftOrReview => {
            let by_day = since + WORK_LIMIT_BY_DAY_SECONDS;
            let waits_into = if night(since) {
                since
            } else if night(by_day) {
                by_day
            } else {
                return by_day;
            };
            clock
                .and_then(|clock| clock.next_night_end(waits_into))
                .map_or(by_day, |end| end + WORK_LIMIT_AFTER_NIGHT_SECONDS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;
    /// Midnight on some day, in a zone where the clock is plain UTC.
    const MIDNIGHT: i64 = 1_797_033_600;

    /// Night from 22:00 to 07:00, in seconds from midnight.
    struct NightWatch;

    impl QueenClock for NightWatch {
        fn is_night(&self, at: i64) -> Option<bool> {
            let hour = at.rem_euclid(24 * HOUR) / HOUR;
            Some(!(7..22).contains(&hour))
        }

        fn next_night_end(&self, at: i64) -> Option<i64> {
            let day = at - at.rem_euclid(24 * HOUR);
            let today = day + 7 * HOUR;
            Some(if today > at { today } else { today + 24 * HOUR })
        }
    }

    fn at(hour: i64, minute: i64) -> i64 {
        MIDNIGHT + hour * HOUR + minute * 60
    }

    #[test]
    fn a_card_waits_half_an_hour_by_day_and_two_hours_at_night() {
        let clock: Option<&dyn QueenClock> = Some(&NightWatch);
        assert_eq!(queen_due(QueenWork::Card, at(14, 0), clock), at(14, 30));
        assert_eq!(
            queen_due(QueenWork::Card, at(21, 50), clock),
            at(22, 20),
            "a card that arrived by day keeps the day's limit"
        );
        assert_eq!(queen_due(QueenWork::Card, at(23, 0), clock), at(25, 0));
        assert_eq!(queen_due(QueenWork::Card, at(6, 59), clock), at(8, 59));
        assert_eq!(queen_due(QueenWork::Card, at(7, 0), clock), at(7, 30));
    }

    #[test]
    fn a_draft_or_review_waits_two_hours_by_day_and_until_eight_from_the_night() {
        let clock: Option<&dyn QueenClock> = Some(&NightWatch);
        let work = QueenWork::DraftOrReview;
        assert_eq!(queen_due(work, at(9, 0), clock), at(11, 0));
        assert_eq!(queen_due(work, at(19, 59), clock), at(21, 59));
        assert_eq!(
            queen_due(work, at(20, 30), clock),
            at(32, 0),
            "two hours that end at night run to 08:00"
        );
        assert_eq!(queen_due(work, at(23, 0), clock), at(32, 0));
        assert_eq!(queen_due(work, at(2, 0), clock), at(8, 0));
        assert_eq!(queen_due(work, at(6, 59), clock), at(8, 0));
        assert_eq!(
            queen_due(work, at(7, 0), clock),
            at(9, 0),
            "the night ends at seven"
        );
    }

    #[test]
    fn with_no_night_watch_hours_every_hour_is_day() {
        assert_eq!(queen_due(QueenWork::Card, at(23, 0), None), at(23, 30));
        assert_eq!(
            queen_due(QueenWork::DraftOrReview, at(23, 0), None),
            at(25, 0)
        );
    }
}
