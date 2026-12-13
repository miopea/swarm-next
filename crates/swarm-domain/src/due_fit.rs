//! Whether the work due in a repository fits what it finishes (ADR 0264).
//!
//! A ranking puts due work in order and cannot make more of it fit. This
//! compares the two: how many tasks are due by a day, and how many the
//! repository has been handing in.
//!
//! The rate counts only days on which Ready work waited from start to end. On
//! any other day the count says how much was asked of the repository, not how
//! much it can do, and a warning made from it would be about nothing.

use std::collections::HashMap;

use crate::{RankedWork, TaskDueDate, TaskId, ready_rank::everyone_waiting};

/// How many whole days back the rate is read.
pub const FINISH_RATE_DAYS: u32 = 7;

const DAY_SECONDS: i64 = 24 * 60 * 60;

/// What a repository handed in on the days that show its limit.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FinishRate {
    /// Tasks handed in on those days.
    pub handed_in: u32,
    /// How many days there were. None means no limit has been seen.
    pub days: u32,
}

impl FinishRate {
    /// How many tasks fit in `seconds` at this rate, whole ones only.
    fn fits(self, seconds: i64) -> u32 {
        let finished = i64::from(self.handed_in).saturating_mul(seconds.max(0))
            / (i64::from(self.days) * DAY_SECONDS);
        u32::try_from(finished).unwrap_or(u32::MAX)
    }
}

/// An open task with a due date, its own or that of work waiting on it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DueWork {
    pub id: TaskId,
    pub due_on: TaskDueDate,
    frees: usize,
    ready_since: Option<i64>,
}

/// More work due by a day than the repository can finish by its end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DueShortage {
    pub due_on: TaskDueDate,
    /// How many tasks are due on that day or before it.
    pub due: u32,
    /// How many of them fit.
    pub fits: u32,
    /// The ones that would be finished last, so the ones that do not.
    pub over: Vec<TaskId>,
}

/// Every open task with a due date, in the order it would be done: by date,
/// then what frees the most, then Ready longest, with work that cannot start
/// yet after the work that can. Finished work lends its date to what it waits
/// for, in Review (ADR 0283) or in a release (ADR 0280), and is itself done.
#[must_use]
pub fn due_work(open: &[RankedWork], waits: &[(TaskId, TaskId)]) -> Vec<DueWork> {
    let by_id: HashMap<TaskId, &RankedWork> = open.iter().map(|work| (work.id, work)).collect();
    let mut waiting_on: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
    for (waiting, needed) in waits {
        waiting_on.entry(*needed).or_default().push(*waiting);
    }
    let mut due: Vec<DueWork> = open
        .iter()
        .filter(|work| work.finished.is_none())
        .filter_map(|work| {
            let waiting = everyone_waiting(work.id, &waiting_on, &by_id);
            let due_on = waiting
                .iter()
                .copied()
                .chain([work])
                .filter_map(|work| work.due_on)
                .min()?;
            Some(DueWork {
                id: work.id,
                due_on,
                frees: waiting.len(),
                ready_since: work.ready.as_ref().map(|entry| entry.since),
            })
        })
        .collect();
    due.sort_by_key(|work| {
        (
            work.due_on,
            std::cmp::Reverse(work.frees),
            work.ready_since.unwrap_or(i64::MAX),
            work.id.to_string(),
        )
    });
    due
}

/// Every day by which more is due than fits, the earliest first. None when all
/// of it fits, or when the repository has shown no limit.
///
/// `due` is one repository's, in the order [`due_work`] gives. `end_of` is the
/// moment a day ends on the operator's clock. Overdue work has until the end
/// of `today`, and keeps its own date: a shortage that took today's date would
/// be a new one every morning.
#[must_use]
pub fn due_shortages(
    due: &[DueWork],
    rate: FinishRate,
    now: i64,
    today: TaskDueDate,
    end_of: impl Fn(TaskDueDate) -> i64,
) -> Vec<DueShortage> {
    let mut short = Vec::new();
    if rate.days == 0 {
        return short;
    }
    for (index, work) in due.iter().enumerate() {
        // Only the last task due on a day has the whole count.
        if due
            .get(index + 1)
            .is_some_and(|next| next.due_on == work.due_on)
        {
            continue;
        }
        let fits = rate.fits(end_of(work.due_on.max(today)).saturating_sub(now));
        let over = due[..=index]
            .iter()
            .skip(usize::try_from(fits).unwrap_or(usize::MAX))
            .map(|work| work.id)
            .collect::<Vec<_>>();
        if !over.is_empty() {
            short.push(DueShortage {
                due_on: work.due_on,
                due: u32::try_from(index + 1).unwrap_or(u32::MAX),
                fits,
                over,
            });
        }
    }
    short
}

/// The day to name: the one with the most work over, the earliest of two alike.
#[must_use]
pub fn worst_shortage(short: &[DueShortage]) -> Option<&DueShortage> {
    short
        .iter()
        .max_by_key(|day| (day.over.len(), std::cmp::Reverse(day.due_on)))
}

#[cfg(test)]
mod tests {
    use super::{DAY_SECONDS, DueWork, FinishRate, due_shortages, due_work, worst_shortage};
    use crate::{FinishedWork, RankedWork, ReadyEntry, TaskDueDate, TaskId, TaskPriority};

    fn day(value: &str) -> TaskDueDate {
        value.parse().unwrap()
    }

    fn work(due: Option<&str>, ready_since: Option<i64>) -> RankedWork {
        RankedWork {
            id: TaskId::new(),
            priority: TaskPriority::Normal,
            due_on: due.map(day),
            check_due_on: None,
            impact: None,
            placing: None,
            ready: ready_since.map(|since| ReadyEntry { since, queue: None }),
            finished: None,
        }
    }

    #[test]
    fn finished_work_lends_its_date_to_what_it_waits_for_and_is_not_due_itself() {
        for finished in [
            FinishedWork::InHeldRelease,
            FinishedWork::InReview { since: 0 },
        ] {
            let done = RankedWork {
                finished: Some(finished),
                ..work(Some("2026-12-14"), None)
            };
            let fix = work(None, Some(0));
            let due = due_work(&[done.clone(), fix.clone()], &[(done.id, fix.id)]);
            assert_eq!(due.len(), 1);
            assert_eq!((due[0].id, due[0].due_on), (fix.id, day("2026-12-14")));
        }
    }

    /// The end of a December day, counted from midnight on the 12th.
    fn end_of(due: TaskDueDate) -> i64 {
        let date = due.to_string();
        (date[8..].parse::<i64>().unwrap() - 11) * DAY_SECONDS
    }

    fn shortage(
        due: &[DueWork],
        rate: (u32, u32),
        now: i64,
    ) -> Option<(String, u32, u32, Vec<TaskId>)> {
        let rate = FinishRate {
            handed_in: rate.0,
            days: rate.1,
        };
        let short = due_shortages(due, rate, now, day("2026-12-12"), end_of);
        worst_shortage(&short).map(|short| {
            (
                short.due_on.to_string(),
                short.due,
                short.fits,
                short.over.clone(),
            )
        })
    }

    #[test]
    fn work_is_due_with_what_waits_on_it_and_in_the_order_it_would_be_done() {
        let launch = work(Some("2026-12-15"), None);
        let first = work(None, Some(50));
        let second = work(None, Some(90));
        let plain = work(Some("2026-12-15"), Some(10));
        let later = work(Some("2026-12-14"), Some(99));
        let never = work(None, Some(1));
        let open = [&launch, &first, &second, &plain, &later, &never].map(Clone::clone);
        // The launch waits on the second, and the second on the first.
        let waits = [(launch.id, second.id), (second.id, first.id)];

        let due = due_work(&open, &waits);

        assert_eq!(
            due.iter()
                .map(|work| (work.id, work.due_on.to_string()))
                .collect::<Vec<_>>(),
            [
                (later.id, "2026-12-14".to_owned()),
                (first.id, "2026-12-15".to_owned()),
                (second.id, "2026-12-15".to_owned()),
                (plain.id, "2026-12-15".to_owned()),
                (launch.id, "2026-12-15".to_owned()),
            ]
        );
    }

    #[test]
    fn more_work_due_than_fits_names_the_day_and_the_tasks_that_come_last() {
        let open = (0..9)
            .map(|since| work(Some("2026-12-14"), Some(since)))
            .collect::<Vec<_>>();
        let due = due_work(&open, &[]);
        let last = open.iter().skip(6).map(|work| work.id).collect::<Vec<_>>();

        // 14 in 7 days is 2 a day, and 3 days are left.
        assert_eq!(
            shortage(&due, (14, 7), 0),
            Some(("2026-12-14".into(), 9, 6, last))
        );
        // With 3 a day all 9 fit, exactly.
        assert_eq!(shortage(&due, (21, 7), 0), None);
        // An hour later the ninth does not.
        assert_eq!(
            shortage(&due, (21, 7), 3600).map(|short| (short.2, short.3.len())),
            Some((8, 1))
        );
    }

    #[test]
    fn the_day_with_the_most_over_is_named_and_overdue_work_has_until_tonight() {
        let dates = [
            ("2026-12-09", 2), // overdue
            ("2026-12-13", 1),
            ("2026-12-14", 6),
        ];
        let open = dates
            .iter()
            .flat_map(|(date, count)| (0..*count).map(|since| work(Some(date), Some(since))))
            .collect::<Vec<_>>();
        let due = due_work(&open, &[]);
        // One a day: 1 of the overdue two, 1 tomorrow, and 6 on the 14th.
        let found = shortage(&due, (7, 7), 0).unwrap();
        assert_eq!((found.0.as_str(), found.1, found.2), ("2026-12-14", 9, 3));
        let rate = FinishRate {
            handed_in: 7,
            days: 7,
        };
        let every = due_shortages(&due, rate, 0, day("2026-12-12"), end_of);
        assert_eq!(
            every
                .iter()
                .map(|short| (short.due_on.to_string(), short.over.len()))
                .collect::<Vec<_>>(),
            [
                ("2026-12-09".to_owned(), 1),
                ("2026-12-13".to_owned(), 1),
                ("2026-12-14".to_owned(), 6),
            ]
        );
        assert_eq!(
            worst_shortage(&every[..2]).map(|short| short.due_on),
            Some(day("2026-12-09")),
            "the earliest of two alike"
        );
        // Only the overdue two: today has room for one.
        let found = shortage(&due[..2], (7, 7), 0).unwrap();
        assert_eq!((found.0.as_str(), found.1, found.2), ("2026-12-09", 2, 1));
    }

    #[test]
    fn a_repository_that_never_showed_a_limit_is_not_warned_about() {
        let open = [work(Some("2026-12-12"), Some(0))];
        let due = due_work(&open, &[]);
        assert_eq!(shortage(&due, (0, 0), 0), None);
        assert_eq!(shortage(&[], (7, 7), 0), None);
        // Days of waiting work with nothing handed in do show one: none fits.
        assert_eq!(shortage(&due, (0, 7), 0).map(|short| short.2), Some(0));
    }
}
