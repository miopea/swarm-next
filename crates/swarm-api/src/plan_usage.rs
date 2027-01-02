//! The plan's usage, as the newest worker status line read it (ADR 0238).
//!
//! Every Claude worker's status line hands the engine the plan's limit
//! windows; the engine keeps the newest on that session's turn report, and
//! each roster look carries the newest across sessions here. The reading the
//! header shows is held in memory, and a restarted API finds it again on its
//! next look. Each new high is also kept in the store, so the use of each hour
//! and the time it runs out can be read (ADR 0365).
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use swarm_domain::{PlanHour, PlanOutlook, PlanPeriod, PlanWindow};
use swarm_persistence::{PlanUsageReading, TaskStore, TaskStoreError};
use swarm_terminal::{PlanUsage, PlanUsageWindow};

use crate::{ApiError, AppState, authorize, task_store, task_store_error};

/// What the header reads.
#[derive(Debug, PartialEq, Serialize)]
pub(super) struct PlanUsageView {
    /// Absent before any worker has read one, and once every window it held
    /// has reset.
    reading: Option<PlanReading>,
    /// Whether each window lasts until its reset, from the kept readings.
    outlook: PlanOutlooks,
}

#[derive(Debug, Default, PartialEq, Serialize)]
struct PlanOutlooks {
    #[serde(skip_serializing_if = "Option::is_none")]
    five_hour: Option<PlanOutlook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seven_day: Option<PlanOutlook>,
}

/// One window's use over time. It names no account: workers read it too.
#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct PlanWindowHistory {
    used_percent: u8,
    /// When that was last read.
    read_at: i64,
    resets_at: i64,
    /// The readings start here. Later than the window's own start when Swarm
    /// first read it part-way through.
    recorded_from: i64,
    outlook: PlanOutlook,
    /// Each clock hour's use, oldest first, up to the newest reading.
    hours: Vec<PlanHour>,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub(crate) struct PlanHistory {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) seven_day: Option<PlanWindowHistory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) five_hour: Option<PlanWindowHistory>,
}

impl PlanWindowHistory {
    fn of(period: &PlanPeriod, now: i64) -> Option<Self> {
        let last = period.marks.last()?;
        Some(Self {
            used_percent: last.used_percent,
            read_at: last.last_read_at,
            resets_at: period.resets_at,
            recorded_from: period.recorded_from()?,
            outlook: period.outlook(now),
            hours: period.hours(),
        })
    }

    /// Only the newest `most` hours.
    pub(crate) fn keep_last(&mut self, most: usize) {
        self.hours.drain(..self.hours.len().saturating_sub(most));
    }
}

/// The use over time of each window that has not reset.
pub(crate) fn history(store: &TaskStore, now: i64) -> Result<PlanHistory, TaskStoreError> {
    let window = |window| {
        store
            .current_plan_period(window, now)
            .map(|period| period.and_then(|period| PlanWindowHistory::of(&period, now)))
    };
    Ok(PlanHistory {
        seven_day: window(PlanWindow::SevenDay)?,
        five_hour: window(PlanWindow::FiveHour)?,
    })
}

/// Keeps a reading over time. A failure is logged and costs this reading: the
/// next one is seconds away.
pub(super) fn keep(store: &TaskStore, usage: &PlanUsage) {
    for (window, read) in [
        (PlanWindow::FiveHour, usage.five_hour),
        (PlanWindow::SevenDay, usage.seven_day),
    ] {
        let Some(read) = read else { continue };
        if let Err(error) = store.record_plan_usage(PlanUsageReading {
            window,
            account: usage.account.as_deref(),
            used_percent: read.used_percent,
            resets_at: read.resets_at,
            read_at: usage.read_at,
        }) {
            tracing::warn!(%error, "a plan usage reading could not be kept");
        }
    }
}

#[derive(Debug, Eq, PartialEq, Serialize)]
struct PlanReading {
    read_at: i64,
    /// Absent on a plan without a five-hour window, and once it reset.
    #[serde(skip_serializing_if = "Option::is_none")]
    five_hour: Option<PlanUsageWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seven_day: Option<PlanUsageWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan: Option<String>,
}

/// The newer of two readings, by when each was read.
pub(super) fn newer(held: Option<PlanUsage>, seen: Option<PlanUsage>) -> Option<PlanUsage> {
    match (held, seen) {
        (Some(held), Some(seen)) if held.read_at > seen.read_at => Some(held),
        (held, None) => held,
        (_, seen) => seen,
    }
}

/// Keeps the newer reading, and says whether what the header shows changed.
///
/// A reading that differs only in when it was read is kept without a change:
/// the status line runs after every assistant message, and publishing each
/// one would reload every open page for a number that did not move.
pub(super) fn record(held: &mut Option<PlanUsage>, seen: Option<PlanUsage>) -> bool {
    let before = held.clone();
    *held = newer(held.take(), seen);
    held.as_ref().map(shown) != before.as_ref().map(shown)
}

/// Everything the header shows of a reading: all of it but its time.
fn shown(
    usage: &PlanUsage,
) -> (
    Option<PlanUsageWindow>,
    Option<PlanUsageWindow>,
    Option<&str>,
    Option<&str>,
) {
    (
        usage.five_hour,
        usage.seven_day,
        usage.account.as_deref(),
        usage.plan.as_deref(),
    )
}

/// The reading as of `now`: a window whose reset has passed is not shown, as
/// Claude itself drops it.
fn view(held: Option<PlanUsage>, outlook: PlanOutlooks, now: i64) -> PlanUsageView {
    let current = |window: Option<PlanUsageWindow>| window.filter(|window| window.resets_at > now);
    PlanUsageView {
        outlook,
        reading: held
            .map(|usage| PlanReading {
                read_at: usage.read_at,
                five_hour: current(usage.five_hour),
                seven_day: current(usage.seven_day),
                account: usage.account,
                plan: usage.plan,
            })
            .filter(|reading| reading.five_hour.is_some() || reading.seven_day.is_some()),
    }
}

pub(super) async fn plan_usage(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let held = state.plan_usage.read().await.clone();
    let now = crate::unix_timestamp();
    // The percentage is worth showing without the estimate beside it.
    let outlook = state
        .task_store
        .as_ref()
        .and_then(|store| {
            history(store, now)
                .inspect_err(|error| tracing::warn!(%error, "the plan outlook could not be read"))
                .ok()
        })
        .map(|history| PlanOutlooks {
            five_hour: history.five_hour.map(|window| window.outlook),
            seven_day: history.seven_day.map(|window| window.outlook),
        })
        .unwrap_or_default();
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(view(held, outlook, now)),
    )
        .into_response())
}

pub(super) async fn plan_usage_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let history = history(task_store(&state)?, crate::unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(history)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(read_at: i64, week: u8) -> PlanUsage {
        PlanUsage {
            read_at,
            five_hour: None,
            seven_day: Some(PlanUsageWindow {
                used_percent: week,
                resets_at: 1_000,
            }),
            account: Some("operator@example.com".into()),
            plan: Some("Ultra".into()),
        }
    }

    #[test]
    fn the_newest_reading_wins_whichever_worker_gave_it() {
        assert_eq!(newer(None, None), None);
        assert_eq!(newer(Some(reading(5, 1)), None), Some(reading(5, 1)));
        assert_eq!(newer(None, Some(reading(5, 1))), Some(reading(5, 1)));
        assert_eq!(
            newer(Some(reading(9, 2)), Some(reading(5, 1))),
            Some(reading(9, 2))
        );
        assert_eq!(
            newer(Some(reading(5, 1)), Some(reading(9, 2))),
            Some(reading(9, 2))
        );
    }

    #[test]
    fn only_a_change_the_header_shows_is_published() {
        let mut held = None;
        assert!(!record(&mut held, None), "nothing read yet");
        assert!(record(&mut held, Some(reading(5, 18))), "the first reading");
        assert!(
            !record(&mut held, Some(reading(6, 18))),
            "a fresher time alone"
        );
        assert_eq!(held.as_ref().unwrap().read_at, 6, "but it is kept");
        assert!(!record(&mut held, Some(reading(4, 30))), "an older reading");
        assert!(!record(&mut held, None), "a look with no reading keeps it");
        assert_eq!(held.as_ref().unwrap().read_at, 6);
        assert!(record(&mut held, Some(reading(7, 19))), "the percent moved");
        let mut other = reading(8, 19);
        other.account = Some("other@example.com".into());
        assert!(record(&mut held, Some(other)), "another account");
    }

    #[test]
    fn a_window_whose_reset_passed_is_not_shown() {
        let mut usage = reading(5, 18);
        usage.five_hour = Some(PlanUsageWindow {
            used_percent: 70,
            resets_at: 500,
        });
        let before = view(Some(usage.clone()), PlanOutlooks::default(), 499)
            .reading
            .unwrap();
        assert_eq!(before.five_hour.unwrap().used_percent, 70);
        assert_eq!(before.seven_day.unwrap().used_percent, 18);
        let after = view(Some(usage.clone()), PlanOutlooks::default(), 500)
            .reading
            .unwrap();
        assert_eq!(after.five_hour, None);
        assert!(after.seven_day.is_some());
        assert_eq!(
            view(Some(usage), PlanOutlooks::default(), 1_000).reading,
            None
        );
        assert_eq!(view(None, PlanOutlooks::default(), 0).reading, None);
    }

    #[test]
    fn the_view_names_the_account_and_plan_beside_the_windows() {
        let json =
            serde_json::to_value(view(Some(reading(5, 18)), PlanOutlooks::default(), 0)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"reading": {
                "read_at": 5,
                "seven_day": {"used_percent": 18, "resets_at": 1_000},
                "account": "operator@example.com",
                "plan": "Ultra",
            }, "outlook": {}})
        );
    }

    #[test]
    fn kept_readings_give_hours_and_an_outlook_and_name_no_account() {
        let store = TaskStore::in_memory().unwrap();
        let hour = 3_600;
        let start = 500_000 * hour;
        let resets_at = start + 100 * hour;
        for step in 0..=10u8 {
            let mut usage = reading(start + i64::from(step) * 1_800, 76 + step);
            usage.seven_day.as_mut().unwrap().resets_at = resets_at;
            keep(&store, &usage);
        }
        let now = start + 5 * hour;
        let mut kept = history(&store, now).unwrap();
        assert_eq!(kept.five_hour, None, "a plan without that window");
        let week = kept.seven_day.as_mut().unwrap();
        assert_eq!((week.used_percent, week.recorded_from), (86, start));
        assert!(matches!(week.outlook, PlanOutlook::RunsOut { .. }));
        assert_eq!(week.hours.len(), 6);
        week.keep_last(2);
        assert_eq!(week.hours[0].starts_at, start + 4 * hour);
        let json = serde_json::to_string(&kept).unwrap();
        assert!(
            !json.contains("example.com") && !json.contains("Ultra"),
            "{json}"
        );
        assert_eq!(history(&store, resets_at).unwrap(), PlanHistory::default());
    }
}
