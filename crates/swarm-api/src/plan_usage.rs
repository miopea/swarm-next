//! The plan's usage, as the newest worker status line read it (ADR 0238).
//!
//! Every Claude worker's status line hands the engine the plan's limit
//! windows; the engine keeps the newest on that session's turn report, and
//! each roster look carries the newest across sessions here. Nothing is
//! written down: it is the operator's own account, read where they are, and a
//! restarted API finds it again on its next look.
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use swarm_terminal::{PlanUsage, PlanUsageWindow};

use crate::{ApiError, AppState, authorize};

/// What the header reads.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub(super) struct PlanUsageView {
    /// Absent before any worker has read one, and once every window it held
    /// has reset.
    reading: Option<PlanReading>,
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
fn view(held: Option<PlanUsage>, now: i64) -> PlanUsageView {
    let current = |window: Option<PlanUsageWindow>| window.filter(|window| window.resets_at > now);
    PlanUsageView {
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
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(view(held, crate::unix_timestamp())),
    )
        .into_response())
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
        let before = view(Some(usage.clone()), 499).reading.unwrap();
        assert_eq!(before.five_hour.unwrap().used_percent, 70);
        assert_eq!(before.seven_day.unwrap().used_percent, 18);
        let after = view(Some(usage.clone()), 500).reading.unwrap();
        assert_eq!(after.five_hour, None);
        assert!(after.seven_day.is_some());
        assert_eq!(view(Some(usage), 1_000), PlanUsageView { reading: None });
        assert_eq!(view(None, 0), PlanUsageView { reading: None });
    }

    #[test]
    fn the_view_names_the_account_and_plan_beside_the_windows() {
        let json = serde_json::to_value(view(Some(reading(5, 18)), 0)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"reading": {
                "read_at": 5,
                "seven_day": {"used_percent": 18, "resets_at": 1_000},
                "account": "operator@example.com",
                "plan": "Ultra",
            }})
        );
    }
}
