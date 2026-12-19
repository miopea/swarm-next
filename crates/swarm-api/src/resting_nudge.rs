//! Nudges a worker whose terminal has rested five minutes while it holds work
//! and nothing is on its way to it (ADR 0308).
//!
//! The store names the workers that hold work with nothing in flight to them
//! and have not been nudged since their work moved. This reads whether each
//! one's terminal has rested, and for how long, from the terminal host: the
//! time it last drew, and the latest look at its screen.
//!
//! ⚠️ THE FIVE MINUTES ARE COUNTED WITH THE WORK. A worker rests properly while
//! its task is Blocked. Counted from its last output alone, it had already
//! rested long enough the second that task came back: 9 of 34 nudges about
//! Active work in two days were filed within 2 seconds of Swarm starting it,
//! before its brief or the card's answer was typed.

use swarm_persistence::{RestingHolder, RestingNudge, TaskStore};
use swarm_terminal::{HostRequest, HostResponse, ProviderActivity};

use crate::provider_activity::ProviderSignals;
use crate::{AppState, terminal_host::request_host, unix_timestamp};

/// How long a terminal rests before its worker is nudged. The operator's
/// ruling, 2026-12-17: it catches the three workers they had to tell that
/// night, idle about 7, 8 and 18 minutes, before they noticed.
pub(super) const REST_BEFORE_NUDGE_SECONDS: i64 = 5 * 60;

/// How long a session has rested with the work it holds, once that is at least
/// the nudge's five minutes: its latest look saw a resting prompt with nothing
/// it started still running and no permission dialog, it has drawn nothing
/// since `last_output_at`, and its work has not moved since `moved_at`. None
/// when anything says it is not resting.
pub(super) fn rested_for(
    signals: Option<&ProviderSignals>,
    last_output_at: Option<i64>,
    moved_at: i64,
    now: i64,
) -> Option<i64> {
    let signals = signals?;
    if signals.activity != ProviderActivity::Resting
        || signals.background_work.is_running()
        || signals.permission_prompt.is_some()
    {
        return None;
    }
    let rested = now - last_output_at?.max(moved_at);
    (rested >= REST_BEFORE_NUDGE_SECONDS).then_some(rested)
}

impl AppState {
    /// Sends each worker that has rested five minutes holding work its one
    /// nudge (ADR 0308). It moves nothing: the worker decides.
    pub(super) async fn nudge_resting_holders(&self, store: &TaskStore) {
        let now = unix_timestamp();
        let holders = match store.resting_holders(now) {
            Ok(holders) => holders,
            Err(error) => {
                tracing::warn!(message = %error, "resting workers holding work could not be read");
                return;
            }
        };
        // The latest look and the work first, so the host is asked only when a
        // holder's screen already rests and its work has stood long enough.
        let activity = self.provider_activity.read().await.clone();
        let resting: Vec<RestingHolder> = holders
            .into_iter()
            .filter(|holder| {
                rested_for(
                    activity.get(&holder.session_id),
                    Some(0),
                    holder.moved_at,
                    now,
                )
                .is_some()
            })
            .collect();
        if resting.is_empty() {
            return;
        }
        let Ok(HostResponse::Sessions { sessions }) =
            request_host(self, HostRequest::ListSessions).await
        else {
            return;
        };
        for holder in resting {
            let last_output_at = sessions
                .iter()
                .find(|session| session.session_id == holder.session_id && session.running)
                .and_then(|session| session.last_output_at);
            let Some(rested) = rested_for(
                activity.get(&holder.session_id),
                last_output_at,
                holder.moved_at,
                now,
            ) else {
                continue;
            };
            match store.nudge_resting_holder(holder.worker_id, holder.moved_at, rested, now) {
                Ok(RestingNudge::Sent { task_id }) => {
                    tracing::info!(
                        worker_id = %holder.worker_id,
                        %task_id,
                        rested_seconds = rested,
                        "a worker resting while it holds work was nudged"
                    );
                    self.control_room_notify.notify_waiters();
                }
                Ok(RestingNudge::Stale) => {}
                Ok(RestingNudge::QueueFull) => {
                    tracing::warn!(
                        worker_id = %holder.worker_id,
                        "a resting worker's nudge waits: the message queue is full"
                    );
                }
                Err(error) => {
                    tracing::warn!(message = %error, "a resting worker's nudge could not be recorded");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use swarm_terminal::BackgroundWork;

    use super::*;
    use crate::provider_activity::PermissionPromptSeen;

    const NOW: i64 = 2_000_000_000;
    /// Work that moved long before any rest these tests read.
    const LONG_AGO: i64 = NOW - 86_400;

    fn resting() -> ProviderSignals {
        ProviderSignals::from_screen(ProviderActivity::Resting, BackgroundWork::default())
    }

    #[test]
    fn a_session_has_rested_once_it_has_drawn_nothing_for_five_minutes() {
        let signals = resting();
        assert_eq!(
            rested_for(Some(&signals), Some(NOW - 300), LONG_AGO, NOW),
            Some(300)
        );
        assert_eq!(
            rested_for(Some(&signals), Some(NOW - 1080), LONG_AGO, NOW),
            Some(1080)
        );
        assert_eq!(
            rested_for(Some(&signals), Some(NOW - 299), LONG_AGO, NOW),
            None
        );
        // Nothing drawn on record, or no look at all, is not rest.
        assert_eq!(rested_for(Some(&signals), None, LONG_AGO, NOW), None);
        assert_eq!(rested_for(None, Some(NOW - 600), LONG_AGO, NOW), None);
    }

    /// A worker rested 11 minutes while its task was Blocked. The operator
    /// answered, Swarm started the task, and the nudge was filed in that same
    /// second, before the answer was typed.
    #[test]
    fn rest_before_the_work_moved_does_not_count() {
        let signals = resting();
        let drew = Some(NOW - 660);
        assert_eq!(rested_for(Some(&signals), drew, NOW, NOW), None);
        assert_eq!(rested_for(Some(&signals), drew, NOW - 299, NOW), None);
        assert_eq!(
            rested_for(Some(&signals), drew, NOW - 300, NOW),
            Some(300),
            "with nothing heard for five minutes it is nudged, and told that much"
        );
        assert_eq!(
            rested_for(Some(&signals), Some(NOW - 200), NOW - 660, NOW),
            None,
            "output since the work moved starts the rest again"
        );
    }

    #[test]
    fn a_working_session_a_running_command_or_an_open_dialog_is_not_rest() {
        for activity in [
            ProviderActivity::Active,
            ProviderActivity::Unknown,
            ProviderActivity::AwaitingOperator,
        ] {
            let signals = ProviderSignals::from_screen(activity, BackgroundWork::default());
            assert_eq!(
                rested_for(Some(&signals), Some(NOW - 600), LONG_AGO, NOW),
                None,
                "{activity:?}"
            );
        }
        let running = ProviderSignals::from_screen(
            ProviderActivity::Resting,
            BackgroundWork {
                shells: 1,
                ..BackgroundWork::default()
            },
        );
        assert_eq!(
            rested_for(Some(&running), Some(NOW - 600), LONG_AGO, NOW),
            None
        );
        let mut asking = resting();
        asking.permission_prompt = Some(PermissionPromptSeen {
            tool: Some("Bash".to_owned()),
            no_at: None,
            menu: None,
        });
        assert_eq!(
            rested_for(Some(&asking), Some(NOW - 600), LONG_AGO, NOW),
            None
        );
    }
}
