//! A member Hive's own account of its health, as it sends it to its Keeper, and
//! the status the Keeper's roster shows for each Hive (ADR 0114).
//!
//! ⚠️ EVERY CONDITION NAMES AN ACTION. The operator's rule for this whole
//! feature: "we don't want to generate too much random noise for the sake of
//! data that we wouldn't act upon". So a Hive with nothing wrong has no
//! conditions at all, and nothing here is collected only to be displayed.

use serde::{Deserialize, Serialize};

use crate::{FederationSyncCondition, ResourcePressure, VersionStanding, WorkerModel};

/// The report's shape. A Keeper refuses one it does not know rather than
/// guessing at it.
pub const HIVE_HEALTH_SCHEMA_VERSION: u16 = 1;
/// The longest sync step name kept, in bytes. The member already cuts it to 80.
pub const MAX_HEALTH_STEP_BYTES: usize = 80;
/// How long a Hive may go unheard before it reads as quiet. The same ten
/// minutes the roster has used since 2026-09-30.
pub const MEMBER_QUIET_SECONDS: i64 = 600;
/// How long a member's sync must have been failing before the Keeper is pushed
/// about it. Shorter failures recover by themselves on the retry backoff (ADR
/// 0111) and would only be noise.
pub const SUSTAINED_FAILURE_SECONDS: i64 = 600;
/// The width of one slot in a Hive's contact history.
pub const CONTACT_SLOT_SECONDS: i64 = 300;
/// How far back a Hive's contact history reaches.
pub const CONTACT_HISTORY_SECONDS: i64 = 86_400;

/// What a member says about itself. Content-free: no paths, no task or worker
/// names, nothing typed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HiveHealthReport {
    pub schema_version: u16,
    /// When the member put this together, on its own clock.
    pub observed_at: i64,
    pub sync: ReportedSync,
    pub engine: ReportedEngine,
    pub disk: ReportedDisk,
    pub memory: ResourcePressure,
    /// Workers holding work they have not moved in half an hour, or were never
    /// briefed on (ADR 0039).
    pub stuck_workers: u32,
    /// Why this Hive cannot read CI at all while its check gate is on: gh is
    /// missing or signed out (ADR 0115). A reason in fixed words, never a path
    /// or a repository. Absent from releases before the gate, which is not a
    /// fault, so an older member and an older Keeper both read on unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_unreadable: Option<String>,
    /// Workers still running on another model than the Hive's worker model,
    /// which they keep until they next start (ADR 0116). Absent when there are
    /// none, and from releases before the setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workers_off_model: Option<WorkersOffModel>,
    /// Where this Hive's last automatic install pass stopped (ADR 0167), so a
    /// Keeper can say why a member is behind. Absent when nothing held it, and
    /// from releases before the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_hold: Option<AutoInstallHold>,
}

/// Why a release is not installing itself on a Hive right now (ADR 0110, ADR
/// 0167). Every hold is a reason to wait, not an error: the pass runs again,
/// and the operator can always install from the Updates card.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoInstallHold {
    TurnedOff,
    DevelopmentBuild,
    NothingNewer,
    /// It swaps the engine with the API, which ends every worker session, and
    /// nothing here would swap it by itself: the engine cannot be asked to
    /// stop only resting workers, automatic engine updates are off, or its
    /// operator prepared it. The operator's press applies it.
    ProtocolChange,
    /// Unknown is not "no": a Hive that cannot tell does not install.
    ProtocolUnknown,
    /// Installing restarts the API. With the operator at the Hive and a worker
    /// mid-turn, or an engine that cannot say, that lands under somebody's
    /// hands: the worker's Swarm calls fail while the API is down.
    InUse,
    InFlight,
    /// This release already had its automatic attempt and it did not install.
    AlreadyAttempted,
    /// The release could not be fetched, or what was fetched does not match
    /// the signed digest. The next pass tries again.
    DownloadFailed,
    /// The Hive refused to start the install it decided on, for instance
    /// because it cannot install a release itself.
    InstallRefused,
    /// It swaps the engine, and is prepared to swap by itself once every
    /// worker rests, restarting each of them (ADR 0169).
    SwapWaitsForRest,
    /// A swap of it stopped the workers and did not finish, or was not heard
    /// from again. It is not tried again by itself (ADR 0169).
    SwapAttempted,
    /// ⚠️ A HOLD FROM A LATER RELEASE THAN THIS ONE. Members and their Keeper
    /// run different releases as a matter of course, and refusing the whole
    /// report over one new word would hide a full disk to show nothing. Never
    /// sent, and never shown.
    #[serde(other)]
    Unrecognised,
}

/// Running Claude repository workers that started on another model than the
/// one their Hive names.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WorkersOffModel {
    pub count: u32,
    /// The model they switch to when they next start.
    pub model: WorkerModel,
}

/// The member's Apiary sync, as it last recorded it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReportedSync {
    pub condition: FederationSyncCondition,
    pub failed_step: Option<String>,
    pub last_success_at: Option<i64>,
    pub consecutive_failures: u32,
}

/// The member's worker engine.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReportedEngine {
    /// A newer engine is installed and the running one has not swapped to it.
    pub update_pending: bool,
    /// How the most recent swap ended, if one was tried.
    pub last_attempt: Option<EngineAttemptOutcome>,
    /// The waiting update applies by itself once every worker is idle: its
    /// switch is on and its engine can check its workers (ADR 0156). Absent
    /// from a release before ADR 0167, which the Keeper reads as "cannot":
    /// 1.17.10 had no idle update at all, and an engine older than protocol 18
    /// cannot be asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_itself: Option<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineAttemptOutcome {
    Succeeded,
    Failed,
    TimedOut,
    /// Started and never reported an ending.
    Unfinished,
}

/// The member's tightest storage (ADR 0083's three roles).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReportedDisk {
    pub pressure: ResourcePressure,
    pub lowest_available_bytes: Option<u64>,
}

impl HiveHealthReport {
    /// Whether this report is within the bounds both sides agree on.
    ///
    /// # Errors
    /// Names the first bound the report breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != HIVE_HEALTH_SCHEMA_VERSION {
            return Err("unsupported health report version");
        }
        if self
            .sync
            .failed_step
            .as_ref()
            .is_some_and(|step| step.is_empty() || step.len() > MAX_HEALTH_STEP_BYTES)
        {
            return Err("the failed step is empty or too long");
        }
        if self
            .ci_unreadable
            .as_ref()
            .is_some_and(|why| why.is_empty() || why.len() > MAX_HEALTH_STEP_BYTES)
        {
            return Err("the CI reason is empty or too long");
        }
        if self
            .workers_off_model
            .is_some_and(|off| off.count == 0 || off.model.alias().is_none())
        {
            return Err("workers off the model must name a model and at least one worker");
        }
        Ok(())
    }
}

/// One thing wrong with a Hive, worst first when there are several. Each is
/// also its fix, which the screen says beside it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HiveCondition {
    /// Not heard from in ten minutes. Never pushed: the 2026-09-30 ruling is
    /// to warn about silence when the operator goes to use the Hive.
    Quiet {
        last_contact_at: Option<i64>,
    },
    /// Its Apiary sync is stopping at a step.
    FailingSync {
        step: Option<String>,
        /// The last time a sync got all the way through, if ever.
        last_success_at: Option<i64>,
        /// Failing for long enough that retrying alone has not fixed it.
        sustained: bool,
    },
    /// Its database is behind the Apiary's release, which stops shared work.
    SchemaBehind {
        running: String,
    },
    Behind {
        running: String,
    },
    /// A newer engine is waiting and the last swap to one failed.
    EngineUpdateFailing,
    LowDisk {
        lowest_available_bytes: Option<u64>,
        critical: bool,
    },
    ShortOfMemory,
    WorkersStuck {
        count: u32,
    },
    /// Its check gate is on but it cannot read CI at all, so the work it
    /// closes goes unchecked (ADR 0115).
    CiUnreadable {
        why: String,
    },
    /// Running workers that started on another model than the one the Hive
    /// names; each switches when it next starts (ADR 0116). Never a remote
    /// restart, so the fix is its operator's.
    WorkersOffModel {
        count: u32,
        model: WorkerModel,
    },
    /// A newer engine is waiting. It swaps by itself once workers are idle
    /// only where `applies_itself`; otherwise its operator applies it.
    EngineUpdatePending {
        applies_itself: bool,
    },
    /// Why a Hive that is behind has not installed the release by itself, as
    /// the Hive reports it. Shown only past the grace a new release gets.
    ReleaseHeld {
        hold: AutoInstallHold,
    },
}

impl HiveCondition {
    /// Whether this is a fault the Keeper is pushed about: failing sync that
    /// retrying has not fixed, an engine update that will not apply, or disk
    /// about to run out. Schema behind is pushed already, by the fleet's
    /// "Hives are behind" question. Never quiet.
    #[must_use]
    pub const fn pushes(&self) -> bool {
        matches!(
            self,
            Self::FailingSync {
                sustained: true,
                ..
            } | Self::EngineUpdateFailing
                | Self::LowDisk { critical: true, .. }
        )
    }

    /// A stable name for this kind of condition, whatever its details.
    #[must_use]
    pub const fn key(&self) -> &'static str {
        match self {
            Self::Quiet { .. } => "quiet",
            Self::FailingSync { .. } => "failing_sync",
            Self::SchemaBehind { .. } => "schema_behind",
            Self::Behind { .. } => "behind",
            Self::EngineUpdateFailing => "engine_update_failing",
            Self::LowDisk { .. } => "low_disk",
            Self::ShortOfMemory => "short_of_memory",
            Self::WorkersStuck { .. } => "workers_stuck",
            Self::CiUnreadable { .. } => "ci_unreadable",
            Self::WorkersOffModel { .. } => "workers_off_model",
            Self::EngineUpdatePending { .. } => "engine_update_pending",
            Self::ReleaseHeld { .. } => "release_held",
        }
    }
}

/// What the Keeper knows about one member Hive.
#[derive(Clone, Copy, Debug)]
pub struct HiveHealthEvidence<'a> {
    /// When the Hive last reached the Keeper, if ever.
    pub last_contact_at: Option<i64>,
    /// When its current spell in touch with the Keeper began, from its contact
    /// history ([`crate::in_touch_since`]). `None` when the Keeper cannot say.
    pub in_touch_since: Option<i64>,
    /// How its reported release stands against the Apiary's.
    pub version: Option<(VersionStanding, &'a str)>,
    /// What the Hive last said about itself. Absent from a release before
    /// this report existed, which is not itself a fault.
    pub health: Option<&'a HiveHealthReport>,
}

/// Everything wrong with one Hive, worst first. Empty when it is healthy.
///
/// ⚠️ A QUIET HIVE'S OWN REPORT IS NOT BELIEVED. It is what the Hive said
/// before it went quiet, so it says nothing about now; only its release, which
/// cannot change without the Hive reporting, still stands beside it.
#[must_use]
pub fn hive_conditions(evidence: &HiveHealthEvidence<'_>, now: i64) -> Vec<HiveCondition> {
    let mut found = Vec::new();
    let quiet = evidence
        .last_contact_at
        .is_none_or(|at| now.saturating_sub(at) >= MEMBER_QUIET_SECONDS);
    if quiet {
        found.push(HiveCondition::Quiet {
            last_contact_at: evidence.last_contact_at,
        });
    }
    let health = evidence.health.filter(|_| !quiet);
    if let Some(sync) = health.map(|health| &health.sync)
        && !matches!(
            sync.condition,
            FederationSyncCondition::Current | FederationSyncCondition::Idle
        )
    {
        found.push(HiveCondition::FailingSync {
            step: sync.failed_step.clone(),
            last_success_at: sync.last_success_at,
            sustained: failing_seen_since(sync.last_success_at, evidence.in_touch_since)
                .is_none_or(|at| now.saturating_sub(at) >= SUSTAINED_FAILURE_SECONDS),
        });
    }
    match evidence.version {
        Some((VersionStanding::SchemaBehind, running)) => found.push(HiveCondition::SchemaBehind {
            running: running.to_owned(),
        }),
        Some((VersionStanding::Behind, running)) => found.push(HiveCondition::Behind {
            running: running.to_owned(),
        }),
        _ => {}
    }
    // Only beside "behind": between releases, and in a new release's grace, a
    // hold is every Hive's normal state.
    let behind = matches!(
        evidence.version,
        Some((VersionStanding::Behind | VersionStanding::SchemaBehind, _))
    );
    if behind
        && let Some(hold) = health
            .and_then(|health| health.release_hold)
            .filter(|hold| *hold != AutoInstallHold::Unrecognised)
    {
        found.push(HiveCondition::ReleaseHeld { hold });
    }
    let Some(health) = health else {
        return found;
    };
    let engine_failing = health.engine.update_pending
        && matches!(
            health.engine.last_attempt,
            Some(EngineAttemptOutcome::Failed | EngineAttemptOutcome::TimedOut)
        );
    if engine_failing {
        found.push(HiveCondition::EngineUpdateFailing);
    }
    if matches!(
        health.disk.pressure,
        ResourcePressure::Advisory | ResourcePressure::Critical
    ) {
        found.push(HiveCondition::LowDisk {
            lowest_available_bytes: health.disk.lowest_available_bytes,
            critical: health.disk.pressure == ResourcePressure::Critical,
        });
    }
    if health.memory == ResourcePressure::Critical {
        found.push(HiveCondition::ShortOfMemory);
    }
    if health.stuck_workers > 0 {
        found.push(HiveCondition::WorkersStuck {
            count: health.stuck_workers,
        });
    }
    if let Some(why) = &health.ci_unreadable {
        found.push(HiveCondition::CiUnreadable { why: why.clone() });
    }
    if let Some(off) = health.workers_off_model {
        found.push(HiveCondition::WorkersOffModel {
            count: off.count,
            model: off.model,
        });
    }
    if health.engine.update_pending && !engine_failing {
        found.push(HiveCondition::EngineUpdatePending {
            applies_itself: health.engine.applies_itself == Some(true),
        });
    }
    found
}

/// Since when a Hive's sync has been failing where the Keeper could hear it:
/// its last success, or its return into touch if that is later.
///
/// ⚠️ TIME AWAY IS NOT TIME FAILING. A Hive that is switched off, asleep or
/// offline cannot sync, and cannot say so, and its first pass back often fails
/// before its network is up. Counted from its last success, every return from a
/// break longer than ten minutes was pushed at once: 49 of the 54 sync raises
/// from 2026-10-13 to 2026-12-01 were withdrawn as cleared by themselves, most
/// within half a minute.
///
/// A spell is known only to its five-minute slot, so the Hive is taken to have
/// come back at the END of that slot, the latest it can have. Its failure then
/// has ten minutes in touch to clear before it is pushed, never fewer.
fn failing_seen_since(last_success_at: Option<i64>, in_touch_since: Option<i64>) -> Option<i64> {
    last_success_at.max(in_touch_since.map(|since| since.saturating_add(CONTACT_SLOT_SECONDS)))
}

/// The start of the contact-history slot `at` falls in.
#[must_use]
pub const fn contact_slot(at: i64) -> i64 {
    at - at.rem_euclid(CONTACT_SLOT_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn healthy() -> HiveHealthReport {
        HiveHealthReport {
            schema_version: HIVE_HEALTH_SCHEMA_VERSION,
            observed_at: NOW,
            sync: ReportedSync {
                condition: FederationSyncCondition::Current,
                failed_step: None,
                last_success_at: Some(NOW - 30),
                consecutive_failures: 0,
            },
            engine: ReportedEngine {
                update_pending: false,
                last_attempt: Some(EngineAttemptOutcome::Succeeded),
                applies_itself: None,
            },
            disk: ReportedDisk {
                pressure: ResourcePressure::Normal,
                lowest_available_bytes: Some(40 << 30),
            },
            memory: ResourcePressure::Normal,
            stuck_workers: 0,
            ci_unreadable: None,
            workers_off_model: None,
            release_hold: None,
        }
    }

    fn evidence(health: &HiveHealthReport) -> HiveHealthEvidence<'_> {
        HiveHealthEvidence {
            last_contact_at: Some(NOW - 20),
            in_touch_since: Some(NOW - CONTACT_HISTORY_SECONDS),
            version: Some((VersionStanding::Current, "1.16.10")),
            health: Some(health),
        }
    }

    /// Whether the failing sync `found` starts with is pushed.
    fn failing_sync_pushed(found: &[HiveCondition]) -> bool {
        match found {
            [condition @ HiveCondition::FailingSync { .. }, ..] => condition.pushes(),
            other => panic!("expected a failing sync first, found {other:?}"),
        }
    }

    fn behind(health: &HiveHealthReport) -> HiveHealthEvidence<'_> {
        HiveHealthEvidence {
            version: Some((VersionStanding::Behind, "1.17.10")),
            ..evidence(health)
        }
    }

    #[test]
    fn a_healthy_hive_has_no_conditions_and_shows_nothing_extra() {
        let health = healthy();
        assert_eq!(hive_conditions(&evidence(&health), NOW), Vec::new());
        // A release from before the report existed is not itself a fault.
        let older = HiveHealthEvidence {
            health: None,
            ..evidence(&health)
        };
        assert_eq!(hive_conditions(&older, NOW), Vec::new());
    }

    #[test]
    fn each_condition_is_found_worst_first_and_only_faults_push() {
        let mut health = healthy();
        health.sync = ReportedSync {
            condition: FederationSyncCondition::Incompatible,
            failed_step: Some("project catalog".to_owned()),
            last_success_at: Some(NOW - 700),
            consecutive_failures: 6,
        };
        health.engine = ReportedEngine {
            update_pending: true,
            last_attempt: Some(EngineAttemptOutcome::TimedOut),
            applies_itself: Some(true),
        };
        health.disk = ReportedDisk {
            pressure: ResourcePressure::Critical,
            lowest_available_bytes: Some(300 << 20),
        };
        health.memory = ResourcePressure::Critical;
        health.stuck_workers = 2;
        let found = hive_conditions(
            &HiveHealthEvidence {
                version: Some((VersionStanding::SchemaBehind, "1.15.0")),
                ..evidence(&health)
            },
            NOW,
        );
        assert_eq!(
            found.iter().map(HiveCondition::key).collect::<Vec<_>>(),
            [
                "failing_sync",
                "schema_behind",
                "engine_update_failing",
                "low_disk",
                "short_of_memory",
                "workers_stuck"
            ]
        );
        assert_eq!(
            found
                .iter()
                .filter(|condition| condition.pushes())
                .map(HiveCondition::key)
                .collect::<Vec<_>>(),
            ["failing_sync", "engine_update_failing", "low_disk"]
        );
    }

    #[test]
    fn a_short_failure_is_shown_but_not_pushed_and_advisory_disk_is_not_pushed() {
        let mut health = healthy();
        health.sync.condition = FederationSyncCondition::Offline;
        health.sync.last_success_at = Some(NOW - 90);
        health.disk.pressure = ResourcePressure::Advisory;
        let found = hive_conditions(&evidence(&health), NOW);
        assert_eq!(
            found,
            [
                HiveCondition::FailingSync {
                    step: None,
                    last_success_at: Some(NOW - 90),
                    sustained: false,
                },
                HiveCondition::LowDisk {
                    lowest_available_bytes: Some(40 << 30),
                    critical: false,
                },
            ]
        );
        assert!(found.iter().all(|condition| !condition.pushes()));
    }

    /// ⚠️ TIME AWAY IS NOT TIME FAILING. A Hive off for forty minutes came back
    /// with no network yet, failed its first passes, and was pushed at once as
    /// not having synced in 43 minutes; it synced two minutes later. Its
    /// failure is now timed from its return, which is known to the slot.
    #[test]
    fn a_hive_back_from_a_break_has_ten_minutes_in_touch_before_its_failure_is_pushed() {
        let mut health = healthy();
        health.sync = ReportedSync {
            condition: FederationSyncCondition::Offline,
            failed_step: Some("project catalog".to_owned()),
            last_success_at: Some(NOW - 2_580),
            consecutive_failures: 6,
        };
        // In touch until forty minutes ago, then back two minutes ago.
        let back = NOW - 120;
        let since = crate::in_touch_since(
            &[NOW - 2_700, NOW - 2_400, contact_slot(back)],
            Some(back),
            NOW,
        );
        assert_eq!(since, Some(contact_slot(back)), "a new spell, to the slot");
        let pushed = |now: i64| {
            failing_sync_pushed(&hive_conditions(
                &HiveHealthEvidence {
                    last_contact_at: Some(now - 10),
                    in_touch_since: since,
                    ..evidence(&health)
                },
                now,
            ))
        };
        assert!(!pushed(NOW), "shown as retrying, not pushed");
        let pushed_from = contact_slot(back) + CONTACT_SLOT_SECONDS + SUSTAINED_FAILURE_SECONDS;
        assert!(!pushed(pushed_from - 1));
        assert!(pushed(pushed_from), "still failing ten minutes in touch");
        assert!(
            pushed_from - back >= SUSTAINED_FAILURE_SECONDS,
            "never fewer than ten minutes after it came back"
        );
    }

    /// The other half: a failure that lasts ten minutes while the Hive is in
    /// touch is pushed as it always was.
    #[test]
    fn a_failure_ten_minutes_long_in_touch_is_still_pushed() {
        let mut health = healthy();
        health.sync.condition = FederationSyncCondition::Incompatible;
        health.sync.failed_step = Some("project catalog".to_owned());
        let pushed = |health: &HiveHealthReport, in_touch_since: Option<i64>| {
            failing_sync_pushed(&hive_conditions(
                &HiveHealthEvidence {
                    in_touch_since,
                    ..evidence(health)
                },
                NOW,
            ))
        };
        let all_day = Some(NOW - CONTACT_HISTORY_SECONDS);
        health.sync.last_success_at = Some(NOW - SUSTAINED_FAILURE_SECONDS);
        assert!(pushed(&health, all_day));
        health.sync.last_success_at = Some(NOW - SUSTAINED_FAILURE_SECONDS + 1);
        assert!(!pushed(&health, all_day));
        // A Hive that has never synced is timed from its spell in touch.
        health.sync.last_success_at = None;
        assert!(pushed(&health, all_day));
        let back = |seconds_ago: i64| Some(NOW - CONTACT_SLOT_SECONDS - seconds_ago);
        assert!(!pushed(&health, back(SUSTAINED_FAILURE_SECONDS - 1)));
        assert!(pushed(&health, back(SUSTAINED_FAILURE_SECONDS)));
        // A Keeper that cannot say when the spell began times it from the last
        // success, as before.
        health.sync.last_success_at = Some(NOW - SUSTAINED_FAILURE_SECONDS);
        assert!(pushed(&health, None));
        health.sync.last_success_at = None;
        assert!(pushed(&health, None));
    }

    #[test]
    fn a_pending_engine_is_only_pending_until_a_swap_to_it_fails() {
        let mut health = healthy();
        health.engine.update_pending = true;
        health.engine.applies_itself = Some(true);
        assert_eq!(
            hive_conditions(&evidence(&health), NOW),
            [HiveCondition::EngineUpdatePending {
                applies_itself: true
            }]
        );
        health.engine.last_attempt = Some(EngineAttemptOutcome::Failed);
        assert_eq!(
            hive_conditions(&evidence(&health), NOW),
            [HiveCondition::EngineUpdateFailing]
        );
    }

    /// ADR 0167. A member on 1.17.10 reported "pending" and the roster said it
    /// swaps by itself, which that release cannot do. Only a member that says
    /// it can is read as able to.
    #[test]
    fn a_pending_engine_applies_itself_only_where_the_member_says_so() {
        let mut health = healthy();
        health.engine.update_pending = true;
        for (reported, applies_itself) in [(None, false), (Some(false), false), (Some(true), true)]
        {
            health.engine.applies_itself = reported;
            assert_eq!(
                hive_conditions(&evidence(&health), NOW),
                [HiveCondition::EngineUpdatePending { applies_itself }],
                "{reported:?}"
            );
        }
        let older: ReportedEngine =
            serde_json::from_str(r#"{"update_pending":true,"last_attempt":"succeeded"}"#).unwrap();
        assert_eq!(older.applies_itself, None, "a report from before the field");
    }

    /// A member behind its Apiary's release said nothing about why, so the
    /// Keeper could not tell "its workers are busy" from "it waits for its
    /// operator's press". It now reports where its last automatic install
    /// stopped, and the roster shows that beside "behind".
    #[test]
    fn a_member_behind_says_why_its_release_is_held() {
        let mut health = healthy();
        health.release_hold = Some(AutoInstallHold::ProtocolChange);
        let standing = |standing| HiveHealthEvidence {
            version: Some((standing, "1.17.10")),
            ..evidence(&health)
        };
        assert_eq!(
            hive_conditions(&standing(VersionStanding::Behind), NOW),
            [
                HiveCondition::Behind {
                    running: "1.17.10".to_owned()
                },
                HiveCondition::ReleaseHeld {
                    hold: AutoInstallHold::ProtocolChange
                },
            ]
        );
        assert_eq!(
            hive_conditions(&standing(VersionStanding::SchemaBehind), NOW)
                .iter()
                .map(HiveCondition::key)
                .collect::<Vec<_>>(),
            ["schema_behind", "release_held"]
        );
        // Between releases, and in the grace a new one gets, a hold is the
        // normal state of every Hive. Showing it then would be noise.
        for quiet_standing in [
            VersionStanding::Current,
            VersionStanding::BehindWithinGrace,
            VersionStanding::Development,
        ] {
            assert_eq!(
                hive_conditions(&standing(quiet_standing), NOW),
                [],
                "{quiet_standing:?}"
            );
        }
        assert!(
            !HiveCondition::ReleaseHeld {
                hold: AutoInstallHold::ProtocolChange
            }
            .pushes(),
            "behind is pushed already, by the fleet's \"Hives are behind\" question"
        );
    }

    #[test]
    fn a_hold_is_shown_only_from_a_member_that_reports_one_and_is_heard() {
        let mut health = healthy();
        // A member from before the field sends none, and none is invented.
        let sent = serde_json::to_value(&health).unwrap();
        assert!(sent.get("release_hold").is_none(), "{sent}");
        let older: HiveHealthReport = serde_json::from_value(sent).unwrap();
        assert_eq!(older.release_hold, None);
        assert_eq!(
            hive_conditions(&behind(&older), NOW),
            [HiveCondition::Behind {
                running: "1.17.10".to_owned()
            }]
        );
        // A quiet Hive's report says nothing about now.
        health.release_hold = Some(AutoInstallHold::InUse);
        let quiet = HiveHealthEvidence {
            last_contact_at: Some(NOW - MEMBER_QUIET_SECONDS),
            ..behind(&health)
        };
        assert!(
            hive_conditions(&quiet, NOW)
                .iter()
                .all(|condition| condition.key() != "release_held")
        );
        // ⚠️ A HOLD THIS KEEPER DOES NOT KNOW MUST NOT COST IT THE REST OF THE
        // REPORT. Members and their Keeper run different releases as a matter
        // of course, and a refused report would hide a full disk to show
        // nothing at all.
        let mut newer = serde_json::to_value(&health).unwrap();
        newer["release_hold"] = serde_json::json!("a_hold_from_a_later_release");
        newer["disk"]["pressure"] = serde_json::json!("critical");
        let newer: HiveHealthReport = serde_json::from_value(newer).unwrap();
        assert_eq!(newer.release_hold, Some(AutoInstallHold::Unrecognised));
        assert_eq!(
            hive_conditions(&behind(&newer), NOW)
                .iter()
                .map(HiveCondition::key)
                .collect::<Vec<_>>(),
            ["behind", "low_disk"]
        );
    }

    #[test]
    fn a_quiet_hive_is_quiet_and_its_old_report_is_not_believed() {
        let mut health = healthy();
        health.disk.pressure = ResourcePressure::Critical;
        let quiet = HiveHealthEvidence {
            last_contact_at: Some(NOW - MEMBER_QUIET_SECONDS),
            in_touch_since: None,
            version: Some((VersionStanding::Behind, "1.15.0")),
            health: Some(&health),
        };
        assert_eq!(
            hive_conditions(&quiet, NOW),
            [
                HiveCondition::Quiet {
                    last_contact_at: Some(NOW - MEMBER_QUIET_SECONDS)
                },
                HiveCondition::Behind {
                    running: "1.15.0".to_owned()
                },
            ]
        );
        let never = HiveHealthEvidence {
            last_contact_at: None,
            in_touch_since: None,
            version: None,
            health: None,
        };
        assert!(!hive_conditions(&never, NOW)[0].pushes());
    }

    #[test]
    fn a_report_outside_its_bounds_is_refused_by_name() {
        let mut health = healthy();
        assert_eq!(health.validate(), Ok(()));
        health.sync.failed_step = Some("x".repeat(MAX_HEALTH_STEP_BYTES + 1));
        assert_eq!(
            health.validate(),
            Err("the failed step is empty or too long")
        );
        health.sync.failed_step = None;
        health.schema_version = 2;
        assert_eq!(health.validate(), Err("unsupported health report version"));
    }

    #[test]
    fn contact_slots_are_five_minutes_wide() {
        assert_eq!(contact_slot(NOW), NOW);
        assert_eq!(contact_slot(NOW + 299), NOW);
        assert_eq!(contact_slot(NOW + 300), NOW + 300);
    }

    /// ⚠️ A HIVE WHOSE GATE CANNOT READ CI CLOSES WORK UNCHECKED, so its Keeper
    /// sees why (ADR 0115) — and the field travels both ways between releases.
    #[test]
    fn a_hive_that_cannot_read_ci_says_so_and_older_reports_still_read() {
        let report = HiveHealthReport {
            ci_unreadable: Some(crate::CI_GH_SIGNED_OUT.to_owned()),
            ..healthy()
        };
        assert_eq!(
            hive_conditions(&evidence(&report), NOW),
            vec![HiveCondition::CiUnreadable {
                why: "gh is not logged in on this machine".to_owned()
            }]
        );
        assert!(!HiveCondition::CiUnreadable { why: String::new() }.pushes());

        let mut older = serde_json::to_value(healthy()).unwrap();
        assert!(older.get("ci_unreadable").is_none(), "absent, not null");
        older.as_object_mut().unwrap().remove("ci_unreadable");
        let read: HiveHealthReport = serde_json::from_value(older).unwrap();
        assert_eq!(read.ci_unreadable, None);
        assert_eq!(
            HiveHealthReport {
                ci_unreadable: Some(String::new()),
                ..healthy()
            }
            .validate(),
            Err("the CI reason is empty or too long")
        );
    }

    /// A member whose workers have not all started on the Hive's model says
    /// how many, and the field travels both ways between releases (ADR 0116).
    #[test]
    fn workers_off_the_model_are_counted_and_older_reports_still_read() {
        let report = HiveHealthReport {
            workers_off_model: Some(WorkersOffModel {
                count: 2,
                model: WorkerModel::Sonnet,
            }),
            ..healthy()
        };
        assert_eq!(
            hive_conditions(&evidence(&report), NOW),
            vec![HiveCondition::WorkersOffModel {
                count: 2,
                model: WorkerModel::Sonnet
            }]
        );
        assert!(
            !HiveCondition::WorkersOffModel {
                count: 2,
                model: WorkerModel::Sonnet
            }
            .pushes(),
            "they switch by themselves when they next start"
        );
        assert_eq!(
            serde_json::to_value(&hive_conditions(&evidence(&report), NOW)[0]).unwrap(),
            serde_json::json!({ "kind": "workers_off_model", "count": 2, "model": "sonnet" })
        );

        let mut older = serde_json::to_value(healthy()).unwrap();
        assert!(older.get("workers_off_model").is_none(), "absent, not null");
        older.as_object_mut().unwrap().remove("workers_off_model");
        let read: HiveHealthReport = serde_json::from_value(older).unwrap();
        assert_eq!(read.workers_off_model, None);
        for nonsense in [
            WorkersOffModel {
                count: 0,
                model: WorkerModel::Sonnet,
            },
            WorkersOffModel {
                count: 1,
                model: WorkerModel::Default,
            },
        ] {
            assert!(
                HiveHealthReport {
                    workers_off_model: Some(nonsense),
                    ..healthy()
                }
                .validate()
                .is_err()
            );
        }
    }

    /// ADR 0169: a member says when an engine-swapping release waits to swap
    /// by itself, and when its automatic swap stopped workers and did not
    /// finish, so its Keeper does not call either one its operator's press.
    #[test]
    fn an_automatic_swap_has_its_own_holds_on_the_wire() {
        for (hold, wire) in [
            (AutoInstallHold::SwapWaitsForRest, "swap_waits_for_rest"),
            (AutoInstallHold::SwapAttempted, "swap_attempted"),
        ] {
            assert_eq!(serde_json::to_value(hold).unwrap(), serde_json::json!(wire));
            assert_eq!(
                serde_json::from_value::<AutoInstallHold>(serde_json::json!(wire)).unwrap(),
                hold
            );
        }
    }
}
