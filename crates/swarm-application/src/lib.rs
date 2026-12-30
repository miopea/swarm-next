/// The question this check raises, and the action that answers it.
///
/// Shared constants rather than three string literals, because the offer, the
/// execution and the loop guard must agree exactly. They did not: the action was
/// offered in two places and executed in none.
/// The reason recorded when the operator assigns a task to one named worker
/// in a shared repository (ADR 0198, Decision 7).
const OPERATOR_PIN_REASON: &str = "chosen by the operator";

/// Why a command card that says nothing of the operator's reasons is refused
/// while Queen grants command cards (ADR 0159), and how to ask instead.
const OPERATOR_ONLY_REQUIRED: &str = "This Hive's operator lets Queen grant command cards (ADR 0158), so a command card must say which of the operator's reasons apply. Ask again with operator_only naming every one that applies: credentials (it creates, sets, rotates, revokes or exposes a password, key, token or secret; authenticating through 1Password without printing one is not this), permissions (it changes a person's access, such as a licence, a role, a conditional access policy or an account), spend_over_25_usd (it may cost more than $25) and irreversible_delete (it deletes or overwrites something that cannot be put back). Send [] only when none does. Naming any reason keeps the card the operator's; name one whenever you are unsure.";

use swarm_domain::{
    Apiary, ApiaryCollapseReadiness, ApiaryHiveCandidate, ApiaryInvitation, ApiaryInvitationBundle,
    ApiaryInvitationId, ApiaryJiraProject, ApiaryJoinCheckState, ApiaryJoinChecks, ApiaryJoinLink,
    ApiaryJoinLinkBundle, ApiaryJoinLinkId, ApiaryJoinLinkPoll, ApiaryJoinReadiness,
    ApiaryKeeperLink, ApiaryMemberSummary, ApiaryTask, DecisionQuestion, DecisionRequest,
    DecisionRequestId, DecisionRequestKind, DecisionUrgency, FederationCatalogAcknowledgement,
    FederationCatalogReadiness, FederationCatalogSnapshot, FederationClaimHandoff,
    FederationClaimHandoffId, FederationClaimId, FederationDepartureOverview,
    FederationDepartureReadiness, FederationDepartureReceipt, FederationJoinAcceptance,
    FederationJoinInvitation, FederationJoinReadiness, FederationJoinSubmission,
    FederationMemberConnection, FederationNodeId, FederationSharedClaim,
    FederationStewardAssistCommand, FederationStewardAssistCommandId, FederationStewardAssistInbox,
    FederationStewardAssistLocalState, FederationStewardAssistOutboxEntry,
    FederationStewardAssistReceipt, FederationStewardAssistRequestId, FederationStewardAssistState,
    FederationStewardTakeoverCommand, FederationStewardTakeoverCommandId,
    FederationStewardTakeoverInbox, FederationStewardTakeoverLeaseId,
    FederationStewardTakeoverLocalState, FederationStewardTakeoverOutboxEntry,
    FederationStewardTakeoverReceipt, FederationStewardTakeoverRelayAuthorization,
    FederationStewardTaskAuditEntry, FederationStewardTaskCommand, FederationStewardTaskCommandId,
    FederationStewardTaskOutboxEntry, FederationStewardTaskReceipt, FederationStewardshipSnapshot,
    FederationSyncCondition, FederationSyncHealth, FederationTaskCommand, FederationTaskCommandId,
    FederationTaskCommandReceipt, FederationTaskOutboxEntry, FederationTaskOutboxStatus,
    FederationTaskPage, FederationTaskSyncStatus, HiveConnectionCard, HiveId, JiraConnectionState,
    JiraProjectBindingId, LocalApiaryContext, LocalApiaryRole, LocalApiaryTaskExecution,
    OperatorId, OperatorPresence, PresenceDeviceClass, PresenceDeviceId, PresenceMode,
    PresenceObservationState, SharedWorkBackend, StewardCapability, Stewardship, StewardshipId,
    Task, TaskActivityActor, TaskId, TaskPriority, TaskState, WorkerId, WorkerProfile, WorkerRole,
    WorkerSessionId, validate_must_not_touch,
};
use swarm_persistence::{
    FollowedApproval, NewDecisionRequest, PARKED_WORK_QUESTION_TITLE, RELEASE_PARKED_WORK_ACTION,
    RefusalWording, RefusedCommand, RefusedCommandFiling, TaskFiling, TaskStore, TaskStoreError,
    UnansweredPrompt,
};
use thiserror::Error;

mod command_scripts;
mod conversation_rotation;
mod must_not_touch;
pub use command_scripts::{MAX_GRANTED_SCRIPT_BYTES, read_script, script_sha256};
pub use conversation_rotation::{QUEEN_CONVERSATION_SECONDS, conversation_due_for_rotation};
pub use must_not_touch::MAX_MUST_NOT_TOUCH_REASON_CHARS;
mod decision_clarification;
mod workspace_correction;
mod workspace_settings;
pub use workspace_settings::WorkspaceSettingsService;
#[cfg(test)]
mod enrollment_tests;
mod native_operator_sources;
pub use native_operator_sources::{NativeAnswerLink, NativeSourceAdmission, NativeSourceReceipt};
mod ops_tickets;
mod queen_review;
mod queue_snapshot;
mod released_tasks;
pub use released_tasks::{
    is_release_tag, release_carrying_every_commit, release_deployment_reference,
};
mod support;
mod support_submission;
mod task_block;
mod task_importance;
mod task_intake;
pub use ops_tickets::{OpsTicketError, OpsTicketProgress, OpsTicketService};
pub use queue_snapshot::{
    PendingDecisionOverlap, PendingDecisionOverlapSnapshot, QueenQueueSnapshot,
};
pub use support::{SupportService, SupportServiceError};
pub use support_submission::{HiveSupportService, HiveSupportServiceError, SupportDestination};
pub use task_intake::IntakeRequest;

/// A worker's question refused for night watch (ADR 0310): what the night
/// holds, and whether Swarm blocked the worker's task on its own card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NightQuestionRefusal {
    pub night: swarm_persistence::NightQuestion,
    pub blocked: bool,
}

/// The durable agent identity resolved before an application command is invoked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentPrincipal {
    pub worker_id: WorkerId,
    pub role: WorkerRole,
    pub active_session_id: Option<WorkerSessionId>,
}

impl From<&WorkerProfile> for AgentPrincipal {
    fn from(profile: &WorkerProfile) -> Self {
        Self {
            worker_id: profile.id,
            role: profile.role,
            active_session_id: profile.active_session_id,
        }
    }
}

#[derive(Clone)]
pub struct TaskService {
    store: TaskStore,
}

/// Coordinates the local side of Apiary membership. Adapter evidence is typed
/// input; sealed readiness and durable membership remain domain/store owned.
#[derive(Clone)]
pub struct ApiaryService {
    store: TaskStore,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApiaryInvitationOverview {
    pub invitation: ApiaryInvitation,
    pub apiary: Apiary,
    pub readiness: ApiaryJoinReadiness,
    pub jira_connection: JiraConnectionState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApiaryHiveCandidateOverview {
    pub candidate: ApiaryHiveCandidate,
    pub invitation_pending: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FederationJoinInvitationOverview {
    pub invitation: FederationJoinInvitation,
    pub readiness: FederationJoinReadiness,
}

/// The title every fleet-version raise carries.
///
/// ⚠️ ONE TITLE FOR ALL OF THEM, ON PURPOSE. A title per Hive would mean a
/// separate card per member the moment a release cuts, which is a pile rather
/// than a signal — and the pile is what gets dismissed wholesale. The card
/// names the Hives in its summary instead, and it is the dedup key.
const FLEET_BEHIND_QUESTION_TITLE: &str = "Hives are behind the current release";

/// What a "Hives are behind" raise was raised for: the release and exactly which
/// Hives. Recorded on the raise so the same question is not asked twice (ADR 0110).
fn fleet_raise_key(expected: &str, raised: &[&swarm_persistence::HiveVersionStanding]) -> String {
    let mut behind = raised
        .iter()
        .map(|hive| hive.identity.hive_id.to_string())
        .collect::<Vec<_>>();
    behind.sort();
    format!("Raised for {expected}: {}", behind.join(", "))
}

/// The Hives a "Hives are behind" raise named, read from its key line: for
/// `release` only, when one is given.
fn fleet_raised_hives(evidence: &str, release: Option<&str>) -> Vec<String> {
    evidence
        .lines()
        .filter_map(|line| line.strip_prefix("Raised for "))
        .filter_map(|rest| rest.split_once(": "))
        .filter(|(raised_for, _)| release.is_none_or(|release| *raised_for == release))
        .flat_map(|(_, hives)| hives.split(", ").map(str::to_owned))
        .collect()
}

/// The most Hives one "Hives are behind" card names. Each costs its card up to
/// about 440 bytes of evidence, which is capped at ten thousand.
const MAX_HIVES_PER_FLEET_RAISE: usize = 16;

/// The Hives one "Hives are behind" card asks about: raised, and not already
/// answered about for this release.
///
/// ⚠️ AT MOST SIXTEEN. A card's evidence is capped and one too big is refused,
/// so an Apiary with every Hive behind at once would raise nothing. The rest
/// are not answered about, so each is asked about once this card is.
fn fleet_card_hives<'a>(
    raised: Vec<&'a swarm_persistence::HiveVersionStanding>,
    answered: &std::collections::HashSet<String>,
) -> Vec<&'a swarm_persistence::HiveVersionStanding> {
    raised
        .into_iter()
        .filter(|hive| !answered.contains(&hive.identity.hive_id.to_string()))
        .take(MAX_HIVES_PER_FLEET_RAISE)
        .collect()
}

/// What a "Hives are behind" card says first: how many, which, and who can act.
///
/// ⚠️ THE SUMMARY IS CAPPED, AND AN OVERSIZED ONE IS NOT A LONG CARD: IT IS NO
/// CARD. The raise is refused and only a log line says so; one line per Hive
/// went over at four Hives. So it names Hives, as many as fit, and the
/// evidence carries each in full.
fn fleet_raise_summary(expected: &str, names: &[String]) -> String {
    let said = |list: &str| {
        format!(
            "{} Hive(s) in touch are still behind {expected} after the grace window: \
             {list}. The Keeper cannot install on a member; its operator can, from its \
             Updates card.",
            names.len()
        )
    };
    (1..=names.len())
        .rev()
        .map(|shown| match names.len() - shown {
            0 => said(&names.join(", ")),
            rest => said(&format!("{} and {rest} more", names[..shown].join(", "))),
        })
        .find(|summary| summary.len() <= swarm_domain::MAX_DECISION_SUMMARY_BYTES)
        .unwrap_or_else(|| said(&format!("{} Hives", names.len())))
}

/// The line a Hive-fault raise carries in its evidence: which Hive, which
/// fault, and since when. It is the dedup key: one raise per fault episode.
fn hive_fault_key(hive: swarm_domain::HiveId, fault: &str, since: i64) -> String {
    format!("Hive fault: {hive} {fault} since {since}")
}

/// What a raise says about one fault on one Hive: its title, what is wrong,
/// and the first thing to do.
fn hive_fault_words(
    hive_name: &str,
    condition: &swarm_domain::HiveCondition,
    now: i64,
) -> Option<(String, String, &'static str)> {
    use swarm_domain::HiveCondition;
    match condition {
        HiveCondition::FailingSync {
            step,
            last_success_at,
            ..
        } => Some((
            format!(
                "{hive_name}: Apiary sync failing{}",
                step.as_ref()
                    .map(|step| format!(" at {step}"))
                    .unwrap_or_default()
            ),
            format!(
                "{hive_name} has not finished a sync with this Keeper {}. It retries by \
                 itself, so this has not fixed itself. Its log says why.",
                last_success_at.map_or_else(
                    || "since it joined".to_owned(),
                    |at| format!("in {}", span(now.saturating_sub(at)))
                )
            ),
            "Open its logs",
        )),
        HiveCondition::EngineUpdateFailing => Some((
            format!("{hive_name}: worker engine update failing"),
            format!(
                "{hive_name} has a newer worker engine waiting, and its last attempt to swap \
                 to one did not finish. Its workers keep running on the old engine meanwhile."
            ),
            "Open its logs",
        )),
        HiveCondition::LowDisk {
            lowest_available_bytes,
            critical: true,
        } => Some((
            format!("{hive_name}: disk about to run out"),
            format!(
                "{hive_name} has {} free on its fullest disk, under 512 MiB. Work there may \
                 start failing until its operator frees space.",
                lowest_available_bytes.map_or_else(
                    || "almost nothing".to_owned(),
                    |bytes| format!("{} MiB", bytes / (1024 * 1024))
                )
            ),
            "Tell its operator",
        )),
        _ => None,
    }
}

/// A length of time, in the largest unit that reads naturally.
fn span(seconds: i64) -> String {
    if seconds < 7_200 {
        format!("{} minutes", seconds / 60)
    } else if seconds < 172_800 {
        format!("{} hours", seconds / 3_600)
    } else {
        format!("{} days", seconds / 86_400)
    }
}

impl ApiaryService {
    /// Pushes the Keeper about a member Hive's faults, one raise per fault, and
    /// withdraws each raise when its fault clears (ADR 0114).
    ///
    /// Faults are failing sync that retrying has not fixed, an engine update
    /// that will not apply, and disk about to run out. Schema behind is raised
    /// already, by "Hives are behind". A quiet Hive is never raised, and its
    /// faults are left as they are: going quiet is not getting better.
    ///
    /// ⚠️ ONE PER FAULT EPISODE. An answered raise holds while its fault lasts;
    /// a fault that clears and returns is a new episode and is raised again.
    /// The operator's standing complaint is a card that keeps coming back
    /// after it has been dealt with.
    ///
    /// ⚠️ EVENT-DRIVEN, as `raise_hives_left_behind` is: run when a member
    /// reports and when the fleet's health is read, never on a timer of its own.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn raise_hive_faults(&self, now: i64, keeper_build: &str) -> Result<(), ApplicationError> {
        let members = self
            .members()?
            .into_iter()
            .filter(|member| {
                !member.is_local && member.role == swarm_domain::LocalApiaryRole::Member
            })
            .collect::<Vec<_>>();
        let fleet = self.fleet_health(now, keeper_build)?;
        let quiet = |hive: swarm_domain::HiveId| {
            fleet.iter().any(|(id, conditions)| {
                *id == hive
                    && conditions.iter().any(|condition| {
                        matches!(condition, swarm_domain::HiveCondition::Quiet { .. })
                    })
            })
        };
        let faulted = fleet
            .iter()
            .flat_map(|(hive, conditions)| {
                conditions
                    .iter()
                    .filter(|condition| condition.pushes())
                    .map(move |condition| (*hive, condition))
            })
            .collect::<Vec<_>>();
        let asked = self.store.raises_with_evidence_line("Hive fault: ")?;

        for (hive, fault, since) in self.store.hive_fault_episodes()? {
            // ⚠️ CLEARED ONLY WHEN IT IS GONE, NOT WHEN IT STOPS PUSHING. A disk
            // hovering at the line would otherwise open and close an episode on
            // every report, and each would push: the threshold alarm ADR 0058
            // refuses. Raised below 512 MiB, it holds until the disk is back
            // above 2 GiB; a sync failure holds until a sync gets through.
            let still = fleet.iter().any(|(id, conditions)| {
                *id == hive && conditions.iter().any(|condition| condition.key() == fault)
            });
            let member = members.iter().any(|member| member.hive_id == hive);
            if still || (member && quiet(hive)) {
                continue;
            }
            self.store.close_hive_fault_episode(hive, &fault)?;
            let key = hive_fault_key(hive, &fault, since);
            for request in asked.iter().filter(|request| {
                request.state == swarm_domain::DecisionRequestState::Pending
                    && request.evidence.lines().any(|line| line == key)
            }) {
                if let Err(error) = self.store.withdraw_decision_request(
                    request.id,
                    request.requesting_worker_id,
                    if member {
                        "It cleared by itself."
                    } else {
                        "The Hive left the Apiary."
                    },
                ) {
                    tracing::warn!(message = %error, decision = %request.id, "a cleared Hive fault could not be withdrawn");
                }
            }
        }

        for (hive, condition) in faulted {
            let name = members
                .iter()
                .find(|member| member.hive_id == hive)
                .map_or_else(|| hive.to_string(), |member| member.hive_name.clone());
            self.raise_hive_fault(hive, &name, condition, &asked, now)?;
        }
        Ok(())
    }

    /// Raises one fault on one Hive, unless this episode of it was already
    /// raised: pending, or answered. A withdrawn raise was this key's episode
    /// ending, so it never stands in the way of the next.
    fn raise_hive_fault(
        &self,
        hive: swarm_domain::HiveId,
        name: &str,
        condition: &swarm_domain::HiveCondition,
        asked: &[swarm_persistence::RaiseRecord],
        now: i64,
    ) -> Result<(), ApplicationError> {
        let since = self
            .store
            .open_hive_fault_episode(hive, condition.key(), now)?;
        let key = hive_fault_key(hive, condition.key(), since);
        if asked.iter().any(|request| {
            request.state != swarm_domain::DecisionRequestState::Withdrawn
                && request.evidence.lines().any(|line| line == key)
        }) {
            return Ok(());
        }
        let Some((title, summary, first_step)) = hive_fault_words(name, condition, now) else {
            return Ok(());
        };
        let Ok(Some(queen)) = self.store.queen_worker_id() else {
            tracing::warn!(%hive, fault = condition.key(), "a Hive has a fault and there is no Queen to raise it to");
            return Ok(());
        };
        if let Err(error) = self.store.create_decision_request(&NewDecisionRequest {
            requesting_worker_id: queen,
            task_id: None,
            kind: DecisionRequestKind::Input,
            urgency: DecisionUrgency::Normal,
            title: &title,
            summary: &summary,
            reason: "A fault on a member Hive is invisible from the Keeper unless it is \
                     raised; on 2026-10-01 one was found only by reading logs.",
            risk: "Left alone, the Hive stops taking part in the Apiary, or stops working.",
            evidence: &format!("{summary}\n\n{key}"),
            suggested_action: first_step,
            allowed_actions: &[first_step.to_owned(), "Leave it for now".to_owned()],
            operator_actions: &[first_step.to_owned()],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        }) {
            tracing::warn!(message = %error, %hive, fault = condition.key(), "a Hive fault could not be raised");
        }
        Ok(())
    }

    /// Raises the Hives that have fallen behind, and withdraws the raise once
    /// they catch up.
    ///
    /// Returns the report it judged, so a caller can surface the same numbers
    /// it acted on rather than reading them again and possibly differing.
    ///
    /// ⚠️ EVENT-DRIVEN, NOT TIMED. This runs when the answer can actually have
    /// changed — a member reported, or a new release appeared — rather than on
    /// a repeating timer, because a periodic sweep would be a background task to
    /// own and bound for no gain over the moments that already exist.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn raise_hives_left_behind(
        &self,
        now: i64,
        keeper_build: &str,
    ) -> Result<swarm_persistence::FleetVersionReport, ApplicationError> {
        let report = self.store.fleet_version_report(now, keeper_build)?;
        let raised = report.raised();
        let asked = self.store.raises_titled(FLEET_BEHIND_QUESTION_TITLE)?;
        let open = self.withdraw_settled_fleet_raises(&asked, &report);
        // Already asked, and still true. Asking again would be the loop.
        if open > 0 {
            return Ok(report);
        }
        let expected = report
            .expected_release
            .as_ref()
            .map_or("an unknown release", |(version, _)| version.as_str());
        // ⚠️ AN ANSWER HOLDS UNTIL SOMETHING NEW HAPPENS. Only a PENDING raise
        // used to hold the next one back, so answering it — even "Leave them
        // behind for now" — let the next check ask the same thing again: eleven
        // times for one Hive in four days, and the operator's "the needs you
        // keeps asking me about updating hives". A newer release is a new
        // question; the same one is not (ADR 0110).
        //
        // ⚠️ AND IT HOLDS FOR EVERY HIVE IT NAMED. Keyed on the exact set, one
        // Hive catching up made the rest a new set: Simply Bee-rilliant was asked
        // about twice for 1.17.4, answered both times, with a third due once
        // Honeysuckle caught up. A Hive answered about for this release is not
        // asked about again; only one that was not is.
        let answered = asked
            .iter()
            .filter(|request| request.state == swarm_domain::DecisionRequestState::Resolved)
            .flat_map(|request| fleet_raised_hives(&request.evidence, Some(expected)))
            .collect::<std::collections::HashSet<_>>();
        let unasked = fleet_card_hives(raised, &answered);
        if unasked.is_empty() {
            return Ok(report);
        }
        let raised_for = fleet_raise_key(expected, &unasked);
        let Ok(Some(queen)) = self.store.queen_worker_id() else {
            tracing::warn!(
                behind = unasked.len(),
                "Hives are behind and there is no Queen to raise it to"
            );
            return Ok(report);
        };
        let (names, listed) = self.fleet_card_words(&unasked, now);
        let summary = fleet_raise_summary(expected, &names);
        // ⚠️ ONLY ANSWERS SWARM CAN CARRY OUT. "Update them" was answered eleven
        // times and nothing could act on it: Queen made it a worker task whose
        // only possible outcome was reading state. Telling the operator is the
        // operator's to do, so it is marked as theirs, as a Hive fault's is.
        let (tell, leave) = if unasked.len() == 1 {
            ("Tell its operator", "Leave it for now")
        } else {
            ("Tell their operators", "Leave them for now")
        };
        if let Err(error) = self.store.create_decision_request(&NewDecisionRequest {
            requesting_worker_id: queen,
            task_id: None,
            kind: DecisionRequestKind::Input,
            urgency: DecisionUrgency::Normal,
            title: FLEET_BEHIND_QUESTION_TITLE,
            summary: &summary,
            reason: "A Hive left on an old build stops being evidence about what \
                     gets released, which is the point of running it.",
            risk: "This Hive sat wedged on a stale build for roughly a day in \
                   September and every screen that could have said so showed a \
                   version and nothing else.",
            evidence: &format!("{summary}\n{listed}\n\n{raised_for}"),
            suggested_action: tell,
            allowed_actions: &[tell.to_owned(), leave.to_owned()],
            operator_actions: &[tell.to_owned()],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        }) {
            tracing::warn!(
                message = %error,
                behind = unasked.len(),
                "Hives are behind and the raise could not be recorded"
            );
        }
        Ok(report)
    }

    /// Withdraws each open "Hives are behind" card that no Hive it names is
    /// still raised for, and returns how many stay open.
    fn withdraw_settled_fleet_raises(
        &self,
        asked: &[swarm_persistence::RaiseRecord],
        report: &swarm_persistence::FleetVersionReport,
    ) -> usize {
        // ⚠️ THE CARD MUST GO AWAY BY ITSELF. The operator's standing complaint
        // about this machinery is a card that keeps coming back after being
        // dealt with. A Hive that upgraded has answered the question, and
        // leaving the card up would make catching up look like nothing
        // happened. So does one that went quiet: the roster says Quiet, and a
        // card about a switched-off machine is not a question (ADR 0110 §5).
        let raised = report.raised();
        let mut open = 0;
        for request in asked
            .iter()
            .filter(|request| request.state == swarm_domain::DecisionRequestState::Pending)
        {
            let named = fleet_raised_hives(&request.evidence, None);
            if raised
                .iter()
                .any(|hive| named.contains(&hive.identity.hive_id.to_string()))
            {
                open += 1;
                continue;
            }
            let caught_up = named.iter().all(|named| {
                report.hives.iter().any(|hive| {
                    hive.identity.hive_id.to_string() == *named && !hive.standing.raises()
                })
            });
            if let Err(error) = self.store.withdraw_decision_request(
                request.id,
                request.requesting_worker_id,
                if caught_up {
                    "Every Hive it named has caught up."
                } else {
                    "No Hive it named is still behind and in touch. Each caught up or \
                     went quiet, and the roster shows a quiet Hive."
                },
            ) {
                tracing::warn!(
                    message = %error,
                    decision = %request.id,
                    "a fleet raise with nothing left to ask could not be withdrawn"
                );
            }
        }
        open
    }

    /// Each Hive one card names, by name, and its full line for the evidence.
    fn fleet_card_words(
        &self,
        unasked: &[&swarm_persistence::HiveVersionStanding],
        now: i64,
    ) -> (Vec<String>, String) {
        // Names only, so a lookup that fails costs the card its names and not
        // the card.
        let members = self.members().unwrap_or_default();
        let member = |hive: &swarm_persistence::HiveVersionStanding| {
            members
                .iter()
                .find(|member| member.hive_id == hive.identity.hive_id)
        };
        let listed = unasked
            .iter()
            .map(|hive| {
                format!(
                    "- {} ({}), operator {}: runs {} (schema {}), in touch for {}: {:?}",
                    member(hive).map_or("A Hive", |member| member.hive_name.as_str()),
                    hive.identity.hive_id,
                    member(hive).map_or("unknown", |member| member.operator_display_name.as_str()),
                    hive.swarm_version,
                    hive.database_schema_version,
                    span(now.saturating_sub(hive.in_touch_since.unwrap_or(now))),
                    hive.standing
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let names = unasked
            .iter()
            .map(|hive| {
                member(hive).map_or_else(
                    || hive.identity.hive_id.to_string(),
                    |member| member.hive_name.clone(),
                )
            })
            .collect::<Vec<_>>();
        (names, listed)
    }

    /// Exchanges an authenticated member's signed public profile for a signed
    /// full directory. A retry after response loss does not duplicate changes.
    /// Also returns whether the profile changed, so an identical exchange —
    /// which every member makes on every pass — announces nothing.
    ///
    /// # Errors
    /// Rejects invalid member credentials, signatures, revisions or storage.
    pub fn exchange_federation_directory(
        &self,
        credential: &str,
        update: &swarm_domain::FederationProfileUpdate,
        now: i64,
    ) -> Result<(swarm_domain::FederationDirectorySnapshot, bool), ApplicationError> {
        let changed = self
            .store
            .accept_federation_public_profile(credential, update, now)?;
        let directory = self.store.signed_federation_directory(credential, now)?;
        Ok((directory, changed))
    }

    /// Keeper signing the current policy body for one authenticated member.
    ///
    /// # Errors
    /// Rejects invalid credentials and unavailable storage.
    pub fn signed_apiary_policy(
        &self,
        credential: &str,
        now: i64,
    ) -> Result<swarm_domain::ApiaryPolicySnapshot, ApplicationError> {
        self.store
            .signed_apiary_policy(credential, now)
            .map_err(Into::into)
    }

    /// A member verifying and storing the Apiary's current defaults.
    ///
    /// # Errors
    /// Rejects non-members, bad signatures, wrong scope and expired snapshots.
    pub fn apply_apiary_policy(
        &self,
        snapshot: &swarm_domain::ApiaryPolicySnapshot,
        now: i64,
    ) -> Result<bool, ApplicationError> {
        let changed = self.store.apply_apiary_policy(snapshot, now)?;
        self.enforce_required_policy(now)?;
        Ok(changed)
    }

    /// The Keeper's required settings and the revision they are, or `None` when
    /// this Hive keeps no Apiary.
    ///
    /// # Errors
    /// Returns storage failures.
    pub fn keeper_policy(
        &self,
    ) -> Result<Option<(u64, Vec<swarm_domain::ApiaryPolicySetting>)>, ApplicationError> {
        let Some(revision) = self.store.apiary_policy_revision()? else {
            return Ok(None);
        };
        Ok(Some((revision, self.store.apiary_policy_settings()?)))
    }

    /// The Keeper replacing what its Apiary requires. Callers validate the
    /// settings against [`swarm_domain::validate_required_settings`] first, so a
    /// refusal can say which setting and why.
    ///
    /// # Errors
    /// Rejects a non-Keeper and forbidden or invalid settings.
    pub fn require_policy_settings(
        &self,
        settings: &[swarm_domain::ApiaryPolicySetting],
        now: i64,
    ) -> Result<u64, ApplicationError> {
        self.store
            .set_apiary_policy_settings(settings, now)
            .map_err(Into::into)
    }

    /// Every member Hive with a required setting not in effect, and why.
    ///
    /// ⚠️ ONLY THE HIVES WITH SOMETHING TO FIX. A compliant Hive is absent, per
    /// the operator's rule against data nobody acts on.
    ///
    /// # Errors
    /// Returns storage failures.
    pub fn policy_gaps(
        &self,
    ) -> Result<Vec<(swarm_domain::HiveId, Vec<swarm_domain::PolicyGap>)>, ApplicationError> {
        let Some((revision, required)) = self.keeper_policy()? else {
            return Ok(Vec::new());
        };
        if required.is_empty() {
            return Ok(Vec::new());
        }
        let reports = self.store.federation_hive_capabilities()?;
        let mut gaps = Vec::new();
        for member in self.members()? {
            if member.is_local || member.role != swarm_domain::LocalApiaryRole::Member {
                continue;
            }
            let report = reports
                .iter()
                .find(|report| report.payload.identity.hive_id == member.hive_id);
            let found = swarm_domain::policy_gaps(
                &required,
                revision,
                report.map(|report| swarm_domain::ReportedPolicy {
                    revision: report.payload.policy_revision,
                    applied: &report.payload.applied_policy,
                    version: &report.payload.swarm_version,
                }),
            );
            if !found.is_empty() {
                gaps.push((member.hive_id, found));
            }
        }
        Ok(gaps)
    }

    /// Everything wrong with each member Hive, worst first (ADR 0114). A Hive
    /// with nothing wrong is absent, so a healthy fleet is an empty list.
    ///
    /// # Errors
    /// Returns storage failures and corrupt stored reports.
    pub fn fleet_health(
        &self,
        now: i64,
        keeper_build: &str,
    ) -> Result<Vec<(swarm_domain::HiveId, Vec<swarm_domain::HiveCondition>)>, ApplicationError>
    {
        let versions = self.store.fleet_version_report(now, keeper_build)?;
        let reports = self.store.apiary_hive_health()?;
        let mut fleet = Vec::new();
        for member in self.members()? {
            if member.is_local || member.role != swarm_domain::LocalApiaryRole::Member {
                continue;
            }
            let version = versions
                .hives
                .iter()
                .find(|hive| hive.identity.hive_id == member.hive_id)
                .map(|hive| (hive.standing, hive.swarm_version.as_str()));
            let health = reports
                .iter()
                .find(|stored| stored.hive_id == member.hive_id)
                .map(|stored| &stored.report);
            let found = swarm_domain::hive_conditions(
                &swarm_domain::HiveHealthEvidence {
                    last_contact_at: member.last_contact_at,
                    in_touch_since: swarm_domain::in_touch_since(
                        &self.store.member_contact_history(member.hive_id, now)?,
                        member.last_contact_at,
                        now,
                    ),
                    version,
                    health,
                },
                now,
            );
            if !found.is_empty() {
                fleet.push((member.hive_id, found));
            }
        }
        Ok(fleet)
    }

    /// A member telling its Keeper how it is (ADR 0114).
    ///
    /// # Errors
    /// Rejects an invalid credential or report, and storage failures.
    pub fn accept_hive_health(
        &self,
        credential: &str,
        report: &swarm_domain::HiveHealthReport,
        now: i64,
    ) -> Result<swarm_domain::HiveId, ApplicationError> {
        self.store
            .accept_hive_health(credential, report, now)
            .map_err(Into::into)
    }

    /// When one member reached this Keeper over the last day, in five-minute
    /// slots (ADR 0114).
    ///
    /// # Errors
    /// Returns storage failures.
    pub fn member_contact_history(
        &self,
        hive: swarm_domain::HiveId,
        now: i64,
    ) -> Result<Vec<i64>, ApplicationError> {
        self.store
            .member_contact_history(hive, now)
            .map_err(Into::into)
    }

    /// A member putting its Apiary's required settings into effect (ADR 0113),
    /// and recording that it has, so its Keeper can see them in effect.
    ///
    /// ⚠️ IN EFFECT AT READ TIME, RECORDED HERE. A required setting overrides
    /// this Hive's own choice wherever that choice is read, without rewriting
    /// it — so when the Apiary stops requiring it, the operator's own choice is
    /// still there. What this records is the fact the Keeper reads; a setting
    /// this release cannot apply is never recorded, and shows to the Keeper as
    /// "its release can't apply this".
    ///
    /// # Errors
    /// Returns storage failures.
    pub fn enforce_required_policy(&self, now: i64) -> Result<(), ApplicationError> {
        let received = self.store.received_policy_settings()?;
        // Only what the member applies to itself; the Keeper enforces the rest
        // at its own door, so recording those here would claim a fact nobody
        // made true on this Hive.
        for setting in swarm_domain::RequiredSetting::ALL
            .into_iter()
            .filter(|setting| setting.enforced_by() == swarm_domain::PolicyEnforcer::Member)
        {
            match received
                .iter()
                .find(|candidate| candidate.key == setting.key())
                .filter(|candidate| setting.accepts(&candidate.value))
            {
                // Night Watch hours run in this Hive's own time zone; without
                // one they are not in effect, and saying so is the truth the
                // Keeper needs (ADR 0113).
                Some(_)
                    if setting == swarm_domain::RequiredSetting::NightWatchHours
                        && !self.store.has_night_watch_time_zone()? =>
                {
                    self.store.clear_local_policy_setting(setting.key())?;
                }
                // Terminal history is kept by the terminal host, which says what
                // it is using; until it says the required days, they are not in
                // effect, whatever this API has asked for (ADR 0118).
                Some(_)
                    if setting == swarm_domain::RequiredSetting::TerminalHistoryDays
                        && !self.store.terminal_history()?.in_effect =>
                {
                    self.store.clear_local_policy_setting(setting.key())?;
                }
                Some(required) => self.store.record_local_policy_setting(required, now)?,
                None => self.store.clear_local_policy_setting(setting.key())?,
            }
        }
        Ok(())
    }

    /// The settings this member's Apiary requires and this release applies.
    ///
    /// # Errors
    /// Returns storage failures.
    pub fn required_settings(
        &self,
    ) -> Result<Vec<swarm_domain::ApiaryPolicySetting>, ApplicationError> {
        Ok(self
            .store
            .received_policy_settings()?
            .into_iter()
            .filter(|setting| {
                swarm_domain::RequiredSetting::from_key(&setting.key)
                    .is_some_and(|known| known.accepts(&setting.value))
            })
            .collect())
    }

    /// What this member's Apiary requires of an on/off setting, if anything.
    ///
    /// # Errors
    /// Returns storage failures.
    pub fn required_switch(
        &self,
        setting: swarm_domain::RequiredSetting,
    ) -> Result<Option<bool>, ApplicationError> {
        Ok(swarm_domain::required_switch(
            &self.store.received_policy_settings()?,
            setting,
        ))
    }

    /// Where this member stands against the Apiary's defaults.
    ///
    /// # Errors
    /// Returns corrupt stored evidence rather than a false convergence.
    pub fn local_policy_convergence(
        &self,
    ) -> Result<swarm_persistence::PolicyConvergence, ApplicationError> {
        self.store.local_policy_convergence().map_err(Into::into)
    }

    /// The Apiary this Hive belongs to, if any.
    ///
    /// # Errors
    /// Returns storage failures; a personal Hive is `None` rather than an error.
    pub fn local_apiary_id(&self) -> Result<Option<swarm_domain::ApiaryId>, ApplicationError> {
        Ok(self.store.local_hive_identity()?.hive.apiary_id)
    }

    /// The Apiary one authenticated member node belongs to.
    ///
    /// # Errors
    /// Rejects malformed, unknown and expired credentials.
    pub fn authenticated_member_apiary(
        &self,
        credential: &str,
        now: i64,
    ) -> Result<swarm_domain::ApiaryId, ApplicationError> {
        self.store
            .authenticated_member_apiary(credential, now)
            .map_err(Into::into)
    }

    /// The Hive one authenticated member node speaks for.
    ///
    /// # Errors
    /// Rejects malformed, unknown and expired credentials.
    pub fn authenticated_member_hive(
        &self,
        credential: &str,
        now: i64,
    ) -> Result<swarm_domain::HiveId, ApplicationError> {
        self.store
            .authenticated_member_hive(credential, now)
            .map(|(_, hive)| hive)
            .map_err(Into::into)
    }

    /// Keeper accepting one authenticated member's capability report.
    ///
    /// # Errors
    /// Rejects invalid member credentials, signatures, revisions or storage.
    pub fn accept_hive_capability(
        &self,
        credential: &str,
        update: &swarm_domain::HiveCapabilityUpdate,
        now: i64,
    ) -> Result<bool, ApplicationError> {
        self.store
            .accept_hive_capability(credential, update, now)
            .map_err(Into::into)
    }

    /// Seals this Hive's derived capability into one signed report.
    ///
    /// The workers are derived by the caller, because resolving a repository
    /// remote means reading git and that is not database state.
    ///
    /// # Errors
    /// Rejects non-members, invalid input and unavailable storage.
    pub fn seal_local_hive_capability(
        &self,
        workers: &[swarm_domain::HiveCapabilityWorker],
        workers_truncated: bool,
        swarm_version: &str,
        database_schema_version: i64,
        now: i64,
    ) -> Result<swarm_domain::HiveCapabilityUpdate, ApplicationError> {
        self.store
            .seal_local_hive_capability(
                workers,
                workers_truncated,
                swarm_version,
                database_schema_version,
                now,
            )
            .map_err(Into::into)
    }

    /// The fleet's capability as this Hive holds it.
    ///
    /// # Errors
    /// Returns corrupt stored evidence rather than a partial fleet.
    pub fn federation_hive_capabilities(
        &self,
    ) -> Result<Vec<swarm_persistence::StoredHiveCapability>, ApplicationError> {
        self.store
            .federation_hive_capabilities()
            .map_err(Into::into)
    }

    /// Prepares the latest local profile for its current membership.
    ///
    /// # Errors
    /// Rejects missing membership, invalid profile or unavailable storage.
    pub fn signed_local_profile(
        &self,
        now: i64,
    ) -> Result<swarm_domain::FederationProfileUpdate, ApplicationError> {
        self.store
            .signed_local_profile_update(now)
            .map_err(Into::into)
    }

    /// Verifies and saves the directory without granting local authority.
    ///
    /// # Errors
    /// Rejects invalid signatures, scope, revisions or unavailable storage.
    pub fn apply_directory(
        &self,
        snapshot: &swarm_domain::FederationDirectorySnapshot,
        now: i64,
    ) -> Result<bool, ApplicationError> {
        self.store
            .apply_federation_directory(snapshot, now)
            .map_err(Into::into)
    }

    /// Reads the last verified member directory with its freshness metadata.
    ///
    /// # Errors
    /// Rejects missing membership or corrupt/unavailable storage.
    pub fn local_directory(
        &self,
    ) -> Result<Option<swarm_domain::FederationDirectoryPayload>, ApplicationError> {
        self.store.local_federation_directory().map_err(Into::into)
    }

    #[must_use]
    pub const fn new(store: TaskStore) -> Self {
        Self { store }
    }

    /// Authenticates a joined member node and returns its Keeper-signed public
    /// promoted-project catalog. No Jira or membership state is mutated.
    ///
    /// # Errors
    /// Rejects invalid or expired member credentials, non-Keepers, identity
    /// drift, and unavailable persistence.
    pub fn federation_catalog(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<FederationCatalogSnapshot, ApplicationError> {
        self.store
            .signed_federation_catalog(node_credential, now)
            .map_err(Into::into)
    }

    /// Returns only the authenticated Member operator's current Steward scope.
    ///
    /// # Errors
    /// Rejects invalid credentials, non-Keepers, malformed grants, and unavailable persistence.
    pub fn federation_stewardship(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<FederationStewardshipSnapshot, ApplicationError> {
        self.store
            .federation_stewardship_snapshot(node_credential, now)
            .map_err(Into::into)
    }

    /// Replaces the Member's local Keeper-confirmed Steward projection.
    ///
    /// # Errors
    /// Rejects foreign, malformed, or incompatible snapshots and unavailable persistence.
    pub fn apply_federation_stewardship(
        &self,
        snapshot: &FederationStewardshipSnapshot,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .apply_federation_stewardship_snapshot(snapshot, now)
            .map_err(Into::into)
    }

    /// Returns the last Keeper-confirmed local Steward projection.
    ///
    /// # Errors
    /// Returns an error when the projection is corrupt or unavailable.
    pub fn local_federation_stewardship(
        &self,
    ) -> Result<Option<FederationStewardshipSnapshot>, ApplicationError> {
        self.store
            .local_federation_stewardship_snapshot()
            .map_err(Into::into)
    }

    /// Applies one authenticated, retry-stable Steward task command on Keeper.
    ///
    /// # Errors
    /// Returns authorization, validation, conflict, bound, or persistence errors.
    pub fn apply_federation_steward_task_command(
        &self,
        node_credential: &str,
        command: &FederationStewardTaskCommand,
        now: i64,
    ) -> Result<FederationStewardTaskReceipt, ApplicationError> {
        self.store
            .apply_federation_steward_task_command(node_credential, command, now)
            .map_err(Into::into)
    }

    /// Queues one offline-safe Steward task for an explicitly managed Hive.
    ///
    /// # Errors
    /// Returns scope, validation, outbox-bound, role, or persistence errors.
    pub fn queue_federation_steward_task(
        &self,
        target_hive_id: HiveId,
        title: &str,
        description: &str,
        priority: TaskPriority,
        now: i64,
    ) -> Result<FederationStewardTaskOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_task(target_hive_id, title, description, priority, now)
            .map_err(Into::into)
    }

    /// Returns one bounded batch of queued Steward commands.
    ///
    /// # Errors
    /// Returns invalid-bound or persistence errors.
    pub fn pending_federation_steward_tasks(
        &self,
        limit: usize,
    ) -> Result<Vec<FederationStewardTaskOutboxEntry>, ApplicationError> {
        self.store
            .pending_federation_steward_tasks(limit)
            .map_err(Into::into)
    }

    /// Records one outbound Steward command attempt.
    ///
    /// # Errors
    /// Returns role, validation, missing-command, or persistence errors.
    pub fn record_federation_steward_task_attempt(
        &self,
        command_id: FederationStewardTaskCommandId,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .record_federation_steward_task_attempt(command_id, now)
            .map_err(Into::into)
    }

    /// Applies one exact Keeper receipt to the local outbox.
    ///
    /// # Errors
    /// Returns receipt conflict, validation, role, or persistence errors.
    pub fn apply_federation_steward_task_receipt(
        &self,
        receipt: &FederationStewardTaskReceipt,
        now: i64,
    ) -> Result<FederationStewardTaskOutboxEntry, ApplicationError> {
        self.store
            .apply_federation_steward_task_receipt(receipt, now)
            .map_err(Into::into)
    }

    /// Returns recent local Steward command delivery evidence.
    ///
    /// # Errors
    /// Returns corrupt-record or persistence errors.
    pub fn federation_steward_task_outbox(
        &self,
    ) -> Result<Vec<FederationStewardTaskOutboxEntry>, ApplicationError> {
        self.store
            .list_federation_steward_task_outbox()
            .map_err(Into::into)
    }

    /// Returns recent Keeper-side audit evidence for guarded Steward task
    /// routing.
    ///
    /// # Errors
    /// Returns role, bound, corrupt-record, or persistence errors.
    pub fn federation_steward_task_audit(
        &self,
        limit: usize,
    ) -> Result<Vec<FederationStewardTaskAuditEntry>, ApplicationError> {
        self.store
            .list_federation_steward_task_audit(limit)
            .map_err(Into::into)
    }

    /// Applies one authenticated, retry-stable Steward assistance command on Keeper.
    ///
    /// # Errors
    /// Returns authentication, authorization, validation, or persistence errors.
    pub fn apply_federation_steward_assist_command(
        &self,
        node_credential: &str,
        command: &FederationStewardAssistCommand,
        now: i64,
    ) -> Result<FederationStewardAssistReceipt, ApplicationError> {
        self.store
            .apply_federation_steward_assist_command(node_credential, command, now)
            .map_err(Into::into)
    }

    /// Reads assistance addressed only to the authenticated Member Hive.
    ///
    /// # Errors
    /// Returns authentication or persistence errors.
    pub fn federation_steward_assist_inbox(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<FederationStewardAssistInbox, ApplicationError> {
        self.store
            .federation_steward_assist_inbox(node_credential, now)
            .map_err(Into::into)
    }

    /// Queues a structured Steward request without network I/O or terminal injection.
    ///
    /// # Errors
    /// Returns role, scope, validation, queue-bound, or persistence errors.
    pub fn queue_federation_steward_assist(
        &self,
        target_hive_id: HiveId,
        message: &str,
        now: i64,
    ) -> Result<FederationStewardAssistOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_assist(target_hive_id, message, now)
            .map_err(Into::into)
    }

    /// Queues the target operator's explicit accept or decline response.
    ///
    /// # Errors
    /// Returns validation, queue-bound, or persistence errors.
    pub fn queue_federation_steward_assist_response(
        &self,
        request_id: FederationStewardAssistRequestId,
        decision: FederationStewardAssistState,
        now: i64,
    ) -> Result<FederationStewardAssistOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_assist_response(request_id, decision, now)
            .map_err(Into::into)
    }

    /// Returns queued Assist commands awaiting Keeper delivery.
    ///
    /// # Errors
    /// Returns bound, corrupt-record, or persistence errors.
    pub fn pending_federation_steward_assists(
        &self,
        limit: usize,
    ) -> Result<Vec<FederationStewardAssistOutboxEntry>, ApplicationError> {
        self.store
            .pending_federation_steward_assists(limit)
            .map_err(Into::into)
    }

    /// Records a delivery attempt for a queued Assist command.
    ///
    /// # Errors
    /// Returns state or persistence errors.
    pub fn record_federation_steward_assist_attempt(
        &self,
        command_id: FederationStewardAssistCommandId,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .record_federation_steward_assist_attempt(command_id, now)
            .map_err(Into::into)
    }

    /// Applies Keeper's receipt to the matching local Assist command.
    ///
    /// # Errors
    /// Returns validation, state, or persistence errors.
    pub fn apply_federation_steward_assist_receipt(
        &self,
        receipt: &FederationStewardAssistReceipt,
        now: i64,
    ) -> Result<FederationStewardAssistOutboxEntry, ApplicationError> {
        self.store
            .apply_federation_steward_assist_receipt(receipt, now)
            .map_err(Into::into)
    }

    /// Replaces the local Assist projection with Keeper's bounded inbox.
    ///
    /// # Errors
    /// Returns role, validation, or persistence errors.
    pub fn apply_federation_steward_assist_inbox(
        &self,
        inbox: &FederationStewardAssistInbox,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .apply_federation_steward_assist_inbox(inbox, now)
            .map_err(Into::into)
    }

    /// Returns operator-facing local Assist state.
    ///
    /// # Errors
    /// Returns invalid-identity, corrupt-record, or persistence errors.
    pub fn federation_steward_assist_local_state(
        &self,
    ) -> Result<FederationStewardAssistLocalState, ApplicationError> {
        self.store
            .federation_steward_assist_local_state()
            .map_err(Into::into)
    }

    /// Applies one authenticated, retry-stable takeover transition on Keeper.
    ///
    /// # Errors
    /// Returns authentication, authorization, validation, conflict, or persistence errors.
    pub fn apply_federation_steward_takeover_command(
        &self,
        node_credential: &str,
        command: &FederationStewardTakeoverCommand,
        now: i64,
    ) -> Result<FederationStewardTakeoverReceipt, ApplicationError> {
        self.store
            .apply_federation_steward_takeover_command(node_credential, command, now)
            .map_err(Into::into)
    }

    /// Reads only takeover leases involving the authenticated Member Hive.
    ///
    /// # Errors
    /// Returns authentication or persistence errors.
    pub fn federation_steward_takeover_inbox(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<FederationStewardTakeoverInbox, ApplicationError> {
        self.store
            .federation_steward_takeover_inbox(node_credential, now)
            .map_err(Into::into)
    }

    /// Revalidates one exact active participant immediately before relay I/O.
    ///
    /// # Errors
    /// Returns authentication, scope, revision, expiry, or persistence errors.
    pub fn authorize_federation_steward_takeover_relay(
        &self,
        node_credential: &str,
        lease_id: FederationStewardTakeoverLeaseId,
        revision: u64,
        now: i64,
    ) -> Result<FederationStewardTakeoverRelayAuthorization, ApplicationError> {
        self.store
            .authorize_federation_steward_takeover_relay(node_credential, lease_id, revision, now)
            .map_err(Into::into)
    }

    /// Journals a reasoned takeover request before network I/O.
    ///
    /// # Errors
    /// Returns scope, protocol, role, queue-bound, or persistence errors.
    pub fn queue_federation_steward_takeover(
        &self,
        target_hive_id: HiveId,
        reason: &str,
        now: i64,
    ) -> Result<FederationStewardTakeoverOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_takeover(target_hive_id, reason, now)
            .map_err(Into::into)
    }

    /// Journals target acknowledgement after exact local host installation.
    ///
    /// # Errors
    /// Returns projection, revision, queue-bound, or persistence errors.
    pub fn queue_federation_steward_takeover_acknowledgement(
        &self,
        lease_id: FederationStewardTakeoverLeaseId,
        expected_revision: u64,
        now: i64,
    ) -> Result<FederationStewardTakeoverOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_takeover_acknowledgement(lease_id, expected_revision, now)
            .map_err(Into::into)
    }

    /// Journals immediate local reclaim before contacting Keeper.
    ///
    /// # Errors
    /// Returns projection, revision, queue-bound, or persistence errors.
    pub fn queue_federation_steward_takeover_reclaim(
        &self,
        lease_id: FederationStewardTakeoverLeaseId,
        expected_revision: u64,
        reason: &str,
        now: i64,
    ) -> Result<FederationStewardTakeoverOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_takeover_reclaim(lease_id, expected_revision, reason, now)
            .map_err(Into::into)
    }

    /// Journals an active lease renewal after authenticated Steward input.
    ///
    /// # Errors
    /// Returns projection, revision, queue-bound, or persistence errors.
    pub fn queue_federation_steward_takeover_renewal(
        &self,
        lease_id: FederationStewardTakeoverLeaseId,
        expected_revision: u64,
        now: i64,
    ) -> Result<FederationStewardTakeoverOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_takeover_renewal(lease_id, expected_revision, now)
            .map_err(Into::into)
    }

    /// Journals source release of an active lease.
    ///
    /// # Errors
    /// Returns projection, revision, queue-bound, or persistence errors.
    pub fn queue_federation_steward_takeover_release(
        &self,
        lease_id: FederationStewardTakeoverLeaseId,
        expected_revision: u64,
        now: i64,
    ) -> Result<FederationStewardTakeoverOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_steward_takeover_release(lease_id, expected_revision, now)
            .map_err(Into::into)
    }

    /// Returns the bounded takeover command delivery batch.
    ///
    /// # Errors
    /// Returns invalid-bound or persistence errors.
    pub fn pending_federation_steward_takeovers(
        &self,
        limit: usize,
    ) -> Result<Vec<FederationStewardTakeoverOutboxEntry>, ApplicationError> {
        self.store
            .pending_federation_steward_takeovers(limit)
            .map_err(Into::into)
    }

    /// Records one takeover delivery attempt.
    ///
    /// # Errors
    /// Returns state or persistence errors.
    pub fn record_federation_steward_takeover_attempt(
        &self,
        command_id: FederationStewardTakeoverCommandId,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .record_federation_steward_takeover_attempt(command_id, now)
            .map_err(Into::into)
    }

    /// Applies one exact Keeper receipt to the local outbox.
    ///
    /// # Errors
    /// Returns state, validation, or persistence errors.
    pub fn apply_federation_steward_takeover_receipt(
        &self,
        receipt: &FederationStewardTakeoverReceipt,
        now: i64,
    ) -> Result<FederationStewardTakeoverOutboxEntry, ApplicationError> {
        self.store
            .apply_federation_steward_takeover_receipt(receipt, now)
            .map_err(Into::into)
    }

    /// Replaces the local public takeover projection.
    ///
    /// # Errors
    /// Returns role, validation, or persistence errors.
    pub fn apply_federation_steward_takeover_inbox(
        &self,
        inbox: &FederationStewardTakeoverInbox,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .apply_federation_steward_takeover_inbox(inbox, now)
            .map_err(Into::into)
    }

    /// Returns local takeover lease and outbox evidence.
    ///
    /// # Errors
    /// Returns corrupt-record or persistence errors.
    pub fn federation_steward_takeover_local_state(
        &self,
    ) -> Result<FederationStewardTakeoverLocalState, ApplicationError> {
        self.store
            .federation_steward_takeover_local_state()
            .map_err(Into::into)
    }

    /// Returns one authenticated, bounded Keeper-canonical Swarm task page.
    /// Jira issue content never enters this path.
    ///
    /// # Errors
    /// Rejects invalid credentials/cursors, non-Keepers, and persistence failures.
    pub fn federation_task_page(
        &self,
        node_credential: &str,
        after: i64,
        now: i64,
    ) -> Result<FederationTaskPage, ApplicationError> {
        self.store
            .federation_task_page(node_credential, after, now)
            .map_err(Into::into)
    }

    /// Applies one ordered Keeper page to the Member's durable projection.
    ///
    /// # Errors
    /// Rejects non-Members, foreign or gapped pages, and persistence failures.
    pub fn apply_federation_task_page(
        &self,
        page: &FederationTaskPage,
        now: i64,
    ) -> Result<FederationTaskSyncStatus, ApplicationError> {
        self.store
            .apply_federation_task_page(page, now)
            .map_err(Into::into)
    }

    /// Returns content-free evidence for the local Apiary task projection.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable projection state.
    pub fn federation_task_sync_status(
        &self,
    ) -> Result<FederationTaskSyncStatus, ApplicationError> {
        self.store.federation_task_sync_status().map_err(Into::into)
    }

    /// Lists the member-local Keeper task projection without contacting Keeper.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable projection state.
    pub fn local_apiary_tasks(&self) -> Result<Vec<ApiaryTask>, ApplicationError> {
        self.store.list_local_apiary_tasks().map_err(Into::into)
    }

    /// Lists canonical Keeper tasks or the Member's durable local projection.
    ///
    /// # Errors
    /// Returns an error for invalid membership or unavailable state.
    pub fn visible_apiary_tasks(&self) -> Result<Vec<ApiaryTask>, ApplicationError> {
        self.store.list_visible_apiary_tasks().map_err(Into::into)
    }

    /// Creates or returns the private local execution task for one owned
    /// Keeper-canonical work item.
    ///
    /// # Errors
    /// Rejects non-Members, foreign/completed work, invalid private workers,
    /// or unavailable persistence.
    pub fn materialize_local_apiary_task_execution(
        &self,
        apiary_task_id: swarm_domain::ApiaryTaskId,
        worker_id: WorkerId,
        now: i64,
    ) -> Result<LocalApiaryTaskExecution, ApplicationError> {
        self.store
            .materialize_local_apiary_task_execution(apiary_task_id, worker_id, now)
            .map_err(Into::into)
    }

    /// Lists this Hive's private Apiary-to-local task bridges.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable local state.
    pub fn local_apiary_task_executions(
        &self,
    ) -> Result<Vec<LocalApiaryTaskExecution>, ApplicationError> {
        self.store
            .list_local_apiary_task_executions()
            .map_err(Into::into)
    }

    /// Creates one Swarm-generated Apiary task on the Keeper.
    ///
    /// # Errors
    /// Rejects non-Keepers, invalid content, capacity exhaustion, and persistence failures.
    pub fn create_apiary_task(
        &self,
        title: &str,
        description: &str,
        priority: TaskPriority,
        now: i64,
    ) -> Result<ApiaryTask, ApplicationError> {
        self.store
            .create_apiary_task(title, description, priority, now)
            .map_err(Into::into)
    }

    /// Creates one Keeper-canonical Swarm task and optionally routes it to an
    /// active Member Hive without selecting any of that Hive's private workers.
    ///
    /// # Errors
    /// Rejects non-Keepers, unknown target Hives, invalid content, capacity
    /// exhaustion, and persistence failures.
    pub fn create_apiary_task_for_hive(
        &self,
        title: &str,
        description: &str,
        priority: TaskPriority,
        home_hive_id: Option<swarm_domain::HiveId>,
        now: i64,
    ) -> Result<ApiaryTask, ApplicationError> {
        self.store
            .create_apiary_task_for_hive(title, description, priority, home_hive_id, now)
            .map_err(Into::into)
    }

    /// Relocates a set of existing Hive tasks to the Apiary level in one
    /// transaction, carrying their prerequisite ordering with them.
    ///
    /// The local tasks are NOT retired: each keeps its history, evidence and
    /// decision links, and the origin link is how a reader gets back to them.
    ///
    /// # Errors
    /// Rejects non-Keepers, unknown or removed tasks, and any set that would
    /// leave a prerequisite chain straddling the Hive and the Apiary.
    pub fn relocate_local_tasks_to_apiary(
        &self,
        local_task_ids: &[swarm_domain::TaskId],
        now: i64,
    ) -> Result<Vec<ApiaryTask>, ApplicationError> {
        self.store
            .relocate_local_tasks_to_apiary(local_task_ids, now)
            .map_err(Into::into)
    }

    /// The Apiary task one local task became, if it has been relocated.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable local state.
    pub fn relocated_apiary_task_for_local_task(
        &self,
        local_task_id: swarm_domain::TaskId,
    ) -> Result<Option<ApiaryTask>, ApplicationError> {
        self.store
            .relocated_apiary_task_for_local_task(local_task_id)
            .map_err(Into::into)
    }

    /// Applies one authenticated idempotent Member command on Keeper.
    ///
    /// # Errors
    /// Rejects invalid credentials, command identity, revision, or persistence.
    pub fn apply_federation_task_command(
        &self,
        node_credential: &str,
        command: &FederationTaskCommand,
        now: i64,
    ) -> Result<FederationTaskCommandReceipt, ApplicationError> {
        // A claim is taking shared work; a transition of work already held, or
        // filing new work, is not, and stays open to a Hive below the minimum.
        if command.kind == swarm_domain::FederationTaskCommandKind::Claim
            && let Some(reason) = self.shared_work_refusal(node_credential, now)?
        {
            return Ok(FederationTaskCommandReceipt {
                command_id: command.id,
                outcome: swarm_domain::FederationTaskCommandOutcome::Rejected,
                task_revision: None,
                processed_at: now,
                reason: Some(reason),
            });
        }
        self.store
            .apply_federation_task_command(node_credential, command, now)
            .map_err(Into::into)
    }

    /// Why this member may not take shared work under the Apiary's minimum
    /// release, or `None` when it may (ADR 0113).
    ///
    /// ⚠️ ENFORCED HERE, AT THE KEEPER, ON PURPOSE. The Hive below the minimum is
    /// by definition an older release, which does not know a minimum exists, so
    /// a check on its side would be skipped by exactly the Hives it is for.
    fn shared_work_refusal(
        &self,
        credential: &str,
        now: i64,
    ) -> Result<Option<String>, ApplicationError> {
        let Some((_, settings)) = self.keeper_policy()? else {
            return Ok(None);
        };
        let Some(minimum) = swarm_domain::minimum_shared_work_version(&settings) else {
            return Ok(None);
        };
        let (_, hive) = self.store.authenticated_member_hive(credential, now)?;
        let reported = self
            .store
            .federation_hive_capabilities()?
            .into_iter()
            .find(|report| report.payload.identity.hive_id == hive)
            .map(|report| report.payload.swarm_version);
        Ok(swarm_domain::shared_work_refusal(
            &minimum,
            reported.as_deref(),
        ))
    }

    fn refuse_shared_work_below_minimum(
        &self,
        credential: &str,
        now: i64,
    ) -> Result<(), ApplicationError> {
        match self.shared_work_refusal(credential, now)? {
            Some(reason) => Err(ApplicationError::SharedWorkRefused(reason)),
            None => Ok(()),
        }
    }

    /// Queues one Member claim for delivery to Keeper.
    ///
    /// # Errors
    /// Rejects invalid membership, task state, queue capacity, or persistence.
    pub fn queue_federation_task_claim(
        &self,
        task_id: swarm_domain::ApiaryTaskId,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_task_claim(task_id, now)
            .map_err(Into::into)
    }

    /// Queues one Member-owned task transition for delivery to Keeper.
    ///
    /// # Errors
    /// Rejects invalid membership, ownership, transition, capacity, or persistence.
    pub fn queue_federation_task_transition(
        &self,
        task_id: swarm_domain::ApiaryTaskId,
        target_state: TaskState,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, ApplicationError> {
        self.store
            .queue_federation_task_transition(task_id, target_state, now)
            .map_err(Into::into)
    }

    /// Returns the oldest bounded commands waiting for Keeper.
    ///
    /// # Errors
    /// Rejects invalid bounds or corrupt/unavailable persistence.
    pub fn pending_federation_task_commands(
        &self,
        limit: usize,
    ) -> Result<Vec<FederationTaskOutboxEntry>, ApplicationError> {
        self.store
            .pending_federation_task_commands(limit)
            .map_err(Into::into)
    }

    /// Stages the next legal Keeper transition for each locally linked task.
    ///
    /// # Errors
    /// Rejects invalid Member state, corrupt projections, capacity, or storage.
    pub fn prepare_local_apiary_task_lifecycle_commands(
        &self,
        now: i64,
    ) -> Result<usize, ApplicationError> {
        self.store
            .prepare_local_apiary_task_lifecycle_commands(now)
            .map_err(Into::into)
    }

    /// Durably records one transport attempt before network I/O.
    ///
    /// # Errors
    /// Rejects unknown commands, invalid time, or unavailable persistence.
    pub fn record_federation_task_command_attempt(
        &self,
        command_id: FederationTaskCommandId,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .record_federation_task_command_attempt(command_id, now)
            .map_err(Into::into)
    }

    /// Stores one exact Keeper receipt against its queued command.
    ///
    /// # Errors
    /// Rejects unknown or altered receipts and unavailable persistence.
    pub fn apply_federation_task_command_receipt(
        &self,
        receipt: &FederationTaskCommandReceipt,
        now: i64,
    ) -> Result<FederationTaskOutboxEntry, ApplicationError> {
        self.store
            .apply_federation_task_command_receipt(receipt, now)
            .map_err(Into::into)
    }

    /// Lists bounded operator-visible outbound command evidence.
    ///
    /// # Errors
    /// Returns an error for corrupt or unavailable persistence.
    pub fn federation_task_outbox(
        &self,
    ) -> Result<Vec<FederationTaskOutboxEntry>, ApplicationError> {
        self.store.list_federation_task_outbox().map_err(Into::into)
    }

    /// Returns content-free pending and attention counts.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn federation_task_outbox_status(
        &self,
    ) -> Result<FederationTaskOutboxStatus, ApplicationError> {
        self.store
            .federation_task_outbox_status()
            .map_err(Into::into)
    }

    /// Atomically reserves one promoted Jira issue for an authenticated member
    /// Hive before that Hive attempts the canonical Jira assignee write.
    ///
    /// # Errors
    /// Rejects invalid or expired node credentials, unknown project/issue
    /// identities, and issues already owned or reserved by another Hive.
    pub fn reserve_federation_claim(
        &self,
        node_credential: &str,
        project_id: &str,
        issue_id: &str,
        issue_key: &str,
        now: i64,
    ) -> Result<FederationSharedClaim, ApplicationError> {
        self.refuse_shared_work_below_minimum(node_credential, now)?;
        self.store
            .reserve_federation_claim(node_credential, project_id, issue_id, issue_key, now)
            .map_err(Into::into)
    }

    /// Confirms a reservation only after the member Hive has received Jira's
    /// acknowledgement of the human-assignee change.
    ///
    /// # Errors
    /// Rejects invalid credentials, foreign, expired, or released claims, and
    /// unavailable persistence.
    pub fn confirm_federation_claim(
        &self,
        node_credential: &str,
        claim_id: FederationClaimId,
        now: i64,
    ) -> Result<FederationSharedClaim, ApplicationError> {
        self.store
            .confirm_federation_claim(node_credential, claim_id, now)
            .map_err(Into::into)
    }

    /// Releases one still-unconfirmed reservation after the member's Jira
    /// assignment fails. Confirmed claims use the later governed handoff path.
    ///
    /// # Errors
    /// Rejects invalid credentials, foreign, confirmed, or expired claims, and
    /// unavailable persistence.
    pub fn release_federation_claim(
        &self,
        node_credential: &str,
        claim_id: FederationClaimId,
        now: i64,
    ) -> Result<FederationSharedClaim, ApplicationError> {
        self.store
            .release_federation_claim(node_credential, claim_id, now)
            .map_err(Into::into)
    }

    /// Lists only active reservations and confirmed home-Hive ownership for
    /// the Keeper's low-noise shared-work rollup. No remote system is read or
    /// mutated by this command.
    ///
    /// # Errors
    /// Rejects personal and Member Hives, invalid time, corrupt state, and
    /// unavailable persistence.
    pub fn active_federation_claims(
        &self,
        now: i64,
    ) -> Result<Vec<FederationSharedClaim>, ApplicationError> {
        self.store
            .list_active_federation_claims(now)
            .map_err(Into::into)
    }

    /// Reads only claims owned by the authenticated member from its Keeper.
    ///
    /// # Errors
    /// Rejects invalid credentials, invalid time, or unavailable persistence.
    pub fn member_federation_claims(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<Vec<FederationSharedClaim>, ApplicationError> {
        self.store
            .list_member_federation_claims(node_credential, now)
            .map_err(Into::into)
    }

    /// Returns the local membership role used to select the federation transport.
    ///
    /// # Errors
    /// Returns an error when durable membership state is unavailable.
    pub fn local_context(&self) -> Result<LocalApiaryContext, ApplicationError> {
        self.store.local_apiary_context().map_err(Into::into)
    }

    /// Lists public destination identities for a member-initiated handoff.
    ///
    /// # Errors
    /// Rejects invalid credentials or unavailable persistence.
    pub fn federation_handoff_targets(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<Vec<swarm_domain::FederationHandoffTarget>, ApplicationError> {
        self.store
            .list_federation_handoff_targets(node_credential, now)
            .map_err(Into::into)
    }

    /// Offers a confirmed shared claim to another active Hive.
    ///
    /// # Errors
    /// Rejects invalid actors, claims, targets, content, or conflicts.
    pub fn offer_federation_claim_handoff(
        &self,
        node_credential: &str,
        claim_id: FederationClaimId,
        target_node_id: FederationNodeId,
        reason: Option<&str>,
        now: i64,
    ) -> Result<FederationClaimHandoff, ApplicationError> {
        self.store
            .offer_federation_claim_handoff(node_credential, claim_id, target_node_id, reason, now)
            .map_err(Into::into)
    }

    /// Lists the authenticated member's bounded handoff feed.
    ///
    /// # Errors
    /// Rejects invalid credentials or unavailable persistence.
    pub fn federation_claim_handoffs(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<Vec<FederationClaimHandoff>, ApplicationError> {
        self.store
            .list_federation_claim_handoffs(node_credential, now)
            .map_err(Into::into)
    }

    /// Lists the Keeper's bounded Apiary-wide handoff rollup.
    ///
    /// # Errors
    /// Rejects personal or Member Hives and unavailable persistence.
    pub fn all_federation_claim_handoffs(
        &self,
        now: i64,
    ) -> Result<Vec<FederationClaimHandoff>, ApplicationError> {
        self.store
            .list_all_federation_claim_handoffs(now)
            .map_err(Into::into)
    }

    /// Accepts an offer as its target Hive.
    ///
    /// # Errors
    /// Rejects invalid actors or lifecycle transitions.
    pub fn accept_federation_claim_handoff(
        &self,
        credential: &str,
        id: FederationClaimHandoffId,
        now: i64,
    ) -> Result<FederationClaimHandoff, ApplicationError> {
        self.refuse_shared_work_below_minimum(credential, now)?;
        self.store
            .accept_federation_claim_handoff(credential, id, now)
            .map_err(Into::into)
    }

    /// Declines an offer as its target Hive.
    ///
    /// # Errors
    /// Rejects invalid actors or lifecycle transitions.
    pub fn decline_federation_claim_handoff(
        &self,
        credential: &str,
        id: FederationClaimHandoffId,
        now: i64,
    ) -> Result<FederationClaimHandoff, ApplicationError> {
        self.store
            .decline_federation_claim_handoff(credential, id, now)
            .map_err(Into::into)
    }

    /// Cancels an unaccepted offer as its source Hive.
    ///
    /// # Errors
    /// Rejects invalid actors or lifecycle transitions.
    pub fn cancel_federation_claim_handoff(
        &self,
        credential: &str,
        id: FederationClaimHandoffId,
        now: i64,
    ) -> Result<FederationClaimHandoff, ApplicationError> {
        self.store
            .cancel_federation_claim_handoff(credential, id, now)
            .map_err(Into::into)
    }

    /// Confirms successful target-side Jira assignment and transfers ownership.
    ///
    /// # Errors
    /// Rejects invalid actors, claim drift, or lifecycle transitions.
    pub fn confirm_federation_claim_handoff(
        &self,
        credential: &str,
        id: FederationClaimHandoffId,
        now: i64,
    ) -> Result<FederationClaimHandoff, ApplicationError> {
        self.store
            .confirm_federation_claim_handoff(credential, id, now)
            .map_err(Into::into)
    }

    /// Returns the Member Hive's content-free durable reconciliation health.
    /// No transport or remote system is contacted.
    ///
    /// # Errors
    /// Rejects personal and Keeper Hives and unavailable or corrupt storage.
    pub fn federation_sync_health(&self) -> Result<FederationSyncHealth, ApplicationError> {
        self.store.federation_sync_health().map_err(Into::into)
    }

    /// Returns host-private transport material for the local joined Member.
    /// Adapters must never serialize this value into browser or agent output.
    ///
    /// # Errors
    /// Rejects personal and Keeper Hives and missing or corrupt membership.
    pub fn federation_member_connection(
        &self,
    ) -> Result<FederationMemberConnection, ApplicationError> {
        self.store
            .federation_member_connection()
            .map_err(Into::into)
    }

    /// Returns only local durable blockers before any Keeper request is made.
    ///
    /// # Errors
    /// Rejects non-Members and corrupt local membership state.
    pub fn local_departure_readiness(
        &self,
    ) -> Result<FederationDepartureReadiness, ApplicationError> {
        self.store
            .local_federation_departure_readiness()
            .map_err(Into::into)
    }

    /// Returns local progress and blockers even when a prior departure request
    /// is frozen for an exact retry after an uncertain transport outcome.
    ///
    /// # Errors
    /// Rejects non-Members and corrupt local membership state.
    pub fn local_departure_overview(
        &self,
    ) -> Result<FederationDepartureOverview, ApplicationError> {
        self.store
            .local_federation_departure_overview()
            .map_err(Into::into)
    }

    /// Returns host-private Keeper transport material for a departure retry.
    ///
    /// # Errors
    /// Rejects missing or corrupt membership material and invalid endpoints.
    pub fn departure_connection(&self) -> Result<FederationMemberConnection, ApplicationError> {
        self.store
            .federation_departure_connection()
            .map_err(Into::into)
    }

    /// Freezes new local shared-work mutations and returns the existing private
    /// Keeper connection for the explicit departure request.
    ///
    /// # Errors
    /// Rejects outstanding local work, non-Members, and invalid time/state.
    pub fn begin_departure(
        &self,
        now: i64,
    ) -> Result<FederationMemberConnection, ApplicationError> {
        self.store
            .begin_federation_departure(now)
            .map_err(Into::into)
    }

    /// Unfreezes a departure only after an authoritative Keeper readiness
    /// conflict. Transport ambiguity is deliberately not a reason to call it.
    ///
    /// # Errors
    /// Rejects missing or corrupt departure state.
    pub fn cancel_departure(&self) -> Result<(), ApplicationError> {
        self.store.cancel_federation_departure().map_err(Into::into)
    }

    /// Returns Keeper-owned blockers for one exact authenticated Member.
    ///
    /// # Errors
    /// Rejects invalid credentials, non-Keepers, and corrupt shared state.
    pub fn remote_departure_readiness(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<FederationDepartureReadiness, ApplicationError> {
        self.store
            .federation_departure_readiness(node_credential, now)
            .map_err(Into::into)
    }

    /// Keeper: renews one member's credential and re-signs its membership
    /// receipt (ADR 0117). Retry-stable: the replaced credential gets the same
    /// renewal again.
    ///
    /// # Errors
    /// Rejects unknown, removed, and past-grace credentials.
    pub fn renew_remote_membership(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<FederationJoinAcceptance, ApplicationError> {
        self.store
            .renew_federation_membership(node_credential, now)
            .map_err(Into::into)
    }

    /// Member: keeps the credential and receipt its Keeper renewed (ADR 0117).
    ///
    /// # Errors
    /// Rejects a renewal for another membership, or one that is unsigned or
    /// lasts no longer than the credential held now.
    pub fn apply_membership_renewal(
        &self,
        renewal: &FederationJoinAcceptance,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .apply_federation_membership_renewal(renewal, now)
            .map_err(Into::into)
    }

    /// Atomically ends one Keeper-side membership and returns its signed,
    /// retry-stable receipt.
    ///
    /// # Errors
    /// Rejects outstanding shared work, invalid credentials, and corrupt state.
    pub fn depart_remote_member(
        &self,
        node_credential: &str,
        now: i64,
    ) -> Result<FederationDepartureReceipt, ApplicationError> {
        self.store
            .depart_federation_member(node_credential, now)
            .map_err(Into::into)
    }

    /// Removes one member the Keeper names, for a Hive that cannot ask to leave
    /// (ADR 0108). Refuses on the same shared-work blockers a member would hit.
    ///
    /// # Errors
    /// Rejects non-Keepers, unknown members, outstanding shared work, and
    /// corrupt state.
    pub fn remove_member(
        &self,
        member_hive: swarm_domain::HiveId,
        now: i64,
    ) -> Result<FederationDepartureReceipt, ApplicationError> {
        self.store
            .remove_apiary_member(member_hive, now)
            .map_err(Into::into)
    }

    /// What still holds one named member to this Apiary.
    ///
    /// # Errors
    /// Rejects non-Keepers, unknown members, and corrupt state.
    pub fn remove_member_readiness(
        &self,
        member_hive: swarm_domain::HiveId,
        now: i64,
    ) -> Result<FederationDepartureReadiness, ApplicationError> {
        self.store
            .remove_apiary_member_readiness(member_hive, now)
            .map_err(Into::into)
    }

    /// Applies the Keeper-signed receipt and returns this installation to a
    /// personal Hive without deleting private work or integrations.
    ///
    /// # Errors
    /// Rejects invalid receipts, outstanding local work, and corrupt state.
    pub fn apply_departure(
        &self,
        receipt: &FederationDepartureReceipt,
        now: i64,
    ) -> Result<LocalApiaryContext, ApplicationError> {
        self.store
            .apply_federation_departure(receipt, now)
            .map_err(Into::into)
    }

    /// Requests an explicit retry by the existing owned synchronization runner.
    ///
    /// # Errors
    /// Rejects non-Members, invalid time, and persistence failures.
    pub fn request_federation_sync_retry(
        &self,
        now: i64,
    ) -> Result<FederationSyncHealth, ApplicationError> {
        self.store
            .request_federation_sync_retry(now)
            .map_err(Into::into)
    }

    /// Records a successful reconciliation outcome for the bounded Member runner.
    ///
    /// # Errors
    /// Rejects non-Members, invalid time, and persistence failures.
    pub fn record_federation_sync_success(
        &self,
        now: i64,
    ) -> Result<FederationSyncHealth, ApplicationError> {
        self.store
            .record_federation_sync_success(now)
            .map_err(Into::into)
    }

    /// Records a classified reconciliation failure for the bounded Member runner.
    ///
    /// # Errors
    /// Rejects non-Members, invalid classifications/time, and persistence failures.
    pub fn record_federation_sync_failure(
        &self,
        condition: FederationSyncCondition,
        failed_step: &str,
        now: i64,
    ) -> Result<FederationSyncHealth, ApplicationError> {
        self.store
            .record_federation_sync_failure(condition, failed_step, now)
            .map_err(Into::into)
    }

    /// Verifies and durably acknowledges one signed Keeper catalog locally.
    /// This does not contact Jira or claim project readiness.
    ///
    /// # Errors
    /// Rejects non-Members, invalid or stale snapshots, expired membership,
    /// identity mismatch, and unavailable persistence.
    pub fn acknowledge_federation_catalog(
        &self,
        snapshot: &FederationCatalogSnapshot,
        now: i64,
    ) -> Result<FederationCatalogAcknowledgement, ApplicationError> {
        self.store
            .acknowledge_federation_catalog(snapshot, now)
            .map_err(Into::into)
    }

    /// Returns the latest locally verified catalog evidence, if any.
    ///
    /// # Errors
    /// Returns an error when durable state is unavailable or corrupt.
    pub fn federation_catalog_acknowledgement(
        &self,
    ) -> Result<Option<FederationCatalogAcknowledgement>, ApplicationError> {
        self.store
            .federation_catalog_acknowledgement()
            .map_err(Into::into)
    }

    /// Derives current Member-local convergence for the latest verified
    /// Keeper catalog from private Jira and local policy evidence.
    ///
    /// # Errors
    /// Rejects personal Hives and corrupt or unavailable durable state.
    pub fn federation_catalog_readiness(
        &self,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<FederationCatalogReadiness, ApplicationError> {
        let context = self.store.local_apiary_context()?;
        let LocalApiaryContext::Federated { apiary, .. } = context else {
            return Err(ApplicationError::Store(
                TaskStoreError::InvalidFederationCatalog,
            ));
        };
        let acknowledgement = self.store.federation_catalog_acknowledgement()?;
        let projects = self.store.acknowledged_federation_project_readiness()?;
        Ok(FederationCatalogReadiness::evaluate(
            acknowledgement,
            apiary.policy_revision(),
            jira_connection,
            projects,
            now,
        ))
    }

    /// Lists the public Hive/operator identities registered in this Apiary.
    ///
    /// # Errors
    /// Rejects personal Hives and unavailable persistence.
    pub fn members(&self) -> Result<Vec<ApiaryMemberSummary>, ApplicationError> {
        if matches!(
            self.store.local_apiary_context()?,
            LocalApiaryContext::Federated {
                local_role: LocalApiaryRole::Member,
                ..
            }
        ) && let Some(directory) = self.store.local_federation_directory()?
        {
            let local = self.store.local_hive_identity()?;
            let local_profile = self.store.local_public_hive_profile()?;
            return Ok(directory
                .entries
                .into_iter()
                .map(|entry| {
                    let is_local = entry.identity.hive_id == local.hive.id;
                    let profile = if is_local {
                        local_profile.profile.clone()
                    } else {
                        entry.profile
                    };
                    ApiaryMemberSummary {
                        hive_id: entry.identity.hive_id,
                        hive_name: profile.hive_name,
                        operator_id: entry.identity.operator_id,
                        operator_display_name: profile.operator_display_name,
                        operator_email: profile.contact_email,
                        role: entry.role,
                        is_local,
                        // A member reads the directory; only Keeper sees contact.
                        last_contact_at: None,
                        credential_expires_at: None,
                    }
                })
                .collect());
        }
        self.store.list_apiary_members().map_err(Into::into)
    }

    /// Lists active Keeper-owned Steward delegations for this Apiary.
    ///
    /// # Errors
    /// Rejects personal and Member Hives and unavailable persistence.
    pub fn stewardships(&self) -> Result<Vec<Stewardship>, ApplicationError> {
        let LocalApiaryContext::Federated { apiary, local_role } =
            self.store.local_apiary_context()?
        else {
            return Err(TaskStoreError::ApiaryKeeperRequired.into());
        };
        if local_role != LocalApiaryRole::Keeper {
            return Err(TaskStoreError::ApiaryKeeperRequired.into());
        }
        self.store
            .stewardships_for_apiary(apiary.id)
            .map_err(Into::into)
    }

    /// Atomically creates or replaces one explicit Steward delegation.
    ///
    /// # Errors
    /// Rejects non-Keepers, foreign/empty scope, unsafe capabilities, invalid
    /// time, and persistence failures.
    pub fn set_stewardship(
        &self,
        steward_operator_id: OperatorId,
        managed_hive_ids: &[HiveId],
        capabilities: &[StewardCapability],
        now: i64,
    ) -> Result<Stewardship, ApplicationError> {
        self.store
            .set_stewardship(steward_operator_id, managed_hive_ids, capabilities, now)
            .map_err(Into::into)
    }

    /// Revokes one active delegation while preserving its audit identity.
    ///
    /// # Errors
    /// Rejects non-Keepers, unknown delegations, invalid time, and persistence failures.
    pub fn revoke_stewardship(
        &self,
        stewardship_id: StewardshipId,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .revoke_stewardship(stewardship_id, now)
            .map_err(Into::into)
    }

    /// Issues a one-day signed public connection card for deliberate sharing
    /// with a Keeper. Generating a card grants no membership or authority.
    ///
    /// # Errors
    /// Returns a persistence error when the durable local node identity cannot
    /// be created or reconstituted.
    pub fn connection_card(&self, now: i64) -> Result<HiveConnectionCard, ApplicationError> {
        self.store
            .issue_hive_connection_card(now, 24 * 60 * 60)
            .map_err(Into::into)
    }

    /// Creates one short-lived Keeper invitation URL capability. The secret is
    /// returned only in this result and is never exposed by later list calls.
    ///
    /// # Errors
    /// Rejects non-Keepers, invalid public endpoints, capability exhaustion,
    /// and persistence failures.
    pub fn create_join_link(
        &self,
        keeper_endpoint: &str,
        now: i64,
    ) -> Result<ApiaryJoinLinkBundle, ApplicationError> {
        self.store
            .issue_apiary_join_link(keeper_endpoint, now, 24 * 60 * 60)
            .map_err(Into::into)
    }

    /// Lists Keeper-side bootstrap state without returning any bearer secret.
    ///
    /// # Errors
    /// Rejects non-Keepers and unavailable persistence.
    pub fn join_links(&self, now: i64) -> Result<Vec<ApiaryJoinLink>, ApplicationError> {
        self.store.apiary_join_links(now).map_err(Into::into)
    }

    /// Cancels one invitation link until its signed invitation has been
    /// delivered to the receiving Hive.
    ///
    /// # Errors
    /// Rejects non-Keepers and links that are expired, revoked, or already
    /// delivered.
    pub fn revoke_join_link(
        &self,
        link_id: ApiaryJoinLinkId,
        now: i64,
    ) -> Result<ApiaryJoinLink, ApplicationError> {
        self.store
            .revoke_apiary_join_link(link_id, now)
            .map_err(Into::into)
    }

    /// Verifies the signed member identity presented through one join link and
    /// binds the capability to that exact Hive pending Keeper approval.
    ///
    /// # Errors
    /// Rejects invalid capabilities, identity substitution, invalid cards,
    /// and unavailable persistence.
    pub fn present_join_link_identity(
        &self,
        link_id: ApiaryJoinLinkId,
        secret: &str,
        card: &HiveConnectionCard,
        now: i64,
    ) -> Result<ApiaryJoinLink, ApplicationError> {
        self.store
            .present_apiary_join_link_identity(link_id, secret, card, now)
            .map_err(Into::into)
    }

    /// Records explicit Keeper approval for one exact pending Hive identity.
    ///
    /// # Errors
    /// Rejects non-Keepers, unbound/resolved links, and persistence failures.
    pub fn approve_join_link(
        &self,
        link_id: ApiaryJoinLinkId,
        now: i64,
    ) -> Result<ApiaryJoinLink, ApplicationError> {
        self.store
            .approve_apiary_join_link(link_id, now)
            .map_err(Into::into)
    }

    /// Polls one Keeper capability from the member side. Invitation material
    /// remains absent until explicit approval and is retry-stable afterward.
    ///
    /// # Errors
    /// Rejects invalid or expired bearer material and corrupt durable state.
    pub fn poll_join_link(
        &self,
        link_id: ApiaryJoinLinkId,
        secret: &str,
        now: i64,
    ) -> Result<ApiaryJoinLinkPoll, ApplicationError> {
        self.store
            .poll_apiary_join_link(link_id, secret, now)
            .map_err(Into::into)
    }

    /// Saves a Keeper URL capability privately on this personal Hive so local
    /// server-side polling survives browser reloads and device changes.
    ///
    /// # Errors
    /// Rejects malformed, duplicate, or non-personal-Hive capabilities.
    pub fn save_keeper_link(
        &self,
        link_id: ApiaryJoinLinkId,
        keeper_endpoint: &str,
        secret: &str,
        now: i64,
    ) -> Result<ApiaryKeeperLink, ApplicationError> {
        self.store
            .save_local_apiary_keeper_link(link_id, keeper_endpoint, secret, now)
            .map_err(Into::into)
    }

    /// Records the operator's submission of the verified Keeper disclosure.
    /// Nothing is sent remotely until both capability and consent are durable.
    ///
    /// # Errors
    /// Rejects altered offers, conflicting saved capabilities, expired terms,
    /// identity changes, or unavailable storage.
    pub fn begin_consented_enrollment(
        &self,
        offer: &swarm_domain::ApiaryEnrollmentOffer,
        secret: &str,
        now: i64,
    ) -> Result<swarm_domain::ApiaryEnrollment, ApplicationError> {
        swarm_persistence::verify_apiary_enrollment_offer(offer, now)?;
        let payload = &offer.payload;
        let local = self.connection_card(now)?;
        let existing = self
            .store
            .apiary_enrollments()?
            .into_iter()
            .find(|record| record.consent.link_id == payload.link_id);
        let consent = swarm_domain::ApiaryEnrollmentConsent {
            link_id: payload.link_id,
            apiary_id: payload.apiary_id,
            keeper_node_id: payload.keeper.payload.node_id,
            member_node_id: local.payload.node_id,
            member_hive_id: local.payload.hive_id,
            member_operator_id: local.payload.operator_id,
            policy_revision: payload.policy_revision,
            accepted_at: existing
                .as_ref()
                .map_or(now, |record| record.consent.accepted_at),
            expires_at: payload.expires_at,
        };
        match self
            .store
            .local_apiary_keeper_link_credential(payload.link_id)
        {
            Ok((endpoint, saved_secret)) => {
                if endpoint != payload.keeper_endpoint || saved_secret != secret {
                    return Err(TaskStoreError::InvalidApiaryJoinLink.into());
                }
            }
            Err(TaskStoreError::ApiaryJoinLinkNotFound) => {
                self.save_keeper_link(payload.link_id, &payload.keeper_endpoint, secret, now)?;
            }
            Err(error) => return Err(error.into()),
        }
        self.store
            .save_apiary_enrollment(&consent, now)
            .map_err(Into::into)
    }

    /// Advances the imported approval using only the consent already recorded.
    ///
    /// # Errors
    /// Rejects cancelled, changed, expired, or unrelated enrollment material.
    pub fn prepare_consented_join(
        &self,
        link_id: ApiaryJoinLinkId,
        invitation_id: ApiaryInvitationId,
        now: i64,
    ) -> Result<swarm_domain::ApiaryEnrollment, ApplicationError> {
        self.store
            .prepare_consented_apiary_join(link_id, invitation_id, now)
            .map_err(Into::into)
    }

    /// Lists the bounded member enrollment journal.
    /// # Errors
    /// Returns storage or integrity errors.
    pub fn enrollments(&self) -> Result<Vec<swarm_domain::ApiaryEnrollment>, ApplicationError> {
        let identity = self.store.local_hive_identity()?;
        Ok(self
            .store
            .apiary_enrollments()?
            .into_iter()
            .filter(|record| {
                record.phase != swarm_domain::ApiaryEnrollmentPhase::Cancelled
                    && (record.phase != swarm_domain::ApiaryEnrollmentPhase::Complete
                        || identity.hive.apiary_id == Some(record.consent.apiary_id))
            })
            .collect())
    }

    /// Records a classified transport outcome without exposing remote text.
    /// # Errors
    /// Returns storage or integrity errors.
    pub fn record_enrollment_attempt(
        &self,
        link_id: ApiaryJoinLinkId,
        problem: Option<swarm_domain::ApiaryEnrollmentProblem>,
        problem_code: Option<String>,
        now: i64,
    ) -> Result<(), ApplicationError> {
        self.store
            .record_apiary_enrollment_attempt(link_id, problem, problem_code, now)
            .map_err(Into::into)
    }

    /// Returns one parked join to the queue at the operator's explicit request.
    ///
    /// # Errors
    /// Rejects an unknown link and any phase that is not parked.
    pub fn retry_enrollment(
        &self,
        link_id: swarm_domain::ApiaryJoinLinkId,
    ) -> Result<swarm_domain::ApiaryEnrollment, ApplicationError> {
        self.store
            .retry_apiary_enrollment(link_id)
            .map_err(Into::into)
    }

    /// Returns at most four unfinished enrollments for one transport pass.
    /// Receipt recovery precedes expiry so a saved membership is never lost.
    /// # Errors
    /// Returns storage or integrity errors without inferring membership.
    pub fn pending_enrollments(
        &self,
        now: i64,
    ) -> Result<Vec<swarm_domain::ApiaryEnrollment>, ApplicationError> {
        use swarm_domain::ApiaryEnrollmentPhase::{AwaitingApproval, Joining};
        let mut pending = Vec::new();
        for record in self.enrollments()? {
            if !matches!(record.phase, AwaitingApproval | Joining)
                || self.finish_consented_join(record.consent.link_id)?
            {
                continue;
            }
            if record.consent.expires_at <= now {
                self.record_enrollment_attempt(
                    record.consent.link_id,
                    Some(swarm_domain::ApiaryEnrollmentProblem::InvitationUnavailable),
                    // Classified, so there is nothing unexplained to record.
                    None,
                    now,
                )?;
            } else if pending.len() < 4 && record.next_attempt_at.is_none_or(|next| next <= now) {
                pending.push(record);
            }
        }
        Ok(pending)
    }

    /// Advances a phase without inferring any new authority.
    /// # Errors
    /// Rejects stale or invalid phase changes.
    pub fn advance_enrollment(
        &self,
        link_id: ApiaryJoinLinkId,
        expected: swarm_domain::ApiaryEnrollmentPhase,
        next: swarm_domain::ApiaryEnrollmentPhase,
    ) -> Result<swarm_domain::ApiaryEnrollment, ApplicationError> {
        self.store
            .advance_apiary_enrollment(link_id, expected, next)
            .map_err(Into::into)
    }

    /// Finishes only after the verified membership receipt has been applied.
    /// # Errors
    /// Returns storage or integrity errors.
    pub fn finish_consented_join(
        &self,
        link_id: ApiaryJoinLinkId,
    ) -> Result<bool, ApplicationError> {
        self.store
            .finish_consented_apiary_join(link_id)
            .map_err(Into::into)
    }

    /// Lists pending outbound Keeper connections without exposing secrets.
    ///
    /// # Errors
    /// Returns an error when local persistence is unavailable.
    pub fn keeper_links(&self) -> Result<Vec<ApiaryKeeperLink>, ApplicationError> {
        self.store.local_apiary_keeper_links().map_err(Into::into)
    }

    /// Loads one private endpoint and bearer secret for server-side transport.
    /// This method must never feed a browser response.
    ///
    /// # Errors
    /// Rejects unknown links and corrupt local state.
    pub fn keeper_link_credential(
        &self,
        link_id: ApiaryJoinLinkId,
    ) -> Result<(String, String), ApplicationError> {
        self.store
            .local_apiary_keeper_link_credential(link_id)
            .map_err(Into::into)
    }

    /// Saves the latest signed Keeper response metadata without changing the
    /// locally pinned endpoint or bearer capability.
    ///
    /// # Errors
    /// Rejects endpoint substitution and persistence failures.
    pub fn record_keeper_link_poll(
        &self,
        remote: &ApiaryJoinLink,
        now: i64,
    ) -> Result<ApiaryKeeperLink, ApplicationError> {
        self.store
            .update_local_apiary_keeper_link(remote, now)
            .map_err(Into::into)
    }

    /// Removes one completed local bootstrap after its invitation is durable.
    ///
    /// # Errors
    /// Rejects unknown links and unavailable persistence.
    pub fn remove_keeper_link(&self, link_id: ApiaryJoinLinkId) -> Result<(), ApplicationError> {
        self.store
            .remove_local_apiary_keeper_link(link_id)
            .map_err(Into::into)
    }

    /// Verifies and pins one deliberately imported connection card for the
    /// local Keeper. This records identity only; membership and authority stay
    /// unchanged until the later invitation handshake succeeds.
    ///
    /// # Errors
    /// Rejects invalid cards, non-Keepers, identity conflicts, and persistence failures.
    pub fn pin_hive_candidate(
        &self,
        card: &HiveConnectionCard,
        now: i64,
    ) -> Result<ApiaryHiveCandidate, ApplicationError> {
        self.store.pin_hive_candidate(card, now).map_err(Into::into)
    }

    /// Lists the current Keeper's pinned Hive identities without treating them
    /// as members or invitation recipients.
    ///
    /// # Errors
    /// Rejects personal/member Hives and unavailable persistence.
    pub fn hive_candidates(&self) -> Result<Vec<ApiaryHiveCandidate>, ApplicationError> {
        self.store.list_hive_candidates().map_err(Into::into)
    }

    /// Lists pinned identities together with the durable invitation state that
    /// determines whether another one-time bundle may be issued.
    ///
    /// # Errors
    /// Rejects non-Keepers and unavailable persistence.
    pub fn hive_candidate_overviews(
        &self,
        now: i64,
    ) -> Result<Vec<ApiaryHiveCandidateOverview>, ApplicationError> {
        self.store
            .list_hive_candidates()?
            .into_iter()
            .map(|candidate| {
                let invitation_pending = self
                    .store
                    .pending_federation_invitation_count(candidate.hive_id, now)?
                    > 0;
                Ok(ApiaryHiveCandidateOverview {
                    candidate,
                    invitation_pending,
                })
            })
            .collect()
    }

    /// Issues one signed, one-time invitation for a Keeper-pinned Hive. The
    /// bearer secret is returned only once and only its digest remains durable.
    ///
    /// # Errors
    /// Rejects non-Keepers, unknown candidates, invalid endpoint configuration,
    /// duplicate pending invitations, and persistence failures.
    pub fn invite_hive_candidate(
        &self,
        invited_hive_id: HiveId,
        keeper_endpoint: &str,
        now: i64,
    ) -> Result<ApiaryInvitationBundle, ApplicationError> {
        self.store
            .issue_apiary_invitation_bundle(invited_hive_id, keeper_endpoint, now, 24 * 60 * 60)
            .map_err(Into::into)
    }

    /// Verifies and durably imports a signed invitation for this exact personal
    /// Hive. This pins Keeper identity only; policy and membership remain
    /// separate explicit steps.
    ///
    /// # Errors
    /// Rejects invalid, expired, misaddressed, duplicate, or unsupported
    /// invitations and non-personal Hives.
    pub fn import_invitation(
        &self,
        bundle: &ApiaryInvitationBundle,
        now: i64,
    ) -> Result<FederationJoinInvitation, ApplicationError> {
        self.store
            .import_apiary_invitation_bundle(bundle, now)
            .map_err(Into::into)
    }

    /// Lists current imported invitations without exposing the one-time secret,
    /// pinned public key, or complete signed envelope.
    ///
    /// # Errors
    /// Returns a persistence error when private invitation state is unavailable.
    pub fn imported_invitations(
        &self,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<Vec<FederationJoinInvitationOverview>, ApplicationError> {
        let hive = self.store.local_hive_identity()?.hive;
        self.store
            .federation_join_invitations(now)?
            .into_iter()
            .map(|invitation| {
                let projects = self
                    .store
                    .federation_project_readiness(invitation.invitation_id)?;
                let readiness = FederationJoinReadiness::evaluate(
                    &hive,
                    &invitation,
                    jira_connection,
                    projects,
                    now,
                );
                Ok(FederationJoinInvitationOverview {
                    invitation,
                    readiness,
                })
            })
            .collect()
    }

    /// Acknowledges the exact policy revision from a current imported
    /// invitation, then returns freshly derived local readiness. No Keeper is
    /// contacted and no membership is granted.
    ///
    /// # Errors
    /// Rejects a stale revision, expired/resolved invitation, identity or
    /// membership mismatch, or unavailable local evidence.
    pub fn accept_imported_policy(
        &self,
        invitation_id: ApiaryInvitationId,
        policy_revision: u64,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<FederationJoinInvitationOverview, ApplicationError> {
        self.store
            .accept_federation_join_policy(invitation_id, policy_revision, now)?;
        self.imported_invitations(jira_connection, now)?
            .into_iter()
            .find(|overview| overview.invitation.invitation_id == invitation_id)
            .ok_or(ApplicationError::Store(
                TaskStoreError::ApiaryInvitationNotFound,
            ))
    }

    /// Re-derives private local readiness and creates one durable signed
    /// submission for transport to the pinned Keeper. Exact retries return the
    /// same submission; no remote state is changed by this command.
    ///
    /// # Errors
    /// Rejects incomplete Jira/project readiness, stale policy or invitation
    /// state, expiry, membership drift, and persistence failures.
    pub fn prepare_imported_join_submission(
        &self,
        invitation_id: ApiaryInvitationId,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<FederationJoinSubmission, ApplicationError> {
        let overview = self
            .imported_invitations(jira_connection, now)?
            .into_iter()
            .find(|overview| overview.invitation.invitation_id == invitation_id)
            .ok_or(ApplicationError::Store(
                TaskStoreError::ApiaryInvitationNotFound,
            ))?;
        self.store
            .prepare_federation_join_submission(invitation_id, &overview.readiness, now)
            .map_err(Into::into)
    }

    /// Consumes one independently signed Hive submission on the Keeper and
    /// returns the durable signed membership receipt plus bounded credential.
    /// The one-time secret and node credential remain adapter-private.
    ///
    /// # Errors
    /// Rejects invalid signatures/secrets, stale policy/catalog identity,
    /// expiry, membership conflicts, and altered replays.
    pub fn consume_remote_join_submission(
        &self,
        submission: &FederationJoinSubmission,
        now: i64,
    ) -> Result<FederationJoinAcceptance, ApplicationError> {
        self.store
            .consume_federation_join_submission(submission, now)
            .map_err(Into::into)
    }

    /// Applies one Keeper-signed acceptance to the invited Hive only after the
    /// receipt and credential pass persistence-owned identity checks.
    ///
    /// # Errors
    /// Rejects invalid or unsolicited receipts, expired credentials,
    /// invitation drift, existing membership, and persistence failures.
    pub fn apply_remote_join_acceptance(
        &self,
        invitation_id: ApiaryInvitationId,
        acceptance: &FederationJoinAcceptance,
        now: i64,
    ) -> Result<LocalApiaryContext, ApplicationError> {
        self.store
            .apply_federation_join_acceptance(invitation_id, acceptance, now)
            .map_err(Into::into)
    }

    /// Creates one Apiary around the current personal Hive. The local operator
    /// becomes Keeper and backend selection is permanent.
    ///
    /// # Errors
    /// Rejects invalid input or a Hive that already belongs to an Apiary.
    pub fn create_from_personal_hive(
        &self,
        name: &str,
        backend: SharedWorkBackend,
        now: i64,
    ) -> Result<LocalApiaryContext, ApplicationError> {
        if backend != SharedWorkBackend::Jira {
            return Err(ApplicationError::SharedWorkBackendUnavailable);
        }
        self.store
            .create_apiary_for_local_hive(name, backend, now)
            .map_err(Into::into)
    }

    /// Renames the Hive owned by this installation without changing any
    /// membership, worker, task, repository, or federation identity.
    ///
    /// # Errors
    /// Rejects invalid public naming/time or unavailable persistence.
    pub fn rename_local_hive(
        &self,
        name: &str,
        now: i64,
    ) -> Result<swarm_domain::HiveIdentity, ApplicationError> {
        self.store.rename_local_hive(name, now).map_err(Into::into)
    }

    /// Reads the local owner's shareable labels, not membership authority.
    ///
    /// # Errors
    /// Returns unavailable or invalid local storage errors.
    pub fn local_public_profile(
        &self,
    ) -> Result<swarm_persistence::LocalPublicHiveProfile, ApplicationError> {
        self.store.local_public_hive_profile().map_err(Into::into)
    }

    /// Saves operator-provided public labels without inferring identity from
    /// private integrations or changing access to the Hive.
    ///
    /// # Errors
    /// Rejects invalid fields, time, or persistence failures.
    pub fn save_local_public_profile(
        &self,
        profile: &swarm_domain::PublicHiveProfile,
        now: i64,
    ) -> Result<swarm_persistence::LocalPublicHiveProfile, ApplicationError> {
        self.store
            .save_local_public_hive_profile(profile, now)
            .map_err(Into::into)
    }

    /// Saves the explicitly reviewed joining profile, replacing only My Hive.
    ///
    /// # Errors
    /// Rejects invalid profile fields or unavailable persistence.
    pub fn save_join_public_profile(
        &self,
        profile: swarm_domain::PublicHiveProfile,
        now: i64,
    ) -> Result<swarm_persistence::LocalPublicHiveProfile, ApplicationError> {
        self.save_local_public_profile(&profile.with_default_join_name(), now)
    }

    /// Renames the current Apiary public label. Only its Keeper can do this;
    /// backend, policy, membership, projects, and signed identity remain fixed.
    ///
    /// # Errors
    /// Rejects invalid input, a personal or Member Hive, or unavailable persistence.
    pub fn rename_local_apiary(
        &self,
        name: &str,
        now: i64,
    ) -> Result<LocalApiaryContext, ApplicationError> {
        self.store
            .rename_local_apiary(name, now)
            .map_err(Into::into)
    }

    /// Returns the persisted blockers that must be cleared before the current
    /// sole Keeper Hive may become personal again.
    ///
    /// # Errors
    /// Rejects a personal Hive, missing Apiary, or unavailable persistence.
    pub fn collapse_readiness(&self) -> Result<ApiaryCollapseReadiness, ApplicationError> {
        let identity = self.store.local_hive_identity()?;
        let apiary_id = identity
            .hive
            .apiary_id
            .ok_or(TaskStoreError::ApiaryNotFound)?;
        self.store
            .apiary_collapse_readiness(apiary_id)
            .map_err(Into::into)
    }

    /// Re-derives collapse readiness inside the store transaction and converts
    /// the sole Keeper Apiary back into a personal Hive.
    ///
    /// # Errors
    /// Rejects non-Keepers, federation blockers, invalid time, or stale state.
    pub fn collapse(&self, now: i64) -> Result<LocalApiaryContext, ApplicationError> {
        self.store.collapse_local_apiary(now).map_err(Into::into)
    }

    /// Lists the current Apiary's authoritative promoted Jira catalog for this
    /// member Hive. Personal Hives do not have a shared catalog.
    ///
    /// # Errors
    /// Rejects a personal Hive or unavailable persistence.
    pub fn promoted_jira_projects(&self) -> Result<Vec<ApiaryJiraProject>, ApplicationError> {
        let identity = self.store.local_hive_identity()?;
        let apiary_id = identity
            .hive
            .apiary_id
            .ok_or(TaskStoreError::ApiaryNotFound)?;
        self.store
            .list_apiary_jira_projects(apiary_id)
            .map_err(Into::into)
    }

    /// Promotes one ready local Jira binding through a single Keeper command.
    /// Store-owned validation keeps catalog insertion and local scope conversion
    /// atomic so a partial promotion cannot be observed.
    ///
    /// # Errors
    /// Rejects non-Keepers, Native or personal Hives, incomplete Jira readiness,
    /// foreign bindings, invalid time, and unavailable persistence.
    pub fn promote_jira_binding(
        &self,
        binding_id: JiraProjectBindingId,
        now: i64,
    ) -> Result<ApiaryJiraProject, ApplicationError> {
        self.store
            .promote_local_jira_binding_to_apiary(binding_id, now)
            .map_err(Into::into)
    }

    /// Lists current invitations and derives readiness from durable state plus
    /// the integration adapter's current connection evidence.
    ///
    /// # Errors
    /// Returns a persistence error when any invitation evidence is unavailable.
    pub fn pending_invitations(
        &self,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<Vec<ApiaryInvitationOverview>, ApplicationError> {
        let identity = self.store.local_hive_identity()?;
        self.store
            .pending_apiary_invitations_for_hive(identity.hive.id, now)?
            .into_iter()
            .map(|invitation| self.overview(invitation, jira_connection, now))
            .collect()
    }

    /// Accepts the exact policy revision required by one current invitation as
    /// the local Hive operator and returns freshly derived readiness.
    ///
    /// # Errors
    /// Rejects stale revisions, foreign invitations, or unavailable evidence.
    pub fn accept_policy(
        &self,
        invitation_id: ApiaryInvitationId,
        policy_revision: u64,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<ApiaryInvitationOverview, ApplicationError> {
        let identity = self.store.local_hive_identity()?;
        let invitation = self.store.accept_apiary_policy(
            invitation_id,
            identity.operator.id,
            policy_revision,
            now,
        )?;
        self.overview(invitation, jira_connection, now)
    }

    /// Re-derives all readiness evidence at command time, then atomically joins
    /// the invited Apiary. A stale browser snapshot can never authorize joining.
    ///
    /// # Errors
    /// Rejects incomplete or stale readiness and persistence conflicts.
    pub fn join(
        &self,
        invitation_id: ApiaryInvitationId,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<LocalApiaryContext, ApplicationError> {
        let invitation = self.store.get_apiary_invitation(invitation_id)?;
        let overview = self.overview(invitation, jira_connection, now)?;
        self.store
            .accept_apiary_invitation(invitation_id, &overview.readiness, now)?;
        self.store.local_apiary_context().map_err(Into::into)
    }

    fn overview(
        &self,
        invitation: ApiaryInvitation,
        jira_connection: JiraConnectionState,
        now: i64,
    ) -> Result<ApiaryInvitationOverview, ApplicationError> {
        let identity = self.store.local_hive_identity()?;
        let apiary = self.store.get_apiary(invitation.apiary_id)?;
        let project_access = self.store.apiary_jira_project_access_ready(apiary.id)?;
        let readiness = ApiaryJoinReadiness::evaluate(
            &identity.hive,
            &apiary,
            Some(&invitation),
            apiary_join_checks(&apiary, jira_connection, project_access),
            now,
        );
        Ok(ApiaryInvitationOverview {
            invitation,
            apiary,
            readiness,
            jira_connection,
        })
    }
}

fn apiary_join_checks(
    apiary: &Apiary,
    jira_connection: JiraConnectionState,
    project_access: bool,
) -> ApiaryJoinChecks {
    let integration = if apiary.shared_work_backend() == SharedWorkBackend::Jira
        && jira_connection == JiraConnectionState::Ready
    {
        ApiaryJoinCheckState::Ready
    } else {
        ApiaryJoinCheckState::Blocked
    };
    ApiaryJoinChecks {
        identity: ApiaryJoinCheckState::Ready,
        integration,
        project_access: if project_access {
            ApiaryJoinCheckState::Ready
        } else {
            ApiaryJoinCheckState::Blocked
        },
        // The local store currently owns both ends of this protocol evidence.
        // Distributed transport will replace this with negotiated compatibility.
        protocol: ApiaryJoinCheckState::Ready,
    }
}

/// One task as a worker files it.
pub struct TaskRequest<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub priority: TaskPriority,
    pub workspace: &'a str,
    pub must_not_touch: &'a [String],
    /// When it is due or who it affects, with what shows it (ADR 0263).
    pub importance: Option<&'a swarm_domain::ProposedImportance>,
}

impl TaskService {
    #[must_use]
    pub const fn new(store: TaskStore) -> Self {
        Self { store }
    }

    #[must_use]
    pub const fn store(&self) -> &TaskStore {
        &self.store
    }

    /// Returns the effective local operator presence policy.
    ///
    /// # Errors
    /// Returns a persistence error when presence cannot be read.
    pub fn operator_presence(&self, now: i64) -> Result<OperatorPresence, ApplicationError> {
        self.store.operator_presence(now).map_err(Into::into)
    }

    /// The Night Watch hours this Hive's Apiary requires, if any.
    ///
    /// # Errors
    /// Returns a persistence or stored-policy error.
    pub fn required_night_watch_hours(
        &self,
    ) -> Result<Option<swarm_domain::NightWatchSchedule>, ApplicationError> {
        self.store.required_night_watch_hours().map_err(Into::into)
    }

    /// Reads the optional operator-configured Night Watch schedule.
    ///
    /// # Errors
    /// Returns a persistence or stored-configuration error.
    pub fn night_watch_configuration(
        &self,
    ) -> Result<Option<swarm_persistence::NightWatchConfiguration>, ApplicationError> {
        self.store.night_watch_configuration().map_err(Into::into)
    }

    /// Saves a validated schedule without changing provider capabilities.
    ///
    /// Saving can put an Apiary's required hours into effect — they wait for
    /// this Hive's time zone — so what is in effect is recorded again.
    ///
    /// # Errors
    /// Refuses moving hours the Apiary requires, and returns a persistence
    /// error; settings and event writes are atomic.
    pub fn set_night_watch_configuration(
        &self,
        config: &swarm_persistence::NightWatchConfiguration,
        now: i64,
    ) -> Result<bool, ApplicationError> {
        let changed = self.store.set_night_watch_configuration(config)?;
        if changed {
            ApiaryService::new(self.store.clone()).enforce_required_policy(now)?;
        }
        Ok(changed)
    }

    /// Sets or clears the operator's explicit presence override.
    ///
    /// # Errors
    /// Returns a persistence error when presence cannot be updated atomically.
    pub fn set_operator_presence(
        &self,
        mode: Option<PresenceMode>,
        now: i64,
    ) -> Result<(OperatorPresence, bool), ApplicationError> {
        let mutation = self.store.set_manual_presence(mode, now)?;
        Ok((mutation.presence, mutation.changed))
    }

    /// Records one authenticated client observation for derived presence.
    ///
    /// # Errors
    /// Returns a capacity or persistence error.
    pub fn observe_operator_device(
        &self,
        device_id: PresenceDeviceId,
        device_class: PresenceDeviceClass,
        state: PresenceObservationState,
        desktop_return: bool,
        now: i64,
    ) -> Result<(OperatorPresence, bool), ApplicationError> {
        let mutation = self.store.record_presence_observation_with_return(
            device_id,
            device_class,
            state,
            desktop_return,
            now,
        )?;
        Ok((mutation.presence, mutation.changed))
    }
    /// Lists the complete local Hive queue for an operator or Queen coordinator.
    ///
    /// # Errors
    /// Returns a persistence error when the task snapshot cannot be read.
    pub fn list_tasks(&self) -> Result<Vec<Task>, ApplicationError> {
        self.store.list_tasks().map_err(Into::into)
    }

    /// Queen owns cross-worker prerequisites; workers must ask her to route them.
    ///
    /// # Errors
    /// Denies ordinary workers, refuses a link whose reason is only which task
    /// goes first (ADR 0265), and propagates atomic graph validation failures.
    pub fn change_task_prerequisite(
        &self,
        principal: AgentPrincipal,
        change: &swarm_domain::TaskPrerequisiteChange,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        require_queen(principal)?;
        if matches!(change.operation, swarm_domain::PrerequisiteOperation::Add) {
            swarm_domain::refuse_only_order(&change.reason)
                .map_err(|error| ApplicationError::TransitionNotPermitted(error.to_string()))?;
        }
        let actor = TaskActivityActor::worker(principal.worker_id);
        self.apply_prerequisite_change(&actor, change, now)?;
        self.block_active_work_on_its_new_prerequisite(change, &actor)
    }

    /// Queen adds or removes a read link: another task this task's worker
    /// may read (ADR 0182). Returns the task's read links after the change.
    ///
    /// # Errors
    /// Refuses anyone but Queen, and propagates the store's refusals.
    pub fn change_task_read_link(
        &self,
        principal: AgentPrincipal,
        change: &swarm_domain::TaskReadLinkChange,
        now: i64,
    ) -> Result<Vec<swarm_domain::TaskReadLink>, ApplicationError> {
        require_queen(principal)?;
        Ok(self.store.change_task_read_link(
            change,
            &TaskActivityActor::worker(principal.worker_id),
            now,
        )?)
    }

    /// The operator adds or removes a read link (ADR 0182).
    ///
    /// # Errors
    /// Propagates the store's refusals.
    pub fn change_operator_task_read_link(
        &self,
        change: &swarm_domain::TaskReadLinkChange,
        now: i64,
    ) -> Result<Vec<swarm_domain::TaskReadLink>, ApplicationError> {
        Ok(self
            .store
            .change_task_read_link(change, &TaskActivityActor::operator(), now)?)
    }

    /// Apply an authenticated operator's explicit prerequisite change.
    ///
    /// # Errors
    /// Propagates atomic graph validation and persistence failures.
    pub fn change_operator_task_prerequisite(
        &self,
        change: &swarm_domain::TaskPrerequisiteChange,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        let actor = TaskActivityActor::operator();
        self.apply_prerequisite_change(&actor, change, now)?;
        self.block_active_work_on_its_new_prerequisite(change, &actor)
    }

    /// An Active task that gains a prerequisite still open is blocked on it
    /// (ADR 0119 Decision 5, changing ADR 0076's "does not rewind Active").
    /// Work that cannot finish only holds its worker's slot, and blocked on
    /// the prerequisite it comes back by itself when that task completes.
    ///
    /// Only these two entry points. A worker naming a prerequisite while it
    /// blocks its own task goes through `record_named_blocker`, which blocks
    /// in the same call, so blocking here too would be a second transition.
    fn block_active_work_on_its_new_prerequisite(
        &self,
        change: &swarm_domain::TaskPrerequisiteChange,
        actor: &TaskActivityActor,
    ) -> Result<Task, ApplicationError> {
        let task = self.store.get_task(change.task_id)?;
        let added_and_open = matches!(change.operation, swarm_domain::PrerequisiteOperation::Add)
            .then(|| {
                task.prerequisites.iter().find(|item| {
                    item.prerequisite_id == change.prerequisite_id
                        && !item.removed
                        && !matches!(item.state, TaskState::Completed | TaskState::Abandoned)
                })
            })
            .flatten();
        let Some(waits_on) = added_and_open.filter(|_| task.state == TaskState::Active) else {
            return Ok(task);
        };
        let waits_on = format!("\"{}\"", waits_on.title);
        self.store
            .transition_task_with_note_as(
                change.task_id,
                TaskState::Blocked,
                &format!(
                    "Blocked on its new prerequisite {waits_on}: Active work that cannot finish only \
                     holds its worker's slot. It comes back to its worker by itself when that task \
                     completes."
                ),
                actor,
            )
            .map_err(Into::into)
    }

    fn apply_prerequisite_change(
        &self,
        actor: &TaskActivityActor,
        change: &swarm_domain::TaskPrerequisiteChange,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        match change.operation {
            // Parked work is finished, so nothing stops it from moving. What
            // waits is its release (ADR 0280).
            swarm_domain::PrerequisiteOperation::Add
                if change.whole_release
                    || self.store.get_task(change.task_id)?.state == TaskState::AwaitingRelease =>
            {
                self.store.hold_release(
                    change.task_id,
                    &swarm_persistence::ReleaseHold {
                        needed: change.prerequisite_id,
                        whole_release: change.whole_release,
                        reason: &change.reason,
                    },
                    actor,
                    now,
                )?;
            }
            swarm_domain::PrerequisiteOperation::Remove
                if self.store.let_release_go(
                    change.task_id,
                    change.prerequisite_id,
                    &change.reason,
                    actor,
                    now,
                )? => {}
            swarm_domain::PrerequisiteOperation::Add => self.store.add_task_prerequisite(
                change.task_id,
                change.prerequisite_id,
                &change.reason,
                actor,
                now,
            )?,
            swarm_domain::PrerequisiteOperation::Remove => self.store.remove_task_prerequisite(
                change.task_id,
                change.prerequisite_id,
                &change.reason,
                actor,
                now,
            )?,
        }
        self.store.get_task(change.task_id).map_err(Into::into)
    }

    /// Queen records explicit shared operator gates without sharing permissions.
    ///
    /// # Errors
    /// Refuses ordinary workers, stale evidence and invalid blocker links.
    pub fn change_task_decision_link(
        &self,
        principal: AgentPrincipal,
        change: &swarm_domain::TaskDecisionLinkChange,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        require_queen(principal)?;
        self.apply_decision_link_change(
            &TaskActivityActor::worker(principal.worker_id),
            change,
            now,
        )
    }

    /// Apply an authenticated operator's explicit shared decision blocker change.
    ///
    /// # Errors
    /// Refuses stale evidence and invalid blocker links atomically.
    pub fn change_operator_task_decision_link(
        &self,
        change: &swarm_domain::TaskDecisionLinkChange,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        self.apply_decision_link_change(&TaskActivityActor::operator(), change, now)
    }

    fn apply_decision_link_change(
        &self,
        actor: &TaskActivityActor,
        change: &swarm_domain::TaskDecisionLinkChange,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        match change.operation {
            swarm_domain::TaskDecisionLinkOperation::Add => self.store.add_task_decision_link(
                change.task_id,
                change.decision_id,
                &change.reason,
                &change.expected_evidence_revision,
                actor,
                now,
            )?,
            swarm_domain::TaskDecisionLinkOperation::Remove => {
                self.store.remove_task_decision_link(
                    change.task_id,
                    change.decision_id,
                    &change.reason,
                    &change.expected_evidence_revision,
                    actor,
                    now,
                )?;
            }
        }
        self.store.get_task(change.task_id).map_err(Into::into)
    }

    /// Settled work, which the board fetches once rather than on every poll.
    ///
    /// # Errors
    /// Returns a persistence error when the board cannot be read.
    pub fn list_settled_tasks(&self) -> Result<Vec<Task>, ApplicationError> {
        self.store.list_settled_tasks().map_err(Into::into)
    }

    /// The browser board's working set: everything except settled work.
    ///
    /// # Errors
    /// Returns a persistence error when the board cannot be read.
    pub fn list_board_tasks(&self) -> Result<Vec<Task>, ApplicationError> {
        self.store.list_board_tasks().map_err(Into::into)
    }

    /// Lists the bounded recovery shelf for local, non-Jira work.
    ///
    /// # Errors
    /// Returns a persistence error when the recovery snapshot cannot be read.
    pub fn list_removed_local_tasks(&self) -> Result<Vec<Task>, ApplicationError> {
        self.store.list_removed_local_tasks().map_err(Into::into)
    }

    /// Creates a validated local draft through the shared application boundary.
    ///
    /// # Errors
    /// Propagates validation or persistence failures.
    pub fn create_operator_task(
        &self,
        title: &str,
        description: &str,
        priority: TaskPriority,
        workspace: &str,
    ) -> Result<Task, ApplicationError> {
        self.store
            .create_task_with_details_as(
                title,
                description,
                priority,
                workspace,
                &TaskActivityActor::operator(),
            )
            .map_err(Into::into)
    }

    /// Updates supplied task details through the shared application boundary.
    ///
    /// # Errors
    /// Propagates validation and persistence failures.
    pub fn update_operator_task(
        &self,
        task_id: TaskId,
        update: &swarm_domain::TaskDetailsUpdate,
    ) -> Result<Task, ApplicationError> {
        self.store
            .update_task_details_as(task_id, update, &TaskActivityActor::operator())
            .map_err(Into::into)
    }
    /// Removes one task from the active Hive while retaining its source and audit history.
    ///
    /// # Errors
    /// Propagates lifecycle and persistence failures.
    pub fn remove_operator_task(&self, task_id: TaskId) -> Result<(), ApplicationError> {
        self.store
            .remove_task_as(task_id, &TaskActivityActor::operator(), "")
            .map_err(Into::into)
    }

    /// Moves one open task to the front of the delivery order.
    ///
    /// Queen's lever for urgency, and she had none. Delivery orders by
    /// `position`, never by `priority` — she set HIGH on a task, watched it sit
    /// eight deep because she filed it last, and the only way to move it
    /// forward was to Block something else, which makes the board lie about why
    /// that work is waiting.
    ///
    /// Deliberately a promote rather than a reorder. A full reorder needs the
    /// complete open set in order and can corrupt it if the caller gets the
    /// list wrong; "put this first" cannot.
    ///
    /// ⚠️ A DRAFT IS REFUSED (ADR 0135). "Promote" reads as moving a draft on,
    /// and the reply said `promoted: true`, so Queen promoted two drafts three
    /// times on 2026-11-01 and believed they had moved. They stayed Draft until
    /// she made them Ready eleven minutes later. Returns the task so the reply
    /// can state what it now is.
    ///
    /// # Errors
    /// Denies a non-Queen caller, refuses a Draft, and propagates the
    /// reordering rules.
    pub fn promote_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        reason: &str,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        require_queen(principal)?;
        if self.store.get_task(task_id)?.state == TaskState::Draft {
            return Err(ApplicationError::Refused(
                "swarm_promote_task only puts a task first in the order work is handed out and never changes its state, so it is refused on a Draft (ADR 0135). To triage this draft, use swarm_transition_task with state ready, blocked naming the unfinished task it waits on with prerequisite_id (ADR 0152), or abandoned if it should not be done."
                    .to_owned(),
            ));
        }
        match self.store.place_task_first(
            task_id,
            swarm_domain::ReadyPlacedBy::Queen,
            &TaskActivityActor::worker(principal.worker_id),
            reason,
            now,
        ) {
            Ok(()) => self.store.get_task(task_id).map_err(Into::into),
            Err(
                error @ (TaskStoreError::NotWaitingToStart | TaskStoreError::InvalidPlacingReason),
            ) => Err(ApplicationError::Refused(error.to_string())),
            Err(error) => Err(error.into()),
        }
    }

    /// Records why a reviewer does not consider shipped work finished.
    ///
    /// Queen's only lever for "shipped but not done". Before this there was
    /// none: a task already in Review cannot be transitioned to Review, and
    /// nothing else annotates a task, so a hold lived only in prose between
    /// sessions and vanished when the shipped-work sweep closed the task.
    ///
    /// The hold does not stop the sweep, on the operator's ruling — closing
    /// shipped work without a human round trip is what makes unattended running
    /// possible. It makes the reason survive the close.
    ///
    /// # Errors
    /// Denies a non-Queen caller and propagates persistence failures.
    pub fn hold_reviewed_work(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        reason: &str,
        now: i64,
    ) -> Result<(), ApplicationError> {
        require_queen(principal)?;
        self.store
            .hold_reviewed_work(
                task_id,
                &TaskActivityActor::worker(principal.worker_id),
                reason,
                now,
            )
            .map_err(Into::into)
    }

    /// Withdraws a hold, so the work closes with nothing to explain.
    ///
    /// # Errors
    /// Denies a non-Queen caller and propagates persistence failures.
    pub fn release_reviewed_work_hold(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<bool, ApplicationError> {
        require_queen(principal)?;
        self.store
            .release_reviewed_work_hold(task_id)
            .map_err(Into::into)
    }

    /// Retires a task Queen has been told should not exist any more.
    ///
    /// Soft-delete, per the operator's ruling: the row keeps its history and
    /// leaves the live board, rather than becoming a sixth lifecycle state that
    /// every query, filter and summary has to learn.
    ///
    /// This existed for the operator and not for Queen, so an operator ruling
    /// of "retire these four" could only be carried out by moving them to
    /// Blocked with a note saying they were retired — a lie on the board, since
    /// Blocked means work waiting on something and the next reader will try to
    /// unblock it. Worse, drafts are now part of Queen's review set, so a
    /// retired-but-undeletable task would be re-triaged on every future review,
    /// forever.
    ///
    /// # Errors
    /// Denies a worker caller, and propagates lifecycle and persistence
    /// failures — including the refusal to retire Active or Review work, which
    /// must be moved out of flight first.
    pub fn retire_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        reason: &str,
    ) -> Result<(), ApplicationError> {
        if principal.role != WorkerRole::Queen {
            return Err(ApplicationError::NotAuthorized);
        }
        self.store
            .remove_task_as(
                task_id,
                &TaskActivityActor::worker(principal.worker_id),
                reason,
            )
            .map_err(Into::into)
    }

    /// Returns one removed local task to the active Hive board.
    ///
    /// # Errors
    /// Propagates missing-task, Jira-authority, and persistence failures.
    pub fn restore_operator_task(&self, task_id: TaskId) -> Result<Task, ApplicationError> {
        self.store
            .restore_task_as(task_id, &TaskActivityActor::operator())
            .map_err(Into::into)
    }

    /// The operator has done what a blocked task was waiting on them for
    /// (ADR 0119). The task comes back to its worker if nothing else holds it.
    ///
    /// # Errors
    /// Refuses a task that owes the operator nothing, and propagates persistence failures.
    pub fn complete_operator_wait(
        &self,
        task_id: TaskId,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        self.store.complete_operator_wait(task_id, now)?;
        self.store.get_task(task_id).map_err(Into::into)
    }

    /// The operator answered what a blocked task was waiting on them for in
    /// their own words, instead of doing it (ADR 0196). The task comes back to
    /// its worker with their answer, if nothing else holds it.
    ///
    /// # Errors
    /// Refuses an empty or over-long answer and a task that owes the operator
    /// nothing, and propagates persistence failures.
    pub fn answer_operator_wait(
        &self,
        task_id: TaskId,
        answer: &str,
        images: &[swarm_persistence::NewDecisionImage],
        now: i64,
    ) -> Result<Task, ApplicationError> {
        self.store
            .answer_operator_wait_with_images(task_id, answer, images, now)?;
        self.store.get_task(task_id).map_err(Into::into)
    }

    /// Assigns a local task to a stable worker profile.
    ///
    /// # Errors
    /// Propagates task lifecycle and persistence failures.
    pub fn assign_operator_task(
        &self,
        task_id: TaskId,
        worker_id: WorkerId,
        shared: bool,
    ) -> Result<Task, ApplicationError> {
        // The board's "Shared" choice routes to the worker's repository; a
        // named worker is pinned, where its repository is shared (ADR 0198).
        let pin_reason = (!shared).then_some(OPERATOR_PIN_REASON);
        self.store
            .route_task_as(
                task_id,
                worker_id,
                pin_reason,
                &TaskActivityActor::operator(),
            )
            .map(|(task, _)| task)
            .map_err(Into::into)
    }

    /// Returns an operator task to the unassigned Hive queue.
    ///
    /// # Errors
    ///
    /// Propagates task validation and persistence failures.
    pub fn unassign_operator_task(&self, task_id: TaskId) -> Result<Task, ApplicationError> {
        self.store
            .unassign_task_as(task_id, &TaskActivityActor::operator())
            .map_err(Into::into)
    }

    /// Applies one domain-valid task transition for the operator or Queen.
    ///
    /// # Errors
    /// Propagates lifecycle and persistence failures.
    pub fn transition_operator_task(
        &self,
        task_id: TaskId,
        target: TaskState,
    ) -> Result<Task, ApplicationError> {
        self.transition_operator_task_with_note(task_id, target, "")
    }
    /// Applies one domain-valid task transition with an optional audit note.
    ///
    /// # Errors
    /// Propagates lifecycle, note validation, and persistence failures.
    pub fn transition_operator_task_with_note(
        &self,
        task_id: TaskId,
        target: TaskState,
        note: &str,
    ) -> Result<Task, ApplicationError> {
        require_completion_evidence(&self.store, target, task_id, note)?;
        self.store
            .transition_task_with_note_as(task_id, target, note, &TaskActivityActor::operator())
            .map_err(Into::into)
    }
    /// The operator changes what a Blocked task waits on, in place (ADR 0239).
    ///
    /// # Errors
    /// Refuses a task that is not Blocked and a note that names no wait, and
    /// propagates persistence failures.
    pub fn change_operator_task_wait(
        &self,
        task_id: TaskId,
        note: &str,
    ) -> Result<Task, ApplicationError> {
        self.store
            .change_block_wait(task_id, note, &TaskActivityActor::operator())
            .map_err(Into::into)
    }
    /// Lists the work visible to an agent. Queen sees the Hive queue; workers see only their
    /// current session assignment.
    ///
    /// # Errors
    /// Returns a persistence error when the task snapshot cannot be read.
    pub fn list_visible_tasks(
        &self,
        principal: AgentPrincipal,
    ) -> Result<Vec<Task>, ApplicationError> {
        if principal.role == WorkerRole::Queen {
            return self.list_tasks();
        }
        if principal.active_session_id.is_none() {
            return Ok(Vec::new());
        }
        // Only this worker's unfinished rows: the rule below could accept no
        // other, and reading the whole board to discard it cost seconds per
        // call on a long-lived Hive (ADR 0137).
        Ok(self
            .store
            .list_unfinished_tasks_assigned_to(principal.worker_id)?
            .into_iter()
            .filter(|task| acts_on(principal, task))
            .collect())
    }

    /// The one task a principal may act on, by the same rule as
    /// `list_visible_tasks`, reading only that task.
    ///
    /// ⚠️ EVERY ACT GATE ASKS THIS, SO IT MUST NEVER READ THE BOARD. Transitions,
    /// notes, evidence and messages each asked `list_visible_tasks` and looked
    /// for one id in the answer, which projected every task on the Hive to
    /// answer a question about one: about 4 s of CPU per call at 2,000 tasks,
    /// holding the store the whole time (ADR 0137).
    ///
    /// # Errors
    /// Returns a persistence error when the task cannot be read.
    pub fn visible_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<Option<Task>, ApplicationError> {
        let task = match self.store.get_task(task_id) {
            Ok(task) => task,
            Err(TaskStoreError::NotFound) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Ok((principal.role == WorkerRole::Queen || acts_on(principal, &task)).then_some(task))
    }

    /// Every task a principal may READ, which is not the same set as the ones
    /// it may act on.
    ///
    /// ⚠️ READ AND ACT WERE ONE GATE, AND THAT IS THE WHOLE DEFECT THIS EXISTS
    /// TO AVOID. `list_visible_tasks` answers "what may this agent see", and
    /// `visible_task_id` — the check every transition, note and evidence record
    /// runs through — answers "what may this agent touch" by calling it. Widening
    /// that one function to give a worker board-wide READING would have handed it
    /// board-wide WRITING in the same line, silently, and nothing in the type
    /// system would have said so. So reading gets its own function and every
    /// mutating path keeps calling the old one.
    ///
    /// Queen sees everything because she may move everything. A `board_read`
    /// worker sees everything and may still move only its own assignment.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn list_tasks_readable_by(
        &self,
        principal: AgentPrincipal,
    ) -> Result<Vec<Task>, ApplicationError> {
        if self.reads_the_board(principal) {
            return self.list_tasks();
        }
        // An outside tool holds no assignment; what it may read is what it
        // filed (ADR 0126). Acting still goes through list_visible_tasks.
        if self.files_by_intake(principal) {
            return Ok(self.store.list_tasks_filed_by(principal.worker_id)?);
        }
        self.list_visible_tasks(principal)
    }

    /// Whether `task_id` is in `list_tasks_readable_by(principal)`, reading
    /// only that task wherever the answer allows (ADR 0137).
    ///
    /// ⚠️ THE SAME THREE BRANCHES, IN THE SAME ORDER, AS THE LIST ABOVE. A
    /// reader that answered differently here would make a task appear in a
    /// worker's list and then refuse its history, or the reverse. A test holds
    /// the two to each other across principals and tasks.
    fn task_readable_by(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<bool, ApplicationError> {
        if self.reads_the_board(principal) {
            return match self.store.get_task(task_id) {
                Ok(_) => Ok(true),
                Err(TaskStoreError::NotFound) => Ok(false),
                Err(error) => Err(error.into()),
            };
        }
        if self.files_by_intake(principal) {
            // Already bounded by FILED_TASKS_LIMIT, so it stays a list.
            return Ok(self
                .store
                .list_tasks_filed_by(principal.worker_id)?
                .iter()
                .any(|task| task.id == task_id));
        }
        Ok(self.visible_task(principal, task_id)?.is_some())
    }

    /// Whether this principal reads the whole board rather than only its own
    /// assignment: Queen, or a worker granted `board_read`.
    #[must_use]
    pub fn reads_the_board(&self, principal: AgentPrincipal) -> bool {
        // Read from the store rather than from the principal, so revoking the
        // capability takes effect on the next call instead of when a long-lived
        // session happens to end.
        principal.role == WorkerRole::Queen
            || self
                .store
                .get_worker_profile(principal.worker_id)
                .is_ok_and(|profile| profile.board_read)
    }

    /// Whether this principal may READ one task, by either route.
    ///
    /// ⚠️ ONE TOOL, FOUR GATES. `swarm_read_task_history` calls four separate
    /// application methods — the activity log, the evidence record, the message
    /// exchange and the returned-review request — and each carried its own copy
    /// of "is this yours". Widening the first and stopping there produced a
    /// board reader that got an authorisation error from a tool it had just
    /// been granted, which is worse than a plain refusal: the capability looks
    /// broken rather than absent. This is the single answer all four now ask.
    ///
    /// It is a READ check. Nothing here decides what may be changed.
    ///
    /// # Errors
    /// Returns `NotAuthorized` when the task is neither readable nor this
    /// worker's own.
    fn may_read_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<(), ApplicationError> {
        if self.task_readable_by(principal, task_id)? {
            return Ok(());
        }
        // A task the board has NAMED as this worker's own blocker is readable.
        // Seeing that you are blocked, being told which task you wait on, and
        // then being refused that task is the prerequisite primitive working
        // against the worker it exists to inform.
        if self
            .store
            .worker_waits_on_task(principal.worker_id, task_id)
            .unwrap_or(false)
        {
            return Ok(());
        }
        // A task Queen or the operator linked to this worker's own task for it
        // to read (ADR 0182). Only they set a link, so the worker cannot open
        // a task by naming it in text it can edit.
        if self
            .store
            .worker_reads_linked_task(principal.worker_id, task_id)
            .unwrap_or(false)
        {
            return Ok(());
        }
        self.task_this_worker_finished(principal, task_id)?;
        Ok(())
    }

    /// The task this worker owns, INCLUDING one it has just finished.
    ///
    /// `list_visible_tasks` hides completed work from a worker on purpose: its
    /// assignment is what it may act on, and finished work is not that. But
    /// `swarm_draft_email_reply` requires the task to be completed with its
    /// deployment recorded — and recording a deployment completes the task. So
    /// the precondition the tool demands was the exact condition that removed
    /// the task from the caller's reach, and no ordering existed that worked:
    /// draft first and it is not yet completed, complete first and it is gone.
    /// A worker following its own dispatch instruction got "not authorized",
    /// which reads as a deliberate permission rather than a trap.
    ///
    /// Deliberately narrow. Same ownership rule as visibility — this worker,
    /// this session — with only the completed clause lifted, so it reaches the
    /// task the caller just finished and nothing else. Widening visibility
    /// generally would have been the wrong fix: workers seeing only their
    /// current assignment is load-bearing, and this is one tool needing one
    /// exception.
    ///
    /// # Errors
    /// Returns `NotAuthorized` when the task is not this worker's own.
    /// Work this worker finished, newest first.
    ///
    /// Exists so an empty task list can explain itself. A worker whose only
    /// assignment closes sees the same empty list as one that never had work,
    /// and the difference between "you are done" and "you were cut off" is not
    /// visible from the list alone.
    ///
    /// Keyed on the WORKER rather than the session, for the same reason
    /// `task_this_worker_finished` is: the question is "did I do this", and
    /// that answer survives a restart.
    ///
    /// # Errors
    /// Returns a persistence error when the tasks cannot be read.
    pub fn tasks_this_worker_finished(
        &self,
        principal: AgentPrincipal,
    ) -> Result<Vec<Task>, ApplicationError> {
        let mut finished = self
            .store
            .list_finished_tasks_assigned_to(principal.worker_id)?
            .into_iter()
            .filter(|task| {
                task.assigned_worker_id == Some(principal.worker_id)
                    && task.state == TaskState::Completed
            })
            .collect::<Vec<_>>();
        finished.sort_by_key(|task| std::cmp::Reverse(task.updated_at));
        Ok(finished)
    }

    /// # Errors
    /// Returns `NotAuthorized` when this worker did not do the work, or a
    /// persistence error when the task cannot be read.
    pub fn task_this_worker_finished(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<Task, ApplicationError> {
        let task = self.store.get_task(task_id)?;
        if principal.role == WorkerRole::Queen {
            return Ok(task);
        }
        // The WORKER, not the worker-and-session. Visibility is session-scoped
        // because it answers "what may I act on now", and a new session is not
        // holding the old one's assignment. This answers a different question —
        // "did I do this work" — and the answer does not change when the fleet
        // restarts. Keying on the session here meant a worker could never write
        // the reply for anything it finished before a restart, which is exactly
        // when a person has been waiting longest. Found by a reload on
        // 2026-08-25: session 01a03637 ended, 01a0389d began, and the reply to
        // an email from 22 August became unwritable.
        let owned = task.assigned_worker_id == Some(principal.worker_id);
        owned.then_some(task).ok_or(ApplicationError::NotAuthorized)
    }

    /// A draft this worker filed and nobody has routed yet.
    ///
    /// `create_task` lets a worker record work it noticed, as an unassigned
    /// draft for Queen to route. The filer could not then correct it: a draft is
    /// nobody's assignment, so it fails the visibility check, and it was never
    /// finished, so it fails `task_this_worker_finished` too.
    ///
    /// So the one party who knows the ticket is wrong — the one who wrote it —
    /// was the only party who could not say so.
    ///
    /// ⚠️ DRAFT ONLY. The moment Queen routes it this stops applying and the
    /// ordinary assignment rules govern, which is what keeps this from being a
    /// way to reach into live work.
    ///
    /// # Errors
    /// Denies a task that is not an unrouted draft this worker filed, and
    /// propagates persistence failures.
    pub fn unrouted_draft_this_worker_filed(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<Task, ApplicationError> {
        if self
            .store
            .worker_owns_unrouted_draft(task_id, principal.worker_id)?
        {
            return Ok(self.store.get_task(task_id)?);
        }
        Err(ApplicationError::NotAuthorized)
    }

    /// Reads one task's history, including the notes workers wrote on it.
    ///
    /// Queen's job is to accept or reject finished work, and the outcome
    /// notification only carries an excerpt of the handoff — it has to, because
    /// pasting whole handoffs put 128 KB through her terminal in a day. The
    /// excerpt points at task history, and until now nothing let her read it,
    /// so she was asked to judge work on evidence she could not see.
    ///
    /// History is evidence, not authority to act. Queen sees any task; a worker
    /// retains read access through its durable task ownership after completion
    /// or session replacement, just as for reading its finished-work evidence.
    ///
    /// # Errors
    /// Denies a task the caller cannot see, and propagates persistence failures.
    pub fn read_task_history(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        limit: usize,
    ) -> Result<swarm_domain::TaskActivityPage, ApplicationError> {
        // A reader granted the whole board reads the whole board's history.
        // Anyone else is held to their own assignment exactly as before —
        // `task_this_worker_finished` is the same check it has always been, and
        // this is an additional way in rather than a relaxation of it.
        self.may_read_task(principal, task_id)?;
        Ok(self.store.list_task_activity(task_id, limit)?)
    }

    /// Sends a worker's own task message, optionally answering one exact review.
    ///
    /// # Errors
    /// Refuses non-worker callers and persistence/correlation failures.
    pub fn message_queen_from_worker(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        body: &str,
        reply_to: Option<&str>,
        now: i64,
    ) -> Result<swarm_persistence::TaskMessage, ApplicationError> {
        if principal.role != WorkerRole::Worker {
            return Err(ApplicationError::NotAuthorized);
        }
        Ok(self.store.message_queen_from_worker(
            task_id,
            principal.worker_id,
            body,
            reply_to,
            now,
        )?)
    }

    /// Queen reconciles a specific uncertain delivery after inspecting its content.
    ///
    /// # Errors
    /// Denies workers and propagates persistence or reason validation errors.
    pub fn reconcile_task_message(
        &self,
        principal: AgentPrincipal,
        message_id: &str,
        claim_id: Option<&str>,
        retry_may_duplicate: bool,
        reason: &str,
        now: i64,
    ) -> Result<bool, ApplicationError> {
        if principal.role != WorkerRole::Queen {
            return Err(ApplicationError::NotAuthorized);
        }
        Ok(self.store.reconcile_task_message(
            message_id,
            claim_id,
            retry_may_duplicate,
            reason,
            now,
        )?)
    }

    /// Reads the current review request for Queen or its assigned worker.
    ///
    /// # Errors
    /// Denies another worker's task and returns persistence failures.
    pub fn read_returned_review_request(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<Option<swarm_persistence::ReturnedReviewRequest>, ApplicationError> {
        let task = self.store.get_task(task_id)?;
        if principal.role != WorkerRole::Queen
            && task.assigned_worker_id != Some(principal.worker_id)
            && self.may_read_task(principal, task_id).is_err()
        {
            return Err(ApplicationError::NotAuthorized);
        }
        Ok(self.store.returned_review_request(task_id)?)
    }

    /// Reads the Queen-worker exchange recorded on a task.
    ///
    /// Same visibility rule as the history it accompanies. Separate from
    /// `events` for the same reason evidence is: a message is not a state
    /// change, and folding it into the activity log would make an exchange
    /// read as something that moved the work.
    ///
    /// # Errors
    /// Denies a task the caller cannot see, and returns persistence failures.
    pub fn read_task_messages(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<Vec<swarm_persistence::TaskMessage>, ApplicationError> {
        self.may_read_task(principal, task_id)?;
        Ok(self.store.task_messages(task_id)?)
    }

    /// Counts the waiting messages among these as delivered to the agent that
    /// has just read them, so they are not typed to it again (ADR 0271). Says
    /// how many. An agent with no running session has nowhere for them to have
    /// arrived.
    ///
    /// # Errors
    /// Propagates persistence failures; the messages are then typed as before.
    pub fn deliver_messages_read_on_task(
        &self,
        principal: AgentPrincipal,
        messages: &[swarm_persistence::TaskMessage],
        now: i64,
    ) -> Result<usize, ApplicationError> {
        let Some(session) = principal.active_session_id else {
            return Ok(0);
        };
        let waiting = messages
            .iter()
            .filter(|message| message.delivery_state == "queued")
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        Ok(self
            .store
            .deliver_messages_read_on_task(principal.worker_id, session, &waiting, now)?)
    }

    /// Counts an answered card as delivered to the worker that filed it and
    /// has just read it, so it is not typed to it again (ADR 0323). Returns
    /// what the typed line would have told it, or `None` when this read
    /// delivered nothing.
    ///
    /// # Errors
    /// Propagates persistence failures; the answer is then typed as before.
    pub fn deliver_answer_read(
        &self,
        principal: AgentPrincipal,
        decision: DecisionRequestId,
        now: i64,
    ) -> Result<Option<swarm_persistence::DecisionDispatch>, ApplicationError> {
        let Some(session) = principal.active_session_id else {
            return Ok(None);
        };
        Ok(self
            .store
            .deliver_answer_read(principal.worker_id, session, decision, now)?)
    }

    /// Reads the completion evidence that sits BESIDE a task's activity log.
    ///
    /// Same visibility rule as the history it accompanies. Separate because it
    /// is not activity: claiming an exemption, approving one and recording a
    /// deployment write their own tables and no event, so a caller reading only
    /// the log sees an accurate list of transitions and concludes there is no
    /// evidence. That inference cost a real misfiling.
    ///
    /// # Errors
    /// Denies a task the caller cannot see, and returns persistence failures.
    pub fn read_task_evidence(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<swarm_persistence::TaskEvidenceRecord, ApplicationError> {
        self.may_read_task(principal, task_id)?;
        Ok(self.store.task_evidence_record(task_id)?)
    }

    /// Approves a worker's claim that a task had nothing to deploy.
    ///
    /// The completion gate exists so nothing is recorded as done without
    /// evidence, and for shipping work the deployment is that evidence. Work
    /// that ships nothing — documentation, an investigation, a duplicate,
    /// a "verified, not applicable" finding — has none, so a worker claims an
    /// exemption and somebody else agrees to it. The store has enforced that
    /// from the start; nothing above it could ever say yes, so non-shipping
    /// work could be finished and never completed.
    ///
    /// Queen approves. A worker cannot approve its own claim, which is the
    /// whole point of a second pair of eyes; the operator can, so a wedged
    /// Queen cannot strand finished work.
    ///
    /// # Errors
    /// Denies a worker caller, denies a task the caller cannot see, and
    /// propagates persistence failures.
    pub fn approve_completion_exemption(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        basis: &str,
    ) -> Result<swarm_persistence::CompletionEvidence, ApplicationError> {
        if principal.role != WorkerRole::Queen {
            return Err(ApplicationError::NotAuthorized);
        }
        if self.visible_task(principal, task_id)?.is_none() {
            return Err(ApplicationError::NotAuthorized);
        }
        Ok(self.store.approve_completion_exemption(
            task_id,
            "queen",
            basis,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0)),
        )?)
    }

    /// Lists the local roster for Queen coordination.
    ///
    /// # Errors
    /// Denies worker callers and propagates persistence failures.
    pub fn list_workers(
        &self,
        principal: AgentPrincipal,
    ) -> Result<Vec<WorkerProfile>, ApplicationError> {
        require_queen(principal)?;
        self.store.list_worker_profiles().map_err(Into::into)
    }

    /// Queen-only durable Scout routing evidence; not permission to dispatch.
    ///
    /// # Errors
    /// Denies ordinary workers and propagates persistence failures.
    pub fn scout_routing_facts(
        &self,
        principal: AgentPrincipal,
        now: i64,
    ) -> Result<Option<swarm_persistence::ScoutRoutingFacts>, ApplicationError> {
        require_queen(principal)?;
        self.store.scout_routing_facts(now).map_err(Into::into)
    }

    /// Creates a draft in the local Hive.
    ///
    /// Open to any worker, not only Queen. A worker that discovers follow-up
    /// work — in its own repository or another — had no way to record it and
    /// simply lost it. The operator hit this directly: a worker asked to file
    /// architecture tasks found no tool for it and stalled.
    ///
    /// A draft is inert. It is not assigned, not queued, and cannot be worked
    /// until someone readies it, so recording work is not routing it. Routing
    /// stays Queen's, which is the authority boundary that matters here.
    ///
    /// # Errors
    /// Propagates validation or persistence failures.
    pub fn create_task(
        &self,
        principal: AgentPrincipal,
        title: &str,
        description: &str,
        priority: TaskPriority,
        workspace: &str,
    ) -> Result<Task, ApplicationError> {
        self.file_task(
            principal,
            &TaskRequest {
                title,
                description,
                priority,
                workspace,
                must_not_touch: &[],
                importance: None,
            },
        )
    }

    /// Files a draft as [`TaskService::create_task`] does, carrying the paths
    /// its work must not touch (ADR 0172) and what the filer proposes about its
    /// due date and who it affects (ADR 0263). The filer is the one caller
    /// other than Queen who sets the paths, and only here, at filing.
    ///
    /// # Errors
    /// Refuses unusable patterns and an unusable proposal before anything is
    /// written, and propagates validation or persistence failures.
    pub fn file_task(
        &self,
        principal: AgentPrincipal,
        request: &TaskRequest<'_>,
    ) -> Result<Task, ApplicationError> {
        self.file_task_for(principal, request, None)
    }

    /// Files a draft as [`TaskService::file_task`] does, held from the start
    /// by the worker the operator chose for it (ADR 0333), so going Ready
    /// never shares it.
    ///
    /// # Errors
    /// As [`TaskService::file_task`], and refuses a choice of worker Swarm
    /// cannot confirm is the operator's.
    pub fn file_task_for(
        &self,
        principal: AgentPrincipal,
        request: &TaskRequest<'_>,
        choice: Option<swarm_persistence::FiledChoice<'_>>,
    ) -> Result<Task, ApplicationError> {
        let patterns =
            validate_must_not_touch(request.must_not_touch).map_err(ApplicationError::Refused)?;
        if let Some(proposal) = request.importance {
            task_importance::ensure_usable(proposal)?;
        }
        let task = self.store.file_task_as(
            &TaskFiling {
                title: request.title,
                description: request.description,
                priority: request.priority,
                workspace: request.workspace,
                must_not_touch: &patterns,
                importance: request.importance,
                choice,
            },
            &TaskActivityActor::worker(principal.worker_id),
        )?;
        // Filing is the whole of what a worker can do here, so it has to reach
        // the one who routes. Queen already sees drafts; nothing told her one
        // was waiting, and a worker has no other channel to her. Queen filing
        // her own draft needs no such notice.
        if principal.role != WorkerRole::Queen
            && let Some(session_id) = principal.active_session_id
        {
            self.store.record_worker_filed_draft_attention(
                task.id,
                principal.worker_id,
                session_id,
            )?;
        }
        Ok(task)
    }

    /// Assigns a task to a stable worker, whether running or sleeping.
    ///
    /// # Errors
    /// Denies worker callers and invalid persistence changes.
    pub fn assign_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        worker_id: WorkerId,
    ) -> Result<Task, ApplicationError> {
        self.route_task(principal, task_id, worker_id, None)
            .map(|(task, _)| task)
    }

    /// Routes a task as Queen named it, and says what that did (ADR 0198).
    ///
    /// Where the named worker's repository is shared, untouched work becomes
    /// Shared unless `pin_reason` pins it to that worker alone.
    ///
    /// # Errors
    /// Rejects non-Queen principals, unknown workers and invalid pin reasons,
    /// and propagates assignment failures.
    pub fn route_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        worker_id: WorkerId,
        pin_reason: Option<&str>,
    ) -> Result<(Task, swarm_persistence::TaskRouting), ApplicationError> {
        require_queen(principal)?;
        self.store.get_worker_profile(worker_id)?;
        self.store
            .route_task_as(
                task_id,
                worker_id,
                pin_reason,
                &TaskActivityActor::worker(principal.worker_id),
            )
            .map_err(Into::into)
    }

    /// Pins a task to the worker the operator chose, on their word that
    /// `source` cites: `message <full id>` or `decision <full id>`. It holds
    /// whatever kind of workers the repository has and whatever that worker
    /// is doing, and only the operator moves it after (ADR 0333).
    ///
    /// # Errors
    /// Rejects non-Queen principals, unknown workers, and a source that is not
    /// a message or decision Swarm confirms carries the operator's word.
    pub fn pin_by_operators_word(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        worker_id: WorkerId,
        source: &str,
    ) -> Result<(Task, swarm_persistence::TaskRouting), ApplicationError> {
        require_queen(principal)?;
        self.store.get_worker_profile(worker_id)?;
        let word = swarm_persistence::OperatorsWord::cited(source).ok_or_else(|| {
            ApplicationError::Refused(
                "operator_source cites the operator's word naming the worker: \"message <full \
                 id>\" for a message Swarm marks operator_word, or \"decision <full id>\" for a \
                 decision they resolved (ADR 0333)."
                    .to_owned(),
            )
        })?;
        self.store
            .pin_by_operators_word_as(
                task_id,
                worker_id,
                word,
                &TaskActivityActor::worker(principal.worker_id),
            )
            .map_err(Into::into)
    }

    /// The holder of a task Queen would return to its repository's shared
    /// work, and the commits git must show pushed first (ADR 0316).
    ///
    /// # Errors
    /// Rejects non-Queen principals, and refuses, saying what to do instead,
    /// a task that cannot go back to shared work.
    pub fn held_task_for_shared(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
    ) -> Result<swarm_persistence::HeldTask, ApplicationError> {
        require_queen(principal)?;
        self.store
            .held_task_for_shared(task_id)?
            .map_err(ApplicationError::Refused)
    }

    /// Returns a task its holder has to its repository's shared work, with its
    /// state and wait as they are (ADR 0316). `branches` are where git found
    /// its recorded commits pushed.
    ///
    /// # Errors
    /// Rejects non-Queen principals, and refuses a task that cannot go back
    /// to shared work or changed hands meanwhile.
    pub fn return_held_task_to_shared(
        &self,
        principal: AgentPrincipal,
        held: &swarm_persistence::HeldTask,
        branches: &[String],
        reason: &str,
    ) -> Result<(Task, swarm_persistence::SharedTaskMark), ApplicationError> {
        require_queen(principal)?;
        let mark = self
            .store
            .return_held_task_to_shared(
                held.task_id,
                held.holder_id,
                branches,
                reason,
                &TaskActivityActor::worker(principal.worker_id),
            )?
            .map_err(ApplicationError::Refused)?;
        Ok((self.store.get_task(held.task_id)?, mark))
    }
}

/// What a blocking task waits on, named on the transition that blocks it.
///
/// Both kinds are here because the gap was hit twice in one day and the two
/// cases needed different ones: a worker waiting on an operator ruling, and a
/// worker waiting on another task. Supporting only one would have left half the
/// hole open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockerLink {
    Prerequisite(TaskId),
    Decision(swarm_domain::DecisionRequestId),
}

/// The unfinished task parked work ships after, named on the move that parks
/// it (ADR 0280).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShipsAfter {
    pub needed: TaskId,
    /// Whether everything merged in its repository waits with it.
    pub whole_release: bool,
}

impl TaskService {
    /// Records the blocker a worker names while blocking its OWN task.
    ///
    /// ⚠️ WHY THIS EXISTS AT ALL. The guard below demands a structured blocker,
    /// and named two tools to record one — both Queen-only. A worker with a real
    /// blocker was told to do something it had no way to do, and the refusal
    /// read like a malformed call rather than a permission boundary, so the
    /// honest response was to retry and eventually leave the task Active. That
    /// is the silent stall the guard exists to prevent, reached from the other
    /// side. Recording it here keeps the requirement and supplies the missing
    /// affordance, without putting a freestanding linking tool on a worker's
    /// surface.
    ///
    /// ⚠️ AUTHORITY IS THE CALLER'S TO ESTABLISH FIRST. This writes a link and
    /// does not check who is asking; `transition_task` proves the task is the
    /// caller's own before calling it. Moving this call above that check would
    /// let a worker annotate somebody else's work.
    ///
    /// A new link to a task keeps what the note says this one needs from it,
    /// and a note that does not say is refused before anything is written
    /// (ADR 0265).
    fn record_named_blocker(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        blocker: BlockerLink,
        note: &str,
        now: i64,
    ) -> Result<(), ApplicationError> {
        let actor = TaskActivityActor::worker(principal.worker_id);
        // NAMING A LINK THE TASK ALREADY HAS IS NOT A CHANGE (ADR 0152). The
        // store refuses a second add with a different reason as a conflict, and
        // a draft Queen had already put behind a prerequisite is blocked by
        // naming that same prerequisite. Refusing it would turn "block it
        // behind what it waits on" into an error about wording.
        match blocker {
            BlockerLink::Prerequisite(prerequisite_id)
                if self
                    .store
                    .task_prerequisites(task_id)?
                    .iter()
                    .any(|edge| edge.prerequisite_id == prerequisite_id) => {}
            BlockerLink::Decision(decision_id)
                if self
                    .store
                    .task_decision_links(task_id)?
                    .iter()
                    .any(|link| link.decision_id == decision_id) => {}
            BlockerLink::Prerequisite(prerequisite_id) => {
                let need = swarm_domain::prerequisite_need(note)
                    .map_err(|error| ApplicationError::TransitionNotPermitted(error.to_string()))?;
                self.apply_prerequisite_change(
                    &actor,
                    &swarm_domain::TaskPrerequisiteChange {
                        task_id,
                        prerequisite_id,
                        operation: swarm_domain::PrerequisiteOperation::Add,
                        reason: need.to_owned(),
                        whole_release: false,
                    },
                    now,
                )?;
            }
            BlockerLink::Decision(decision_id) => {
                // The stale-evidence guard compares against the revision the
                // CALLER last read. Queen links a decision after reading review
                // evidence and forming a judgement, so a revision that moved
                // underneath her means she is acting on a stale picture. A worker
                // naming what its own task waits on has no prior read to go
                // stale, so the current revision is read here rather than
                // demanded from a caller that never held one. This satisfies the
                // guard for this path; it does not disable it for Queen's.
                let expected_evidence_revision = self
                    .store
                    .queen_task_review_evidence(task_id)?
                    .evidence_revision;
                self.apply_decision_link_change(
                    &actor,
                    &swarm_domain::TaskDecisionLinkChange {
                        task_id,
                        decision_id,
                        operation: swarm_domain::TaskDecisionLinkOperation::Add,
                        reason: "Named by the assigned worker while blocking its own task."
                            .to_owned(),
                        expected_evidence_revision,
                    },
                    now,
                )?;
            }
        }
        Ok(())
    }

    /// Refuses, before anything is written, a draft's block that names work
    /// which can no longer finish (ADR 0152).
    ///
    /// The link is recorded before the store decides the move, so a refused
    /// block keeps it. On a draft that would be a trap: a link to an abandoned
    /// task makes Ready refuse as unresolved while Blocked refuses as waiting on
    /// nothing, and the draft could move neither way until somebody removed it.
    ///
    /// # Errors
    /// Refuses a completed or abandoned prerequisite, or a decision that is not
    /// pending, named on a draft.
    fn refuse_a_draft_link_to_finished_work(
        &self,
        task_id: TaskId,
        blocker: BlockerLink,
    ) -> Result<(), ApplicationError> {
        if self.store.get_task(task_id)?.state != TaskState::Draft {
            return Ok(());
        }
        let can_still_finish = match blocker {
            BlockerLink::Prerequisite(prerequisite_id) => !matches!(
                self.store.get_task(prerequisite_id)?.state,
                TaskState::Completed | TaskState::Abandoned
            ),
            BlockerLink::Decision(decision_id) => {
                self.store.get_decision_request(decision_id)?.state
                    == swarm_domain::DecisionRequestState::Pending
            }
        };
        if can_still_finish {
            Ok(())
        } else {
            Err(ApplicationError::Store(
                swarm_domain::TaskPrerequisiteError::DraftBlocksOnlyBehindUnfinishedWork.into(),
            ))
        }
    }

    /// Refuses a Blocked that names neither an owner nor what it waits for.
    ///
    /// ⚠️ THE STATE THIS MAKES UNREACHABLE HAD 25 OCCUPANTS IN ONE EVENING.
    /// Queen converted 22 drafts into blocked tasks in about 25 minutes with the
    /// verdict `insufficient_evidence` and assigned none of them; 24 of the 25
    /// had never been assigned to anyone at any point. Nothing objected, and
    /// nothing could see them afterwards either: `unattended_block_candidates`
    /// joins on the assignee, so an ownerless block can never become an
    /// attention record. The board read 32 blocked while Needs You read 0.
    ///
    /// ⚠️ AND WIDENING THAT DETECTOR WOULD HAVE BEEN THE WRONG FIX. It would
    /// have pushed 25 items at the operator — an operator button in place of
    /// working automation, which this Hive has been burned by before. The bad
    /// state is refused instead.
    ///
    /// Blocked now means one of two things and says which: somebody owes work
    /// and is waiting on a named thing, or it is not blocked, it is unstarted.
    /// The blocker must be a LINK — a decision or a prerequisite — because the
    /// board can compute what unblocks when a link resolves and cannot act on a
    /// sentence. Only 6 of 32 blocked tasks carried either when this was
    /// written, which is the measure of how little the old state meant. And
    /// it must still hold: a finished task or an answered decision names
    /// nothing it waits on, and no tab could say who or what (ADR 0240).
    ///
    /// # Errors
    /// Refuses with the missing half named, and how to supply it.
    fn refuse_a_block_nobody_owns(
        &self,
        task_id: TaskId,
        note: &str,
        now: i64,
    ) -> Result<(), ApplicationError> {
        let task = self.store.get_task(task_id)?;
        // A Shared task is owed by its repository's workers (ADR 0198), and
        // its wait brings it back Ready and still Shared, so blocking it needs
        // no pin to one of them (ADR 0200).
        if task.assigned_worker_id.is_none() && !self.store.task_is_shared(task_id)? {
            return Err(ApplicationError::TransitionNotPermitted(
                "Blocked work needs somebody who owes it. Assign a worker first with \
                 swarm_assign_task — an unowned block is invisible to the sweep that \
                 chases stale work, because that sweep asks whose it is. If the work is \
                 under-specified rather than waiting on something, assign the scoping \
                 pass as work instead of parking it."
                    .into(),
            ));
        }
        // A wait named in the note says who must act and when the work comes
        // back, which is what this guard exists to demand (ADR 0119). A wait
        // named wrongly is refused with the format, which every running
        // session sees, because it is a tool result and not a schema.
        match swarm_domain::parse_block_wait(note, now) {
            Ok(Some(wait)) => {
                return self.refuse_a_wait_on_the_wrong_party(
                    &wait,
                    self.store.task_has_pending_decision(task_id)?,
                    Some(task_id),
                );
            }
            Ok(None) => {}
            Err(error) => return Err(ApplicationError::TransitionNotPermitted(error.to_string())),
        }
        if !self.store.task_has_live_blocker(task_id)? {
            return Err(ApplicationError::TransitionNotPermitted(format!(
                "Blocked work has to name what it waits for, not only describe it: a task, \
                 a person or a date. Pass prerequisite_id for the unfinished task it waits \
                 on, or decision_id for the pending operator decision it needs, on this same \
                 call. A task already finished or a decision already answered is not \
                 something it waits on. Or name the wait in the note, and the task comes \
                 back to you by itself when it clears. Prose alone is how work comes to rest \
                 here forever.\n\n{}",
                swarm_domain::TASK_WAIT_FORMAT
            )));
        }
        Ok(())
    }

    /// Refuses a wait that reaches nobody who can end it. `task_id` is the
    /// task being blocked, when there is one yet.
    fn refuse_a_wait_on_the_wrong_party(
        &self,
        wait: &swarm_domain::TaskWait,
        decision_pending: bool,
        task_id: Option<TaskId>,
    ) -> Result<(), ApplicationError> {
        // A decision named as an operator action reaches Needs you as a to-do
        // whose Done carries no answer. On a task whose decision is already
        // pending it is let through, and waits on that decision.
        if wait.kind == swarm_domain::TaskWaitKind::OperatorAction
            && swarm_domain::asks_the_operator_to_decide(&wait.needs)
            && !decision_pending
        {
            return Err(ApplicationError::TransitionNotPermitted(
                swarm_domain::DECISION_NAMED_AS_AN_ACTION.into(),
            ));
        }
        // Another worker on the board is not someone off it. Its wait would
        // rest until the Recheck and come back unchanged, as the waits on
        // Queen did (ADR 0166). Its task is a prerequisite.
        let party = wait.party.as_deref().unwrap_or_default();
        if wait.kind == swarm_domain::TaskWaitKind::Outside
            && self.store.is_board_worker_name(party)?
        {
            return Err(ApplicationError::TransitionNotPermitted(format!(
                "\"{party}\" {}\n\n{}",
                swarm_domain::BOARD_WORKER_NAMED_AS_A_WAIT,
                swarm_domain::TASK_WAIT_FORMAT
            )));
        }
        // ⚠️ A RELEASE ON THE BOARD, WAITED ON AS AN OUTSIDER. Three built
        // branches waited on another repository's production release with a
        // Recheck at 12:00Z. The task carrying that release completed at
        // 06:06Z, and they sat six more hours: nothing linked the two (ADR 0303).
        // A wait that names the task by its id is told the link that works.
        if wait.kind == swarm_domain::TaskWaitKind::Outside
            && let Some((named, title)) = self.store.open_board_task_named(party, task_id)?
        {
            return Err(ApplicationError::TransitionNotPermitted(format!(
                "Task {named} (\"{title}\") {}\n\n{}",
                swarm_domain::BOARD_TASK_NAMED_AS_A_WAIT,
                swarm_domain::TASK_WAIT_FORMAT
            )));
        }
        Ok(())
    }

    /// Reads the steps a deployment record says are left, and holds each wait
    /// to what a block on it is held to (ADR 0266).
    ///
    /// # Errors
    /// Refuses a step written wrongly, and a wait on nobody who can end it.
    pub fn steps_left(
        &self,
        steps: &[String],
        now: i64,
    ) -> Result<Vec<swarm_domain::StepLeft>, ApplicationError> {
        let steps = swarm_domain::read_steps_left(steps, now)
            .map_err(|error| TaskStoreError::InvalidStepsLeft(error.to_string()))?;
        for step in &steps {
            if let swarm_domain::StepLeft::File {
                wait: Some(wait), ..
            } = step
            {
                self.refuse_a_wait_on_the_wrong_party(wait, false, None)?;
            }
        }
        Ok(steps)
    }

    /// Applies a domain-valid state transition within the caller's authority.
    ///
    /// Workers may report progress only for their own assignment and cannot approve completion.
    /// Queen may apply any transition accepted by the task lifecycle.
    ///
    /// # Errors
    /// Denies foreign assignments or worker completion and propagates domain failures.
    pub fn transition_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        target: TaskState,
        note: &str,
    ) -> Result<Task, ApplicationError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0));
        self.transition_task_naming_blocker(principal, task_id, target, note, None, now)
    }

    /// Queen parks a task in Awaiting Release and names who releases it
    /// (ADR 0180), when that is not its assignee, and the unfinished task it
    /// ships after (ADR 0280), when there is one.
    ///
    /// The releaser's name decides who Swarm reminds if the merged work waits
    /// too long, lets that worker tell Queen what the release waits on, and
    /// keeps her messages about it from waiting behind their own Active work.
    /// It authorises nothing else.
    ///
    /// # Errors
    /// Refuses anyone but Queen, any move but Awaiting Release, a releaser who
    /// is not a current worker, a task it cannot ship after, a note that does
    /// not say what it needs from that task, and every ordinary transition
    /// refusal.
    pub fn park_task(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        target: TaskState,
        note: &str,
        releaser: Option<WorkerId>,
        ships_after: Option<ShipsAfter>,
    ) -> Result<Task, ApplicationError> {
        if principal.role != WorkerRole::Queen {
            return Err(ApplicationError::NotAuthorized);
        }
        let ships_after = ships_after
            .map(|after| {
                swarm_domain::prerequisite_need(note)
                    .map(|reason| swarm_persistence::ReleaseHold {
                        needed: after.needed,
                        whole_release: after.whole_release,
                        reason,
                    })
                    .map_err(|error| ApplicationError::TransitionNotPermitted(error.to_string()))
            })
            .transpose()?;
        self.store
            .transition_task_parking(
                task_id,
                target,
                note,
                swarm_persistence::Parking {
                    releaser,
                    ships_after,
                },
                &TaskActivityActor::worker(principal.worker_id),
            )
            .map_err(Into::into)
    }

    /// A transition that may NAME what it waits on, in the same call that blocks.
    ///
    /// One call on purpose. A block and its reason recorded separately can drift
    /// apart — the block lands, the link fails, and the task rests with a
    /// blocker nobody can act on, which is the state this whole control exists
    /// to prevent. `now` dates a supplied link and bounds a wait named in the
    /// note (ADR 0119).
    ///
    /// # Errors
    /// Refuses a caller that does not own the task, a move outside a worker's
    /// lifecycle, an unrecordable link, and a block that still names nothing.
    pub fn transition_task_naming_blocker(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        target: TaskState,
        note: &str,
        blocker: Option<BlockerLink>,
        now: i64,
    ) -> Result<Task, ApplicationError> {
        if principal.role != WorkerRole::Queen {
            let session_id = principal
                .active_session_id
                .ok_or(ApplicationError::WorkerNotRunning)?;
            let task = self.store.get_task(task_id)?;
            if task.assigned_worker_id != Some(principal.worker_id)
                || task.assigned_session_id != Some(session_id)
            {
                return Err(ApplicationError::NotAuthorized);
            }
            let sets_aside = task.state == TaskState::Active && target == TaskState::Ready;
            if !sets_aside
                && !matches!(
                    target,
                    TaskState::Active | TaskState::Blocked | TaskState::Review
                )
            {
                return Err(ApplicationError::TransitionNotPermitted(
                    worker_transition_refusal(target),
                ));
            }
            if sets_aside {
                check_set_aside(note)?;
            }
            // A draft is not started work, so deciding that it waits is triage,
            // and triage is Queen's (ADR 0152). The store would admit the move
            // behind an unfinished prerequisite; this keeps it hers.
            if task.state == TaskState::Draft && target == TaskState::Blocked {
                return Err(ApplicationError::TransitionNotPermitted(
                    "This task is still a draft, and triaging a draft is Queen's: she makes it \
                     ready, blocked behind what it waits on, or abandoned. If it waits on \
                     unfinished work, say which with swarm_message_queen."
                        .into(),
                ));
            }
            // Setting it aside is the one move that keeps the brief waiting, so
            // the answer still arrives with it.
            if !sets_aside {
                self.refuse_until_the_answer_is_told(principal, task_id, "The task was not moved")?;
            }
            // ⚠️ ORDER IS THE SECURITY PROPERTY HERE. Ownership is proven above
            // before anything is written, so a worker cannot record a blocker on
            // work that is not its own. The guard runs AFTER the link so that a
            // named blocker satisfies it, and still refuses when nothing was
            // named — the requirement is unchanged, only its affordance.
            if target == TaskState::Blocked {
                if let Some(blocker) = blocker {
                    self.record_named_blocker(principal, task_id, blocker, note, now)?;
                }
                self.refuse_a_block_nobody_owns(task_id, note, now)?;
            }
            return self
                .store
                .transition_worker_task(task_id, target, note, session_id)
                .map_err(Into::into);
        }
        if target == TaskState::Blocked {
            if let Some(blocker) = blocker {
                self.refuse_a_draft_link_to_finished_work(task_id, blocker)?;
                self.record_named_blocker(principal, task_id, blocker, note, now)?;
            }
            self.refuse_a_block_nobody_owns(task_id, note, now)?;
        }
        if target == TaskState::Ready && self.store.get_task(task_id)?.state == TaskState::Active {
            check_set_aside(note)?;
        }
        require_completion_evidence(&self.store, target, task_id, note)?;
        if target == TaskState::Active {
            let task = self.store.get_task(task_id)?;
            let session_id = task
                .assigned_session_id
                .ok_or(ApplicationError::WorkerNotRunning)?;
            return self
                .store
                .transition_assigned_task_with_note_as(
                    task_id,
                    target,
                    note,
                    session_id,
                    &TaskActivityActor::worker(principal.worker_id),
                )
                .map_err(|error| match error {
                    TaskStoreError::WorkerSessionNotActive => ApplicationError::WorkerNotRunning,
                    error => ApplicationError::Store(error),
                });
        }
        self.store
            .transition_task_with_note_as(
                task_id,
                target,
                note,
                &TaskActivityActor::worker(principal.worker_id),
            )
            .map_err(Into::into)
    }

    /// Refuses a worker's act on its own task once, when the operator answered
    /// what the task last waited on them for and nothing has told the worker
    /// (ADR 0327). The refusal tells it, so the same act made again goes
    /// through.
    ///
    /// # Errors
    /// `Refused`, with the answer, or a persistence failure.
    fn refuse_until_the_answer_is_told(
        &self,
        principal: AgentPrincipal,
        task_id: TaskId,
        not_done: &str,
    ) -> Result<(), ApplicationError> {
        let Some(untold) = self
            .store
            .take_untold_answer(task_id, principal.worker_id)?
        else {
            return Ok(());
        };
        let images = match untold.images {
            0 => String::new(),
            count => format!(
                " It came with {count} screenshot{}: see {} with swarm_read_decision_image and \
                 task_id {task_id} before you act.",
                if count == 1 { "" } else { "s" },
                if count == 1 { "it" } else { "them" },
            ),
        };
        tracing::info!(task_id = %task_id, worker_id = %principal.worker_id, "told a worker the operator's answer before its next move");
        Err(ApplicationError::Refused(format!(
            "{not_done}: the operator has answered what this task last waited for, and Swarm has \
             no record that you were told. It waited for: \"{}\". The operator's answer: \"{}\".{images} \
             Go on from that answer. If what you asked for here still holds after it, ask \
             again and it goes through.",
            untold.needs, untold.answer
        )))
    }

    /// The agent decision index, one page of it (ADR 0145): Queen's covers the
    /// Hive; a worker's covers the requests it raised and the rulings on work
    /// assigned to it, scoped before any page is cut, so unrelated history
    /// cannot hide them and it need not rely on Queen relaying an id.
    ///
    /// # Errors
    /// Returns a store error when the index cannot be read.
    pub fn decision_index_page(
        &self,
        principal: AgentPrincipal,
        settled_offset: i64,
        settled_limit: i64,
    ) -> Result<swarm_persistence::DecisionIndexPage, ApplicationError> {
        let worker = (principal.role != WorkerRole::Queen).then_some(principal.worker_id);
        Ok(self
            .store
            .decision_index_page(worker, settled_offset, settled_limit)?)
    }

    /// Spends the grant that lets this worker run exactly `command` once, if
    /// the operator granted it and the script it runs is unchanged (ADR 0129).
    ///
    /// `cwd` is the directory the worker's shell is in, which lets a granted
    /// `cd <cwd> && <command>` match, as `granted_forms` explains.
    ///
    /// `current_sha256` hashes the named script as it is now; `None` means it
    /// could not be read. A script that changed, or vanished, since the request
    /// was filed is not what the operator approved, so the grant is not spent
    /// and the command goes through the worker's permission checks as before.
    ///
    /// # Errors
    /// Returns a store error.
    pub fn use_command_grant(
        &self,
        worker_id: WorkerId,
        command: &str,
        cwd: Option<&str>,
        current_sha256: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<swarm_persistence::CommandGrantSource>, ApplicationError> {
        self.spend_grant(worker_id, command, cwd, current_sha256, false)
    }

    /// Spends a grant as `use_command_grant` does, but only one the operator
    /// pressed, never one Queen granted (ADR 0158). The grant mod asks this for
    /// a merge of someone else's pull request in the operator's own public
    /// repository, which only the operator decides (ADR 0179).
    ///
    /// # Errors
    /// Returns a store error.
    pub fn use_operator_command_grant(
        &self,
        worker_id: WorkerId,
        command: &str,
        cwd: Option<&str>,
        current_sha256: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<swarm_persistence::CommandGrantSource>, ApplicationError> {
        self.spend_grant(worker_id, command, cwd, current_sha256, true)
    }

    fn spend_grant(
        &self,
        worker_id: WorkerId,
        command: &str,
        cwd: Option<&str>,
        current_sha256: impl Fn(&str) -> Option<String>,
        operator_only: bool,
    ) -> Result<Option<swarm_persistence::CommandGrantSource>, ApplicationError> {
        for form in granted_forms(command, cwd) {
            let live = if operator_only {
                self.store.live_operator_command_grant(worker_id, &form)?
            } else {
                self.store.live_command_grant(worker_id, &form)?
            };
            let Some(grant) = live else {
                continue;
            };
            if let Some(script) = &grant.script
                && current_sha256(&script.path).as_deref() != Some(script.sha256.as_str())
            {
                return Ok(None);
            }
            return Ok(self
                .store
                .spend_command_grant(&grant.source)?
                .then_some(grant.source));
        }
        Ok(None)
    }

    /// Puts Swarm's grant button up for a command Claude's auto mode refused
    /// this worker, when the operator approved something on its task
    /// (ADR 0130).
    ///
    /// `command` is the text Claude checked and `cwd` the folder its shell was
    /// in. The request names both as one command, `cd <cwd> && <command>`, so
    /// a relative command is granted only where it was refused: `./release`
    /// means a different script in another folder. That is also a text
    /// `granted_forms` recognises, so the grant matches the command run again
    /// in that folder, with or without the `cd`. A command that already
    /// starts with a `cd` into an absolute folder runs the same anywhere, and
    /// is filed as Claude checked it rather than behind a second `cd`.
    ///
    /// Swarm writes every word of the request; the worker writes none.
    ///
    /// # Errors
    /// Returns a store error, or `WorkerNotRunning` for a worker with no session.
    pub fn report_refused_command(
        &self,
        principal: AgentPrincipal,
        command: &str,
        cwd: Option<&str>,
        reason: &str,
    ) -> Result<RefusalOutcome, ApplicationError> {
        let session_id = principal
            .active_session_id
            .ok_or(ApplicationError::WorkerNotRunning)?;
        let bound = if changes_into_an_absolute_folder(command) {
            Some(command.to_owned())
        } else {
            cwd.and_then(|cwd| granted_forms(command, Some(cwd)).into_iter().nth(1))
        };
        let Some(bound) = bound else {
            return Ok(RefusalOutcome::NotAsked(NotAskedBecause::Unreadable));
        };
        let reason: String = reason
            .chars()
            .filter(|character| !character.is_control())
            .take(MAX_REFUSAL_REASON_CHARS)
            .collect();
        let filing = self.store.file_refused_command(
            &RefusedCommand {
                worker_id: principal.worker_id,
                session_id,
                command: &bound,
                reason: &reason,
            },
            |approval| refusal_wording(approval, &reason),
        );
        Ok(match filing {
            Ok(RefusedCommandFiling::Asked {
                decision_id,
                approval,
                new,
            }) => RefusalOutcome::Asked {
                decision_id,
                command: bound,
                approval_action: approval.action,
                new,
            },
            Ok(RefusedCommandFiling::NoTask) => RefusalOutcome::NotAsked(NotAskedBecause::NoTask),
            Ok(RefusedCommandFiling::NoApproval) => {
                RefusalOutcome::NotAsked(NotAskedBecause::NoApproval)
            }
            Ok(RefusedCommandFiling::TooMany) => RefusalOutcome::NotAsked(NotAskedBecause::TooMany),
            // Longer than a request may carry, or with characters that would
            // make the card read differently from what runs.
            Err(TaskStoreError::InvalidCommandDecision) => {
                RefusalOutcome::NotAsked(NotAskedBecause::Unreadable)
            }
            Err(error) => return Err(error.into()),
        })
    }

    /// Records that Swarm answers no to a permission prompt nobody answered,
    /// and returns the task it is written on (ADR 0275).
    ///
    /// # Errors
    /// Refuses a worker with no live session, which has no prompt open, and
    /// anything that is not a prompt Swarm answers. Returns database failures.
    pub fn record_unanswered_prompt(
        &self,
        principal: AgentPrincipal,
        id: swarm_domain::PromptAnswerId,
        tool: &str,
        asked_at: i64,
        now: i64,
    ) -> Result<Option<TaskId>, ApplicationError> {
        if principal.active_session_id.is_none() {
            return Err(ApplicationError::WorkerNotRunning);
        }
        Ok(self.store.record_unanswered_prompt(
            &UnansweredPrompt {
                id,
                worker_id: principal.worker_id,
                tool,
                asked_at,
            },
            now,
        )?)
    }

    /// Whether this worker's permission prompt passes without asking the
    /// operator, recorded when it does (ADR 0276). Always false for a worker
    /// with no live session, which has no prompt open.
    ///
    /// # Errors
    /// Returns database failures.
    pub fn prompt_passes_unasked(
        &self,
        principal: AgentPrincipal,
        id: swarm_domain::PromptAnswerId,
        tool: &str,
        now: i64,
    ) -> Result<bool, ApplicationError> {
        if principal.active_session_id.is_none() {
            return Ok(false);
        }
        Ok(self
            .store
            .prompt_passes_unasked(id, principal.worker_id, tool, now)?)
    }

    /// Whether this worker's question in its terminal is refused for night
    /// watch, and what the refusal can tell it (ADR 0310). `None` lets it
    /// ask: by day, for Queen, and for a worker with no live session.
    ///
    /// When its own pending card on its Active task already asks, the task is
    /// moved to Blocked on that card, as filing it would have done without
    /// `keep_working` (ADR 0119), and `blocked` says so.
    ///
    /// # Errors
    /// Returns database failures, and a refused move of the task.
    pub fn night_question(
        &self,
        principal: AgentPrincipal,
        now: i64,
    ) -> Result<Option<NightQuestionRefusal>, ApplicationError> {
        let Some(session_id) = principal.active_session_id else {
            return Ok(None);
        };
        if principal.role == WorkerRole::Queen {
            return Ok(None);
        }
        let Some(night) = self.store.night_question(principal.worker_id, now)? else {
            return Ok(None);
        };
        let mut blocked = false;
        if let (Some(task), Some((card, title))) = (night.task, &night.card) {
            let who = if self.store.get_decision_request(*card)?.awaiting_queen {
                "Queen's"
            } else {
                "the operator's"
            };
            self.store.transition_worker_task(
                task,
                TaskState::Blocked,
                &format!(
                    "Waiting on {who} answer to \"{title}\". It comes back to this worker by \
                     itself when they answer. Night watch: the worker asked the same in its \
                     terminal, where nobody answers at night, so Swarm refused that question \
                     and blocked this on its card (ADR 0310)."
                ),
                session_id,
            )?;
            blocked = true;
        }
        Ok(Some(NightQuestionRefusal { night, blocked }))
    }

    /// Creates a typed request for operator judgment using the authenticated agent identity.
    ///
    /// # Errors
    /// Denies foreign task correlation and propagates validation or persistence failures.
    pub fn create_decision(
        &self,
        principal: AgentPrincipal,
        input: &DecisionRequestInput,
    ) -> Result<DecisionRequest, ApplicationError> {
        let mut block_own_active_task = None;
        if principal.role != WorkerRole::Queen
            && let Some(task_id) = input.task_id
        {
            let session_id = principal
                .active_session_id
                .ok_or(ApplicationError::WorkerNotRunning)?;
            let task = self.store.get_task(task_id)?;
            if task.assigned_worker_id != Some(principal.worker_id)
                || task.assigned_session_id != Some(session_id)
            {
                return Err(ApplicationError::NotAuthorized);
            }
            self.refuse_until_the_answer_is_told(principal, task_id, "The card was not filed")?;
            if task.state == TaskState::Active && !input.keep_working {
                block_own_active_task = Some((task_id, session_id));
            }
        }
        // ADR 0159. While Queen grants command cards, a worker's command card
        // says which of the operator's reasons apply, so silence never decides
        // whose card it is. Queen's own card is the operator's either way.
        if principal.role != WorkerRole::Queen
            && input.requested_command.is_some()
            && input.operator_reasons.is_none()
            && self.store.queen_grants()?
        {
            return Err(ApplicationError::Refused(OPERATOR_ONLY_REQUIRED.into()));
        }
        let request = NewDecisionRequest {
            requesting_worker_id: principal.worker_id,
            task_id: input.task_id,
            kind: input.kind,
            urgency: input.urgency,
            title: &input.title,
            summary: &input.summary,
            reason: &input.reason,
            risk: &input.risk,
            evidence: &input.evidence,
            suggested_action: &input.suggested_action,
            allowed_actions: &input.allowed_actions,
            operator_actions: &input.operator_actions,
            questions: &input.questions,
            deadline: input.deadline,
            requested_command: input.requested_command.as_deref(),
            requested_script: input.requested_script.as_ref(),
        };
        // ADR 0158. Saying which of the operator's reasons apply is what a
        // command card carries; any other request that says it is refused
        // rather than silently ignored.
        let decision = match (&input.operator_reasons, input.undo_of) {
            (Some(reasons), Some(release)) => {
                self.store.create_undo_request(&request, reasons, release)?
            }
            (Some(reasons), None) => self.store.create_command_request(&request, reasons)?,
            (None, None) => self.store.create_decision_request(&request)?,
            (None, Some(_)) => {
                return Err(ApplicationError::Refused(
                    "undo_of belongs with command and operator_only: it names the release card \
                     whose undo this command is. Leave it out of any other request."
                        .into(),
                ));
            }
        };
        // ADR 0119 Decision 5. A worker that asks about its own Active task is
        // waiting on the answer, and Active work that is waiting holds its
        // slot: its next briefing and every message about its other tasks
        // queue behind it. Blocked on the decision, it frees the slot and
        // comes back by itself when the answer arrives.
        if let Some((task_id, session_id)) = block_own_active_task {
            let who = if decision.awaiting_queen {
                "Queen's"
            } else {
                "the operator's"
            };
            self.store.transition_worker_task(
                task_id,
                TaskState::Blocked,
                &format!(
                    "Waiting on {who} answer to \"{}\". It comes back to this worker by \
                     itself when they answer. Asked with swarm_request_decision; keep_working: true \
                     would have kept it Active.",
                    decision.title
                ),
                session_id,
            )?;
        }
        Ok(decision)
    }

    /// Queen grants a worker's command card that is hers to grant (ADR 0158).
    ///
    /// # Errors
    /// `NotAuthorized` for anyone but Queen; the store says why a card is not
    /// hers, or is already answered.
    pub fn grant_command_as_queen(
        &self,
        principal: AgentPrincipal,
        id: DecisionRequestId,
        note: &str,
    ) -> Result<DecisionRequest, ApplicationError> {
        require_queen(principal)?;
        self.refuse_a_changed_script(id)?;
        Ok(self
            .store
            .grant_command_as_queen(principal.worker_id, id, note)?)
    }

    /// The script a card names and what Swarm kept of it, for whoever answers
    /// the card (ADR 0187). `None` when it names no script.
    ///
    /// # Errors
    /// `DecisionNotFound` for an unknown card, or a store error.
    pub fn command_card_script(
        &self,
        id: DecisionRequestId,
    ) -> Result<Option<CommandCardScript>, ApplicationError> {
        Ok(self.store.decision_script(id)?.map(CommandCardScript::from))
    }

    /// Refuses an Allow, the operator's or Queen's, of a card whose script is
    /// no longer the one it was filed with (ADR 0187).
    ///
    /// ⚠️ THE FILE COULD CHANGE AFTER THE CARD WAS READ. The grant was always
    /// refused when the command ran, but only then: the operator pressed Allow
    /// on text they had read, and the worker learned at run time that the
    /// approval was spent on nothing. Checking at the press says so to the one
    /// who pressed it, while they can still Deny and have the worker file the
    /// script as it is now. The check at run time stays.
    fn refuse_a_changed_script(&self, id: DecisionRequestId) -> Result<(), ApplicationError> {
        let decision = self.store.get_decision_request(id)?;
        if decision.resolved_at.is_some() {
            return Ok(());
        }
        let Some(script) = decision.requested_script else {
            return Ok(());
        };
        match script_sha256(&script.path) {
            Some(now) if now == script.sha256 => Ok(()),
            Some(now) => Err(ApplicationError::Refused(format!(
                "The script this card runs has changed since it was filed: {} had sha256 {} and has {} now, so nothing was allowed. Deny this card; the worker files a new one for the script as it is now.",
                script.path, script.sha256, now
            ))),
            None => Err(ApplicationError::Refused(format!(
                "Swarm cannot read the script this card runs any more ({}), so it cannot confirm it is the one filed, and nothing was allowed. Deny this card; the worker files a new one.",
                script.path
            ))),
        }
    }

    /// Queen hands a command card she will not grant to the operator, on a
    /// basis she names (ADR 0243).
    ///
    /// # Errors
    /// `NotAuthorized` for anyone but Queen; the store says why a card is not
    /// hers, is already answered, or why the ruling she cites is not one.
    pub fn hand_command_to_operator(
        &self,
        principal: AgentPrincipal,
        id: DecisionRequestId,
        basis: swarm_domain::QueenHandOffBasis,
        reason: &str,
        now: i64,
    ) -> Result<DecisionRequest, ApplicationError> {
        require_queen(principal)?;
        Ok(self
            .store
            .hand_command_to_operator(principal.worker_id, id, basis, reason, now)?)
    }

    /// The command cards waiting for Queen, oldest first.
    ///
    /// # Errors
    /// `NotAuthorized` for anyone but Queen, or a persistence failure.
    pub fn queen_command_cards(
        &self,
        principal: AgentPrincipal,
    ) -> Result<Vec<DecisionRequest>, ApplicationError> {
        require_queen(principal)?;
        Ok(self.store.queen_command_cards()?)
    }

    /// Answers a pending interview as the authenticated local operator.
    ///
    /// # Errors
    /// Propagates invalid identity, state, completeness, integrity, or
    /// persistence failures.
    pub fn answer_operator_decision(
        &self,
        id: DecisionRequestId,
        answers: &std::collections::BTreeMap<String, Vec<String>>,
        note: &str,
        surface: &str,
    ) -> Result<DecisionRequest, ApplicationError> {
        self.store
            .answer_decision_request(id, answers, note, surface)
            .map_err(Into::into)
    }

    /// Resolves one pending decision as the authenticated local operator.
    ///
    /// # Errors
    /// Rejects stale rendered questions before any resolution or reply is saved.
    pub fn answer_operator_decision_from_snapshot(
        &self,
        id: DecisionRequestId,
        answers: &std::collections::BTreeMap<String, Vec<String>>,
        note: &str,
        surface: &str,
        displayed: Option<&[swarm_domain::DecisionQuestion]>,
        images: &[swarm_persistence::NewDecisionImage],
    ) -> Result<DecisionRequest, ApplicationError> {
        self.store
            .answer_decision_request_with_images(id, answers, note, surface, displayed, images)
            .map_err(Into::into)
    }

    /// Resolves one pending decision as the authenticated local operator.
    ///
    /// # Errors
    /// Propagates invalid identity, state, action, integrity, or persistence failures.
    pub fn resolve_operator_decision(
        &self,
        id: DecisionRequestId,
        action: &str,
        note: &str,
        surface: &str,
    ) -> Result<DecisionRequest, ApplicationError> {
        self.resolve_operator_decision_with_images(id, action, note, surface, &[])
    }

    /// Resolves like `resolve_operator_decision`, with the images the operator
    /// sent recorded in the same transaction (ADR 0174).
    ///
    /// # Errors
    /// Propagates what that does, and refused images.
    pub fn resolve_operator_decision_with_images(
        &self,
        id: DecisionRequestId,
        action: &str,
        note: &str,
        surface: &str,
        images: &[swarm_persistence::NewDecisionImage],
    ) -> Result<DecisionRequest, ApplicationError> {
        if action == swarm_persistence::GRANT_COMMAND_ACTION {
            self.refuse_a_changed_script(id)?;
        }
        let resolved = self
            .store
            .resolve_decision_request_with_images(id, action, note, surface, images)?;
        self.return_work_this_answer_left_parked(&resolved);
        Ok(resolved)
    }

    /// Puts back in the queue the blocked work this answer left with nothing
    /// to bring it back (ADR 0281).
    ///
    /// ⚠️ THE MOMENT AN ANSWER ARRIVES IS WHEN A BLOCK CAN STOP BEING A WAIT.
    /// A task blocked on a pending decision is waiting correctly: the board can
    /// see what will end it. The instant the operator replies, that has
    /// happened, and its row does not change, so nothing notices. Swarm used to
    /// ask the operator what to do with it, and the answer was the same 79
    /// times of 79.
    ///
    /// Not returned here: work that comes back by itself, which the
    /// coordination pass does with its own note; and work whose answer said to
    /// wait, which the store asked about in the same transaction, so it now
    /// waits on that card. Pressing Release on that card returns all of it.
    ///
    /// ⚠️ A FAILURE HERE MUST NEVER FAIL THE OPERATOR'S ANSWER. Their resolution
    /// is already committed before this runs, and every outcome below is
    /// swallowed with a warning.
    fn return_work_this_answer_left_parked(&self, resolved: &DecisionRequest) {
        let asked = resolved.title == PARKED_WORK_QUESTION_TITLE;
        if asked && resolved.resolution_action.as_deref() != Some(RELEASE_PARKED_WORK_ACTION) {
            return;
        }
        let parked = match self.store.work_left_parked_by(resolved.id) {
            Ok(parked) => parked,
            Err(error) => {
                tracing::warn!(
                    message = %error,
                    decision = %resolved.id,
                    "could not check whether this answer left work parked"
                );
                return;
            }
        };
        if !asked
            && !parked.is_empty()
            && swarm_domain::answer_says_to_wait(
                resolved.resolution_action.as_deref().unwrap_or_default(),
                &resolved.resolution_note,
            )
        {
            tracing::warn!(
                decision = %resolved.id,
                parked = parked.len(),
                "an answer says to wait, but the card about its work could not be filed, so the work goes back to the queue"
            );
        }
        // They pressed it themselves, so the morning notice does not tell them.
        let note = if asked {
            format!(
                "Released to the queue by the operator, on decision {}.",
                resolved.id
            )
        } else {
            TaskStore::returned_by_an_answer_note(resolved)
        };
        for left in parked {
            if left.comes_back && !asked {
                continue;
            }
            // Ready rather than Active: this returns work to the queue.
            // Starting it would be a larger claim about who should do it.
            if let Err(error) =
                self.store
                    .transition_task_with_note(left.task, TaskState::Ready, &note)
            {
                tracing::warn!(
                    message = %error,
                    decision = %resolved.id,
                    task = %left.task,
                    "parked work could not go back to the queue"
                );
            }
        }
    }

    /// Withdraws an obsolete request without exercising operator authority.
    ///
    /// # Errors
    /// Rejects stale agent sessions and unauthorized or invalid withdrawals.
    pub fn withdraw_agent_decision(
        &self,
        principal: AgentPrincipal,
        id: DecisionRequestId,
        reason: &str,
    ) -> Result<DecisionRequest, ApplicationError> {
        let session = principal
            .active_session_id
            .ok_or(ApplicationError::WorkerNotRunning)?;
        let worker = self.store.get_worker_profile(principal.worker_id)?;
        if worker.active_session_id != Some(session) {
            return Err(ApplicationError::WorkerNotRunning);
        }
        self.store
            .withdraw_decision_request(id, principal.worker_id, reason)
            .map_err(Into::into)
    }

    /// Records that a RESOLVED decision was replaced, without rewriting it.
    ///
    /// ⚠️ NOT A WIDENED WITHDRAWAL. Withdrawal would set the record's state and
    /// make it stop reading as resolved; a resolved decision read from the store
    /// IS the operator, and someone may already have acted on it. This only adds
    /// a pointer and a reason. The store enforces the rest.
    ///
    /// # Errors
    /// Rejects stale agent sessions and anything the store refuses.
    pub fn supersede_agent_decision(
        &self,
        principal: AgentPrincipal,
        id: DecisionRequestId,
        superseding: DecisionRequestId,
        reason: &str,
    ) -> Result<DecisionRequest, ApplicationError> {
        let session = principal
            .active_session_id
            .ok_or(ApplicationError::WorkerNotRunning)?;
        let worker = self.store.get_worker_profile(principal.worker_id)?;
        if worker.active_session_id != Some(session) {
            return Err(ApplicationError::WorkerNotRunning);
        }
        self.store
            .supersede_decision_request(id, superseding, principal.worker_id, reason)
            .map_err(Into::into)
    }
}
/// Claude's reasons are short labels such as `[Production Deploy]`.
const MAX_REFUSAL_REASON_CHARS: usize = 160;

/// What became of a command Claude's auto mode refused (ADR 0130).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RefusalOutcome {
    /// Swarm's grant button is up for `command`: filed now when `new`, or
    /// already waiting in this session.
    Asked {
        decision_id: DecisionRequestId,
        /// The refused text bound to its folder, as the grant will hold it.
        command: String,
        /// The action the operator pressed on the approval it followed.
        approval_action: String,
        new: bool,
    },
    NotAsked(NotAskedBecause),
}

/// Why Swarm asked the operator nothing about a refused command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotAskedBecause {
    /// The worker holds no task on the board in this session.
    NoTask,
    /// The operator approved nothing on the worker's task.
    NoApproval,
    /// This worker already has the most refused commands waiting.
    TooMany,
    /// The command cannot be shown exactly, or its folder is unknown.
    Unreadable,
}

/// What the operator reads on a request Swarm files for a refusal (ADR 0130).
///
/// Every word is Swarm's. The approval is quoted so the operator can set the
/// command beside what they approved: the approval was in words, and this is
/// the command the worker reached for to carry it out.
fn refusal_wording(approval: &FollowedApproval, reason: &str) -> RefusalWording {
    let summary = format!(
        "Claude's auto mode refused this exact command {reason} after you approved \"{}\" on \
         this task. Allowing it lets this worker run it once, in this session.",
        approval.action
    );
    let summary = if summary.len() <= swarm_domain::MAX_DECISION_SUMMARY_BYTES {
        summary
    } else {
        format!(
            "Claude's auto mode refused this exact command after you approved \"{}\" on this \
             task. Allowing it lets this worker run it once, in this session.",
            approval.action
        )
    };
    RefusalWording {
        title: "Allow the command Claude refused after your approval?".to_owned(),
        summary,
        reason: "Swarm filed this request when the worker's Claude reported that auto mode \
                 refused the command, after your approval on this task. The worker wrote none \
                 of it. The command is shown as Claude checked it, inside the folder it was \
                 refused in unless it already changes into one."
            .to_owned(),
        risk: "Allowing it runs exactly the command shown, once, in the session that was \
               refused. Every other command still goes through the worker's normal checks. \
               Whether this command is what your approval meant is yours to judge."
            .to_owned(),
        evidence: format!(
            "Claude's reason: {reason}. The approval it followed: \"{}\" (decision {}).",
            approval.action, approval.decision_id
        ),
    }
}

/// The whole texts a grant may hold for `command` run in `cwd` (ADR 0129).
///
/// ⚠️ CLAUDE REWRITES THE COMMAND BEFORE ITS PERMISSION CHECK. When the shell is
/// already in `<dir>`, a leading `cd <dir> &&` is dropped. A worker that ran the
/// granted `cd /srv/app && ./release` once is then in `/srv/app`, and the same
/// command typed again reaches the check as `./release`. Seen on 2026-10-28 in
/// an isolated Hive: the granted text was denied by the classifier after the
/// worker's shell moved into the script's folder.
///
/// Running `./release` in `/srv/app` is exactly what `cd /srv/app && ./release`
/// runs, so those texts are tried as well, each compared whole by equality.
/// A form is only offered when it parses as a `cd` into that very directory: an
/// absolute path, unquoted only when it holds no character the shell would
/// split or expand, and quoted only when the quotes keep it literal.
fn granted_forms(command: &str, cwd: Option<&str>) -> Vec<String> {
    let mut forms = vec![command.to_owned()];
    let Some(cwd) = cwd.filter(|cwd| cwd.starts_with('/')) else {
        return forms;
    };
    if cwd
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || "/._-+@:,=".contains(character))
    {
        forms.push(format!("cd {cwd} && {command}"));
    }
    if !cwd.contains(['\'', '\n', '\r']) {
        forms.push(format!("cd '{cwd}' && {command}"));
    }
    if !cwd.contains(['"', '$', '`', '\\', '!', '\n', '\r']) {
        forms.push(format!("cd \"{cwd}\" && {command}"));
    }
    forms
}

/// Whether `command` starts with a `cd` into an absolute folder, written as
/// `granted_forms` writes one, so it runs the same whichever folder the shell
/// is in (ADR 0130). Anything less certain reads as not, and is then bound
/// to the shell's folder.
fn changes_into_an_absolute_folder(command: &str) -> bool {
    command
        .strip_prefix("cd ")
        .and_then(|tail| tail.split_once(" && "))
        .is_some_and(|(target, rest)| {
            let folder = target
                .strip_prefix('\'')
                .and_then(|quoted| quoted.strip_suffix('\''))
                .or_else(|| {
                    target
                        .strip_prefix('"')
                        .and_then(|quoted| quoted.strip_suffix('"'))
                })
                .unwrap_or(target);
            granted_forms(rest, Some(folder))
                .iter()
                .any(|form| form == command)
        })
}

/// The script a command card runs, as whoever answers the card reads it
/// (ADR 0187): its path, the sha256 the card pins, and the text Swarm kept
/// from the read that took that hash, or why it kept none.
/// Exactly one of `text` and `withheld` is present.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandCardScript {
    pub path: String,
    pub sha256: String,
    pub text: Option<String>,
    pub withheld: Option<String>,
}

impl From<swarm_persistence::FiledScript> for CommandCardScript {
    fn from(filed: swarm_persistence::FiledScript) -> Self {
        let swarm_persistence::FiledScript { script, snapshot } = filed;
        let withheld = snapshot.withheld.or_else(|| {
            snapshot.text.is_none().then(|| {
                "This card was filed before Swarm kept a copy of the script it runs. Read it at its path."
                    .to_owned()
            })
        });
        Self {
            path: script.path,
            sha256: script.sha256,
            text: snapshot.text,
            withheld,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecisionRequestInput {
    pub task_id: Option<TaskId>,
    pub kind: DecisionRequestKind,
    pub urgency: DecisionUrgency,
    pub title: String,
    /// One or two sentences on what the operator is deciding.
    pub summary: String,
    pub reason: String,
    pub risk: String,
    pub evidence: String,
    pub suggested_action: String,
    pub allowed_actions: Vec<String>,
    /// The subset of `allowed_actions` the OPERATOR carries out themselves.
    ///
    /// Picking one of these parks the linked task instead of handing it back to
    /// a worker who cannot act. Marking is only an offer: the park fires on the
    /// operator's choice, never on the marking, so a worker cannot park its own
    /// work. Empty means nothing parks.
    pub operator_actions: Vec<String>,
    /// Present makes this an interview rather than a ruling.
    pub questions: Vec<DecisionQuestion>,
    pub deadline: Option<i64>,
    /// The one command this request is asking to be allowed to run.
    ///
    /// Present makes the store append the grant button; absent leaves the
    /// request an ordinary approval that authorises nothing runnable. The
    /// caller supplies the COMMAND, never the button label — see
    /// `GRANT_COMMAND_ACTION` for why a worker choosing that label would be
    /// checking a string it chose.
    pub requested_command: Option<String>,
    /// The local script the command runs, hashed by the caller when the
    /// request is filed (ADR 0129), with the copy of its text read with the
    /// hash (ADR 0187). `read_script` makes one.
    pub requested_script: Option<swarm_persistence::FiledScript>,
    /// Which of the operator's reasons the asker says apply to its command
    /// (ADR 0158). `Some(empty)` says none does, which makes the card Queen's
    /// while the operator lets her grant; `None` says nothing, and the card
    /// stays the operator's. Only a command card may carry it.
    pub operator_reasons: Option<Vec<swarm_domain::OperatorReason>>,
    /// The release card whose way back this command is (ADR 0354). Only a
    /// command card that says which of the operator's reasons apply carries it.
    pub undo_of: Option<DecisionRequestId>,
    /// A worker asking about its own Active task blocks that task on the
    /// answer unless this is set (ADR 0119). Ignored for Queen and for work
    /// that is not Active.
    pub keep_working: bool,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0))
}

fn require_queen(principal: AgentPrincipal) -> Result<(), ApplicationError> {
    if principal.role == WorkerRole::Queen {
        Ok(())
    } else {
        Err(ApplicationError::NotAuthorized)
    }
}

/// A worker acts on its own unfinished assignment in its live session, and on
/// nothing else. The one statement of that rule: `list_visible_tasks` and
/// `visible_task` both apply it, so narrowing what they read cannot widen it.
fn acts_on(principal: AgentPrincipal, task: &Task) -> bool {
    principal.active_session_id.is_some_and(|session_id| {
        task.assigned_worker_id == Some(principal.worker_id)
            && task.assigned_session_id == Some(session_id)
            && task.state != TaskState::Completed
    })
}

/// A task may not be called done on prose alone.
///
/// The operator's ruling, 2026-08-21: nothing closes without a deployment,
/// whether it came from email, Jira, or was written here. Before this, only the
/// email path enforced it, so "COMPLETED" meant two different things depending
/// on where the task came from — and the weaker meaning was the common one.
///
/// A worker that genuinely has nothing to deploy says so and gives a reason,
/// and Queen approves that claim. The claim alone is not enough: the worker
/// asserting its own work needs no evidence cannot also be the one who accepts
/// that assertion.
fn require_completion_evidence(
    store: &TaskStore,
    target: TaskState,
    task_id: TaskId,
    note: &str,
) -> Result<(), ApplicationError> {
    if target != TaskState::Completed {
        return Ok(());
    }
    if note.trim().is_empty() {
        return Err(ApplicationError::Store(
            TaskStoreError::CompletionEvidenceRequired,
        ));
    }
    if !store.completion_evidence(task_id)?.closes_a_task() {
        // Blocked work is told where its evidence comes from (ADR 0311).
        return Err(ApplicationError::Store(
            if store.get_task(task_id)?.state == TaskState::Blocked {
                TaskStoreError::BlockedWorkUnevidenced
            } else {
                TaskStoreError::CompletionEvidenceRequired
            },
        ));
    }
    Ok(())
}

/// An agent that sets Active work aside says what goes first (ADR 0270).
fn check_set_aside(note: &str) -> Result<(), ApplicationError> {
    swarm_domain::check_set_aside_note(note)
        .map_err(|error| ApplicationError::TransitionNotPermitted(error.to_string()))
}

/// Why a worker cannot make this move, and what to do instead.
///
/// NAMES THE REMEDY, not just the rule. A refusal that only states a
/// prohibition leaves the reader to guess the permitted route, and guessing is
/// how work ends up in the wrong state — returning finished work to Ready to
/// get attention invalidated a valid evidence claim on the day this was
/// written.
fn worker_transition_refusal(target: TaskState) -> String {
    match target {
        TaskState::Ready => "Only Active work goes back to Ready by its worker, to make way for something that goes first; from anywhere else the move is Queen's. Finished work stays in Review: in Ready it would be handed out to be done again. If you need it re-routed or picked up by somebody else, say so with swarm_message_queen. If you cannot continue, use Blocked with the reason.".to_owned(),
        TaskState::Completed => "You cannot self-certify completion: evidence must be checked by machinery or someone OTHER than the author. Move it to Review with your handoff and record the evidence. The deterministic coordinator settles supported evidence without another Queen approval. Queen handles exceptions, conflicting evidence, and genuine judgment; an unsupported no-deployment claim is not approval.".to_owned(),
        TaskState::AwaitingRelease => "Awaiting Release is for work Queen has ACCEPTED and that is merely unshipped, so it is hers to set. Move it to Review with your handoff; if it is finished and waiting on a merge, say that in the handoff and she can park it there.".to_owned(),
        TaskState::Abandoned => "Abandoning work is Queen's. If you believe it is superseded or should not continue, move it to Review and say so in the handoff, or raise it with swarm_message_queen.".to_owned(),
        TaskState::Draft => "Nothing goes back to Draft. Work does not become unfiled again; if it was filed wrongly, say so with swarm_message_queen.".to_owned(),
        TaskState::Active | TaskState::Blocked | TaskState::Review => {
            "You may report Active, Blocked or Review for your own assignment, and set Active work aside as Ready.".to_owned()
        }
    }
}

#[derive(Debug, Error)]
pub enum ApplicationError {
    #[error("this agent is not authorized for that outcome")]
    NotAuthorized,
    // A MALFORMED IDENTIFIER IS NOT AN AUTHORISATION PROBLEM, and calling it
    // one sends the reader to check assignment, principal, role and routing
    // when the remedy is to read the id. Twenty-one call sites reported it as
    // NotAuthorized; the operator hit it while approving M0 with an id they had
    // guessed rather than read, and the refusal said nothing true.
    #[error(
        "that is not a valid {0} — check the identifier you passed rather than your permissions"
    )]
    MalformedIdentifier(&'static str),
    // A REFUSED TRANSITION SAYS WHICH RULE AND WHAT TO DO INSTEAD, for the same
    // reason MalformedIdentifier exists above: "not authorized" sends the
    // reader to check assignment, principal and routing when the answer is a
    // lifecycle rule they are one sentence away from knowing.
    //
    // Queen spent hours on 2026-09-01 acting on a belief that Blocked work
    // could not be assigned. It can — the store refuses only Completed — and
    // her run brief already carried the correct procedure. So the words existed
    // and did not land, which is why this is at the moment of the act rather
    // than in more standing instruction.
    #[error("{0}")]
    TransitionNotPermitted(String),
    // A REFUSAL IS NOT A DAMAGED DATABASE. Agent tools sent unreadable
    // arguments and rule refusals as a store integrity failure, so every one
    // reached the caller as "database integrity check failed: ...". Queen read
    // that on 2026-10-25 for an argument the tool does not take, which points
    // the reader at the store when the remedy is in the request. The words are
    // the refusal's own, or the failure's when a passed-through call failed,
    // and nothing is added to them.
    #[error("{0}")]
    Refused(String),
    /// The Apiary refuses this Hive shared work until it updates (ADR 0113).
    /// The words say which release it runs and which it needs.
    #[error("{0}")]
    SharedWorkRefused(String),
    #[error("the target worker does not have an active session")]
    WorkerNotRunning,
    #[error("integration unavailable: {0}")]
    IntegrationUnavailable(String),
    #[error("that Apiary shared-work backend is not available yet")]
    SharedWorkBackendUnavailable,
    #[error(transparent)]
    Store(#[from] TaskStoreError),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ AN OVERSIZED SUMMARY IS NO CARD AT ALL: the raise is refused.
    #[test]
    fn a_fleet_raise_summary_names_as_many_hives_as_fit_its_cap() {
        let one = fleet_raise_summary("1.17.4", &["Simply Bee-rilliant Hive".to_owned()]);
        assert!(
            one.contains(": Simply Bee-rilliant Hive. The Keeper cannot install"),
            "{one}"
        );

        let long = "A Hive With A Name Near The Public Profile Cap ".repeat(2);
        let many = (0..MAX_HIVES_PER_FLEET_RAISE)
            .map(|hive| format!("{long}{hive}"))
            .collect::<Vec<_>>();
        let summary = fleet_raise_summary("1.17.4", &many);
        assert!(
            summary.len() <= swarm_domain::MAX_DECISION_SUMMARY_BYTES,
            "{summary}"
        );
        assert!(summary.starts_with("16 Hive(s)"), "{summary}");
        assert!(
            summary.contains(" more. The Keeper"),
            "it says how many it left out"
        );
    }

    #[test]
    fn a_fleet_card_asks_only_about_hives_not_answered_for_and_at_most_sixteen() {
        let hives = (0..20)
            .map(|_| swarm_persistence::HiveVersionStanding {
                identity: swarm_domain::PublicHiveIdentity {
                    node_id: swarm_domain::FederationNodeId::new(),
                    hive_id: swarm_domain::HiveId::new(),
                    operator_id: swarm_domain::OperatorId::new(),
                },
                swarm_version: "1.17.3".to_owned(),
                database_schema_version: 202,
                observed_at: 0,
                standing: swarm_domain::VersionStanding::Behind,
                in_touch_since: Some(0),
            })
            .collect::<Vec<_>>();
        let answered = hives[..2]
            .iter()
            .map(|hive| hive.identity.hive_id.to_string())
            .collect();
        let card = fleet_card_hives(hives.iter().collect(), &answered);
        assert_eq!(
            card.len(),
            MAX_HIVES_PER_FLEET_RAISE,
            "the rest wait for the next card"
        );
        assert!(
            card.iter()
                .all(|hive| !answered.contains(&hive.identity.hive_id.to_string())),
            "a Hive answered about is not asked about again"
        );
        assert!(fleet_card_hives(hives[..2].iter().collect(), &answered).is_empty());
    }

    #[test]
    fn a_fleet_raise_names_the_hives_it_asked_about_for_its_release_only() {
        let evidence = "1 Hive(s)...\n- A Hive\n\nRaised for 1.17.4: hive-a, hive-b";
        assert_eq!(
            fleet_raised_hives(evidence, Some("1.17.4")),
            ["hive-a", "hive-b"]
        );
        assert!(fleet_raised_hives(evidence, Some("1.17.5")).is_empty());
        assert_eq!(fleet_raised_hives(evidence, None), ["hive-a", "hive-b"]);
    }
    use swarm_domain::{CommitRepositoryState, JiraProjectScope, JiraStatusMapping, ProviderKind};
    use swarm_persistence::JiraProjectBindingInput;

    /// ⚠️ THE OPERATOR'S ACTUAL COMPLAINT, REPRODUCED: "This needs you keeps
    /// coming back. I tell ur to release to the queue."
    ///
    /// Measured on the live Hive 2026-09-21 before the fix: fourteen of these
    /// decisions, four inside seventeen seconds, every one answered "Release
    /// them to the queue", every one about the same task. The button was offered
    /// in two places and executed in none.
    #[test]
    fn releasing_parked_work_actually_releases_it_and_does_not_ask_again() {
        let (service, _queen, worker) = setup();
        let task = service
            .store
            .create_task("Parked work", "/workspace/petal")
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();

        let actions = vec!["Proceed".to_owned()];
        let gate = service
            .store
            .create_decision_request(&swarm_persistence::NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(task.id),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "The gate this work waits on",
                summary: "Whether to proceed, and what it costs if we do not.",
                reason: "Needs an operator answer.",
                risk: "None.",
                evidence: "None.",
                suggested_action: "Proceed",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Blocked)
            .unwrap();

        // The answer says to wait, so Swarm asks about the work it stops
        // (ADR 0281).
        service
            .resolve_operator_decision(gate.id, "Proceed", "But not yet.", "control_room")
            .unwrap();
        let asked = service
            .store
            .list_decision_requests()
            .unwrap()
            .into_iter()
            .find(|decision| {
                decision.title == PARKED_WORK_QUESTION_TITLE
                    && decision.state == swarm_domain::DecisionRequestState::Pending
            })
            .expect("the check should ask once");

        // The operator presses the button it recommends.
        service
            .resolve_operator_decision(asked.id, RELEASE_PARKED_WORK_ACTION, "", "control_room")
            .unwrap();

        assert_eq!(
            service.store.get_task(task.id).unwrap().state,
            TaskState::Ready,
            "Release them to the queue must RELEASE the work, not merely record that it was chosen"
        );
        let asked_again = service
            .store
            .list_decision_requests()
            .unwrap()
            .into_iter()
            .filter(|decision| {
                decision.title == PARKED_WORK_QUESTION_TITLE
                    && decision.state == swarm_domain::DecisionRequestState::Pending
            })
            .count();
        assert_eq!(
            asked_again, 0,
            "answering the question must not raise the same question again"
        );
    }

    /// The other option has no way to record a date here, so without the
    /// self-reference guard it would loop exactly as Release did.
    #[test]
    fn keeping_work_parked_does_not_ask_the_same_question_forever() {
        let (service, _queen, worker) = setup();
        let task = service
            .store
            .create_task("Parked work", "/workspace/petal")
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        let actions = vec!["Proceed".to_owned()];
        let gate = service
            .store
            .create_decision_request(&swarm_persistence::NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(task.id),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "The gate this work waits on",
                summary: "Whether to proceed, and what it costs if we do not.",
                reason: "Needs an operator answer.",
                risk: "None.",
                evidence: "None.",
                suggested_action: "Proceed",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Blocked)
            .unwrap();
        service
            .resolve_operator_decision(gate.id, "Proceed", "Hold it until Monday.", "control_room")
            .unwrap();
        let asked = service
            .store
            .list_decision_requests()
            .unwrap()
            .into_iter()
            .find(|decision| decision.title == PARKED_WORK_QUESTION_TITLE)
            .expect("the check should ask once");

        service
            .resolve_operator_decision(
                asked.id,
                "Keep them parked and set a revisit date",
                "",
                "control_room",
            )
            .unwrap();

        // The card was what it waited on. Unchanged, the next pass would have
        // brought it straight back, whatever the button said.
        assert!(
            service
                .store
                .resume_cleared_waits(i64::MAX / 2)
                .unwrap()
                .resumed
                .is_empty()
        );
        let kept = service.store.get_task(task.id).unwrap();
        assert_eq!(
            kept.state,
            TaskState::Blocked,
            "keeping it parked must leave it parked"
        );
        let wait = kept.wait.expect("and somebody owes it a date");
        assert_eq!(wait.kind, swarm_domain::TaskWaitKind::Queen);
        assert!(
            wait.needs.contains(&asked.id.to_string()),
            "Queen finds what the operator said: {}",
            wait.needs
        );
        let pending = service
            .store
            .list_decision_requests()
            .unwrap()
            .into_iter()
            .filter(|decision| {
                decision.title == PARKED_WORK_QUESTION_TITLE
                    && decision.state == swarm_domain::DecisionRequestState::Pending
            })
            .count();
        assert_eq!(pending, 0, "the check must not ask about its own answer");
    }

    fn setup() -> (TaskService, WorkerProfile, WorkerProfile) {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        (TaskService::new(store), queen, worker)
    }

    #[test]
    fn prerequisite_commands_require_queen_or_operator_and_preserve_state() {
        let (service, queen, worker) = setup();
        let task = service
            .store
            .create_task("Consumer", "/workspace/petal")
            .unwrap();
        let upstream = service
            .store
            .create_task("Contract", "/workspace/queen")
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Blocked)
            .unwrap();
        let mut change = swarm_domain::TaskPrerequisiteChange {
            task_id: task.id,
            prerequisite_id: upstream.id,
            operation: swarm_domain::PrerequisiteOperation::Add,
            reason: "Needs the contract".into(),
            whole_release: false,
        };
        assert!(
            service
                .change_task_prerequisite(AgentPrincipal::from(&worker), &change, 10)
                .is_err()
        );
        assert!(
            service
                .store
                .get_task(task.id)
                .unwrap()
                .prerequisites
                .is_empty()
        );
        let linked = service
            .change_task_prerequisite(AgentPrincipal::from(&queen), &change, 11)
            .unwrap();
        assert_eq!(linked.state, TaskState::Blocked);
        assert_eq!(linked.prerequisites.len(), 1);
        change.operation = swarm_domain::PrerequisiteOperation::Remove;
        change.reason = "Operator removed the dependency".into();
        let unlinked = service
            .change_operator_task_prerequisite(&change, 12)
            .unwrap();
        assert!(unlinked.prerequisites.is_empty());
        assert_eq!(unlinked.state, TaskState::Blocked);
    }

    /// Nineteen finished tasks sat "waiting on evidence" for ten days and the
    /// operator reported there was no clear path to close them. The obvious
    /// theory was a dead end: evidence is a worker tool, so a task whose worker
    /// session had ended would have nobody left who could supply it.
    ///
    /// THAT THEORY IS WRONG, and this test is what says so rather than a
    /// reading of the code. Evidence is keyed on the WORKER, not the session,
    /// and Queen can reach any task at all. The path was there the whole time;
    /// nothing surfaced it.
    ///
    /// The third assertion is the one that must never stop holding: none of
    /// this makes it easier to close work without evidence.
    /// Abandoning work asks for no evidence, and that is the whole point.
    ///
    /// Completing the same task without evidence is refused, so this pair is
    /// the difference the state was added to make: one outcome asks what shows
    /// the work is running, the other never asks. If this test ever passes for
    /// both, the state has become Completed-with-a-flag.
    #[test]
    fn abandoning_work_needs_no_evidence_while_completing_it_still_does() {
        let (service, _queen, worker) = setup();
        let store = service.store.clone();
        let session = swarm_domain::WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();

        let refused = store
            .create_task("Spike a thing", "/workspace/petal")
            .unwrap();
        store.transition_task(refused.id, TaskState::Ready).unwrap();
        store
            .transition_task(refused.id, TaskState::Active)
            .unwrap();
        store
            .transition_task(refused.id, TaskState::Review)
            .unwrap();
        assert!(
            require_completion_evidence(&store, TaskState::Completed, refused.id, "done").is_err(),
            "completing without evidence must still be refused"
        );

        // Same task, same absence of evidence, different outcome.
        assert!(
            require_completion_evidence(&store, TaskState::Abandoned, refused.id, "superseded")
                .is_ok(),
            "abandoning must not ask for evidence"
        );
        store
            .transition_task(refused.id, TaskState::Abandoned)
            .unwrap();
        assert_eq!(
            store.get_task(refused.id).unwrap().state,
            TaskState::Abandoned
        );
    }

    /// Blocked work that turns out done is Queen's to complete, on its
    /// evidence and nothing less (ADR 0311). Without it she is told where it
    /// comes from, and its worker cannot complete it at all.
    #[test]
    fn queen_completes_done_blocked_work_only_on_its_evidence() {
        let (service, queen, worker) = setup();
        let store = service.store.clone();
        let session = swarm_domain::WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Write the staging fixtures", "/workspace/petal")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, session).unwrap();
        for state in [TaskState::Active, TaskState::Blocked] {
            store.transition_task(task.id, state).unwrap();
        }
        let queen = AgentPrincipal::from(&queen);
        let its_worker = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        let complete = |principal: AgentPrincipal, note: &str| {
            service.transition_task_naming_blocker(
                principal,
                task.id,
                TaskState::Completed,
                note,
                None,
                1_000,
            )
        };
        let unevidenced = |result: Result<Task, ApplicationError>| {
            matches!(
                result,
                Err(ApplicationError::Store(
                    TaskStoreError::BlockedWorkUnevidenced
                ))
            )
        };

        assert!(matches!(
            complete(its_worker, "The write ran."),
            Err(ApplicationError::TransitionNotPermitted(_))
        ));
        assert!(unevidenced(complete(queen, "The write ran.")));
        store
            .record_task_commits(
                task.id,
                "/workspace/petal",
                swarm_domain::CommitRepositoryState::Read,
                &[],
                900,
            )
            .unwrap();
        store
            .claim_completion_exemption(task.id, "A data write.", Some(worker.id), 900)
            .unwrap();
        assert!(
            unevidenced(complete(queen, "The write ran.")),
            "a claim nobody approved is not evidence"
        );
        service
            .approve_completion_exemption(queen, task.id, "Read the write's cards.")
            .unwrap();
        assert!(matches!(
            complete(queen, " "),
            Err(ApplicationError::Store(
                TaskStoreError::CompletionEvidenceRequired
            ))
        ));
        assert_eq!(store.get_task(task.id).unwrap().state, TaskState::Blocked);
        assert_eq!(
            complete(queen, "The write ran and read back 2/2.")
                .unwrap()
                .state,
            TaskState::Completed
        );
    }

    /// Abandoned work stops being the worker's problem.
    ///
    /// `archive_worker_profile` refuses while a worker still owns open work,
    /// and it decided that with `state != 'completed'` -- written when completed
    /// was the only way to close anything. Left alone, an abandoned task would
    /// have pinned its worker open forever: closed on the board, and still
    /// blocking the roster.
    #[test]
    fn abandoned_work_stops_blocking_its_worker() {
        let (service, _queen, worker) = setup();
        let store = service.store.clone();
        let task = store
            .create_task("Chase a dead end", "/workspace/petal")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();

        assert!(
            matches!(
                store.archive_worker_profile(worker.id),
                Err(TaskStoreError::WorkerOwnsOpenTasks)
            ),
            "precondition: open work blocks archiving"
        );

        store
            .transition_task(task.id, TaskState::Abandoned)
            .unwrap();

        store
            .archive_worker_profile(worker.id)
            .expect("abandoned work must not keep its worker open");
    }

    /// A worker that files a draft can correct it, and loses that reach the
    /// moment the draft is routed.
    ///
    /// The filer was the one party who could not fix its own ticket: a draft is
    /// nobody's assignment, so it fails visibility, and it never started, so it
    /// fails `task_this_worker_finished`. The narrowness is the point -- the
    /// three denials below are what stop this being a way into live work.
    #[test]
    fn a_worker_may_correct_its_own_draft_until_the_moment_it_is_routed() {
        let (service, _queen, worker) = setup();
        let store = service.store.clone();
        let other = store
            .create_worker(
                "Thistle",
                ProviderKind::ClaudeCode,
                "/workspace/thistle",
                false,
                1,
            )
            .unwrap();
        let principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: None,
        };
        let other_principal = AgentPrincipal {
            worker_id: other.id,
            role: WorkerRole::Worker,
            active_session_id: None,
        };

        let draft = service
            .create_task(
                principal,
                "Rotate the signing key",
                "Noticed while packaging.",
                TaskPriority::Normal,
                "/workspace/petal",
            )
            .unwrap();
        assert_eq!(draft.state, TaskState::Draft, "precondition: it is a draft");

        // THE POINT: the filer reaches it.
        assert_eq!(
            service
                .unrouted_draft_this_worker_filed(principal, draft.id)
                .unwrap()
                .id,
            draft.id,
            "the worker that wrote the ticket must be able to correct it"
        );

        // And nobody else's draft becomes reachable by filing one of your own.
        let theirs = service
            .create_task(
                other_principal,
                "Something else entirely",
                "Filed by a different worker.",
                TaskPriority::Normal,
                "/workspace/thistle",
            )
            .unwrap();
        assert!(
            matches!(
                service.unrouted_draft_this_worker_filed(principal, theirs.id),
                Err(ApplicationError::NotAuthorized)
            ),
            "another worker's draft is not this worker's to edit"
        );

        // THE BOUNDARY. Routing hands the ticket to Queen's judgement, and the
        // filer's authorship stops being authority over it.
        store.transition_task(draft.id, TaskState::Ready).unwrap();
        assert!(
            matches!(
                service.unrouted_draft_this_worker_filed(principal, draft.id),
                Err(ApplicationError::NotAuthorized)
            ),
            "a routed ticket is governed by assignment again, not by who filed it"
        );

        // Assignment is the other half of routed: a draft handed straight to a
        // worker is no longer an unrouted draft either.
        let assigned = service
            .create_task(
                principal,
                "Handed over before routing",
                "Filed, then assigned while still a draft.",
                TaskPriority::Normal,
                "/workspace/petal",
            )
            .unwrap();
        store
            .assign_task_to_worker_as(assigned.id, other.id, &TaskActivityActor::operator())
            .unwrap();
        assert!(
            matches!(
                service.unrouted_draft_this_worker_filed(principal, assigned.id),
                Err(ApplicationError::NotAuthorized)
            ),
            "once a draft carries an assignee it belongs to the assignee, not the filer"
        );
    }

    #[test]
    fn finished_work_without_evidence_can_still_be_reached_after_its_session_ends() {
        let (service, queen, worker) = setup();
        let store = service.store.clone();
        let session = swarm_domain::WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Ship the guard", "/workspace/petal")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.transition_task(task.id, TaskState::Review).unwrap();
        store
            .record_task_deployment(task.id, "production", "sha abc123", 1_000)
            .unwrap();
        store
            .transition_task(task.id, TaskState::Completed)
            .unwrap();

        // The session that did the work is gone, exactly like the 19.
        store.release_worker_session(session).unwrap();

        let worker_principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: None,
        };
        assert_eq!(
            service
                .task_this_worker_finished(worker_principal, task.id)
                .unwrap()
                .id,
            task.id,
            "the worker that did the work can still reach it after its session ended -- keyed on \
             the worker, not the session, so an ended session strands nothing"
        );

        let queen_principal = AgentPrincipal {
            worker_id: queen.id,
            role: WorkerRole::Queen,
            active_session_id: None,
        };
        assert_eq!(
            service
                .task_this_worker_finished(queen_principal, task.id)
                .unwrap()
                .id,
            task.id,
            "and Queen reaches any finished task, so there is no state with nobody able to act"
        );

        // NOTHING ABOVE MAKES CLOSING EASIER. A second task with no evidence
        // still cannot be completed by anyone, Queen included.
        let bare = store
            .create_task("No evidence", "/workspace/petal")
            .unwrap();
        store.transition_task(bare.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(bare.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        store.transition_task(bare.id, TaskState::Active).unwrap();
        store.transition_task(bare.id, TaskState::Review).unwrap();
        assert!(
            matches!(
                service.transition_task(
                    queen_principal,
                    bare.id,
                    TaskState::Completed,
                    "verified by hand",
                ),
                Err(ApplicationError::Store(
                    TaskStoreError::CompletionEvidenceRequired
                ))
            ),
            "the 2026-08-21 ruling still holds: nothing closes without evidence, not even for Queen"
        );
    }

    #[test]
    fn connection_card_is_a_public_identity_action_not_membership() {
        let store = TaskStore::in_memory().unwrap();
        let service = ApiaryService::new(store.clone());
        let card = service.connection_card(10_000).unwrap();

        assert_eq!(card.payload.expires_at, 10_000 + 24 * 60 * 60);
        assert_eq!(
            card.payload.hive_id,
            store.local_hive_identity().unwrap().hive.id
        );
        assert_eq!(
            store.local_apiary_context().unwrap(),
            LocalApiaryContext::Personal
        );
    }

    #[test]
    fn keeper_candidate_import_stays_separate_from_membership_and_invitations() {
        let remote_service = ApiaryService::new(TaskStore::in_memory().unwrap());
        let card = remote_service.connection_card(10_000).unwrap();
        let keeper_store = TaskStore::in_memory().unwrap();
        let keeper = ApiaryService::new(keeper_store.clone());
        keeper
            .create_from_personal_hive("Garden", SharedWorkBackend::Jira, 9_000)
            .unwrap();

        let pinned = keeper.pin_hive_candidate(&card, 10_001).unwrap();
        assert_eq!(keeper.hive_candidates().unwrap(), vec![pinned]);
        assert!(
            keeper
                .pending_invitations(JiraConnectionState::Ready, 10_001)
                .unwrap()
                .is_empty()
        );
        assert_eq!(keeper.collapse_readiness().unwrap().active_hive_count, 1);
    }

    #[test]
    fn keeper_invitation_is_bound_to_a_pinned_independent_hive() {
        let remote_service = ApiaryService::new(TaskStore::in_memory().unwrap());
        let card = remote_service.connection_card(10_000).unwrap();
        let keeper_store = TaskStore::in_memory().unwrap();
        let keeper = ApiaryService::new(keeper_store.clone());
        keeper
            .create_from_personal_hive("Garden", SharedWorkBackend::Jira, 9_000)
            .unwrap();
        let candidate = keeper.pin_hive_candidate(&card, 10_001).unwrap();

        let bundle = keeper
            .invite_hive_candidate(candidate.hive_id, "https://keeper.example.test", 10_100)
            .unwrap();

        assert_eq!(bundle.invitation.payload.invited_hive_id, candidate.hive_id);
        assert_eq!(bundle.invitation.payload.invited_node_id, candidate.node_id);
        assert_eq!(keeper.collapse_readiness().unwrap().active_hive_count, 1);
        assert_eq!(
            keeper
                .collapse_readiness()
                .unwrap()
                .pending_invitation_count,
            1
        );
        assert_eq!(
            keeper_store.local_hive_identity().unwrap().hive.apiary_id,
            Some(candidate.apiary_id)
        );
    }

    #[test]
    fn apiary_creation_is_a_single_application_command_with_keeper_outcome() {
        let store = TaskStore::in_memory().unwrap();
        let identity = store.local_hive_identity().unwrap();
        let service = ApiaryService::new(store.clone());

        let context = service
            .create_from_personal_hive("Wildflower Garden", SharedWorkBackend::Jira, 10)
            .unwrap();
        assert!(matches!(
            context,
            LocalApiaryContext::Federated {
                apiary,
                local_role: swarm_domain::LocalApiaryRole::Keeper,
            } if apiary.keeper_operator_id == identity.operator.id
                && apiary.shared_work_backend() == SharedWorkBackend::Jira
        ));
        assert!(matches!(
            service.create_from_personal_hive("Second", SharedWorkBackend::Jira, 20),
            Err(ApplicationError::Store(
                TaskStoreError::ApiaryMembershipConflict
            ))
        ));
    }

    #[test]
    fn native_apiary_creation_stays_unavailable_until_distributed_guarantees_exist() {
        let service = ApiaryService::new(TaskStore::in_memory().unwrap());
        assert!(matches!(
            service.create_from_personal_hive("Orchard", SharedWorkBackend::Native, 10),
            Err(ApplicationError::SharedWorkBackendUnavailable)
        ));
        assert_eq!(
            service.store.local_apiary_context().unwrap(),
            LocalApiaryContext::Personal
        );
    }

    #[test]
    fn apiary_collapse_is_exposed_only_as_a_revalidated_application_command() {
        let store = TaskStore::in_memory().unwrap();
        let service = ApiaryService::new(store);
        let context = service
            .create_from_personal_hive("Wildflower Garden", SharedWorkBackend::Jira, 10)
            .unwrap();
        let LocalApiaryContext::Federated { apiary, .. } = context else {
            panic!("expected a federated Hive");
        };
        assert_eq!(
            service.collapse_readiness().unwrap(),
            ApiaryCollapseReadiness {
                active_hive_count: 1,
                ..ApiaryCollapseReadiness::default()
            }
        );
        assert_eq!(service.collapse(20).unwrap(), LocalApiaryContext::Personal);
        assert!(matches!(
            service.collapse_readiness(),
            Err(ApplicationError::Store(TaskStoreError::ApiaryNotFound))
        ));
        assert!(matches!(
            service.store.get_apiary(apiary.id),
            Ok(preserved) if preserved.id == apiary.id
        ));
    }

    #[test]
    fn apiary_project_promotion_is_one_revalidated_application_command() {
        let store = TaskStore::in_memory().unwrap();
        let binding = store
            .upsert_jira_project_binding(&JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        store
            .replace_jira_status_mappings(
                binding.id,
                &[JiraStatusMapping {
                    jira_status_id: "1".into(),
                    jira_status_name: "To Do".into(),
                    task_state: TaskState::Ready,
                }],
            )
            .unwrap();
        let service = ApiaryService::new(store);
        let LocalApiaryContext::Federated { apiary, .. } = service
            .create_from_personal_hive("Wildflower Garden", SharedWorkBackend::Jira, 10)
            .unwrap()
        else {
            panic!("expected a federated Hive");
        };

        let promoted = service.promote_jira_binding(binding.id, 20).unwrap();
        assert_eq!(promoted.apiary_id, apiary.id);
        assert_eq!(service.promoted_jira_projects().unwrap(), vec![promoted]);
    }

    #[test]
    fn apiary_join_checks_use_catalog_evidence_and_block_native_integration() {
        let identity = TaskStore::in_memory()
            .unwrap()
            .local_hive_identity()
            .unwrap();
        let jira_apiary = Apiary::new("Garden", identity.operator.id, SharedWorkBackend::Jira);
        let ready_connection = apiary_join_checks(&jira_apiary, JiraConnectionState::Ready, true);
        assert_eq!(ready_connection.integration, ApiaryJoinCheckState::Ready);
        assert_eq!(ready_connection.project_access, ApiaryJoinCheckState::Ready);
        assert_eq!(
            apiary_join_checks(&jira_apiary, JiraConnectionState::Ready, false).project_access,
            ApiaryJoinCheckState::Blocked
        );

        let native_apiary = Apiary::new("Orchard", identity.operator.id, SharedWorkBackend::Native);
        assert_eq!(
            apiary_join_checks(&native_apiary, JiraConnectionState::Ready, true).integration,
            ApiaryJoinCheckState::Blocked
        );
    }

    #[test]
    fn worker_visibility_is_limited_to_its_active_assignment() {
        let (service, queen, worker) = setup();
        let session_id = WorkerSessionId::new();
        service
            .store()
            .bind_worker_session(worker.id, session_id)
            .unwrap();
        let mine = service
            .create_task(
                AgentPrincipal::from(&queen),
                "Mine",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let other = service
            .create_task(
                AgentPrincipal::from(&queen),
                "Other",
                "",
                TaskPriority::Normal,
                "/workspace/other",
            )
            .unwrap();
        service
            .assign_task(AgentPrincipal::from(&queen), mine.id, worker.id)
            .unwrap();
        let queen_activity = service.store().list_task_activity(mine.id, 10).unwrap();
        let queen_id = queen.id.to_string();
        assert!(queen_activity.events.iter().all(|entry| {
            entry.actor_kind == swarm_domain::TaskActivityActorKind::Worker
                && entry.actor_id.as_deref() == Some(queen_id.as_str())
        }));

        let current = service.store().get_worker_profile(worker.id).unwrap();
        assert_eq!(
            service
                .list_visible_tasks(AgentPrincipal::from(&current))
                .unwrap(),
            [service.store().get_task(mine.id).unwrap()]
        );
        assert!(service.store().get_task(other.id).is_ok());

        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            service.transition_operator_task(mine.id, state).unwrap();
        }
        service
            .store()
            .record_task_deployment(mine.id, "production", "release 42", 1_000)
            .unwrap();
        service
            .transition_operator_task_with_note(
                mine.id,
                TaskState::Completed,
                "Desktop and Android verification passed; release is live.",
            )
            .unwrap();
        let activity = service.store().list_task_activity(mine.id, 20).unwrap();
        assert!(activity.events[2..].iter().all(|entry| {
            entry.actor_kind == swarm_domain::TaskActivityActorKind::Operator
                && entry.actor_id.is_none()
        }));
        assert!(
            service
                .list_visible_tasks(AgentPrincipal::from(&current))
                .unwrap()
                .is_empty()
        );
        assert!(
            service
                .list_visible_tasks(AgentPrincipal::from(&queen))
                .unwrap()
                .iter()
                .any(|task| task.id == mine.id)
        );
    }

    /// One task for every branch of the act and read rules.
    struct GateTasks {
        stale: TaskId,
        held: TaskId,
        abandoned: TaskId,
        finished: TaskId,
        active: TaskId,
        loose: TaskId,
        removed: TaskId,
        elsewhere: TaskId,
        filed: TaskId,
    }

    /// A Hive with every kind of principal the gates distinguish.
    struct GateHive {
        service: TaskService,
        queen: AgentPrincipal,
        /// The profile from before its session, so it holds none.
        worker: WorkerProfile,
        other: WorkerId,
        reader: WorkerId,
        tool: AgentPrincipal,
        tasks: GateTasks,
    }

    impl GateHive {
        fn new() -> Self {
            let (service, queen, worker) = setup();
            let queen = AgentPrincipal::from(&queen);
            let other = Self::colleague(&service, "Moss", false);
            let reader = Self::colleague(&service, "Fern", true);
            let tool = service
                .store()
                .connection_principal("client-a", "Claude")
                .unwrap();
            let tool = AgentPrincipal::from(&tool);
            let tasks = Self::tasks(&service, queen, &worker, other, tool);
            Self {
                service,
                queen,
                worker,
                other,
                reader,
                tool,
                tasks,
            }
        }

        fn colleague(service: &TaskService, name: &str, board_read: bool) -> WorkerId {
            let store = service.store();
            let workspace = format!("/workspace/{}", name.to_lowercase());
            let worker = store
                .create_worker(name, ProviderKind::ClaudeCode, &workspace, false, 1)
                .unwrap();
            if board_read {
                let edit = swarm_persistence::WorkerProfileEdit {
                    board_read: Some(true),
                    ..Default::default()
                };
                store.update_worker_profile(worker.id, &edit).unwrap();
            }
            store
                .bind_worker_session(worker.id, WorkerSessionId::new())
                .unwrap();
            worker.id
        }

        fn tasks(
            service: &TaskService,
            queen: AgentPrincipal,
            worker: &WorkerProfile,
            other: WorkerId,
            tool: AgentPrincipal,
        ) -> GateTasks {
            let store = service.store();
            let task = |title: &str| {
                let created =
                    service.create_task(queen, title, "", TaskPriority::Normal, &worker.workspace);
                created.unwrap().id
            };
            let assign = |id: TaskId, to: WorkerId| service.assign_task(queen, id, to).unwrap();
            let walk = |id: TaskId, states: &[TaskState]| {
                for state in states {
                    service.transition_operator_task(id, *state).unwrap();
                }
            };
            // Held under an earlier session, then the worker restarts.
            let earlier = WorkerSessionId::new();
            store.bind_worker_session(worker.id, earlier).unwrap();
            let stale = task("Held before a restart");
            assign(stale, worker.id);
            store.release_worker_session(earlier).unwrap();
            store
                .bind_worker_session(worker.id, WorkerSessionId::new())
                .unwrap();
            let held = task("Held now");
            assign(held, worker.id);
            let abandoned = task("Abandoned while held");
            assign(abandoned, worker.id);
            walk(abandoned, &[TaskState::Abandoned]);
            // Finished before another goes Active: a worker holds one at a time.
            let finished = task("Finished");
            assign(finished, worker.id);
            walk(
                finished,
                &[TaskState::Ready, TaskState::Active, TaskState::Review],
            );
            store
                .record_task_deployment(finished, "production", "release 7", 1_000)
                .unwrap();
            service
                .transition_operator_task_with_note(finished, TaskState::Completed, "Released.")
                .unwrap();
            let active = task("Active now");
            assign(active, worker.id);
            walk(active, &[TaskState::Ready, TaskState::Active]);
            let removed = task("Removed");
            service.remove_operator_task(removed).unwrap();
            let elsewhere = task("Someone else's");
            assign(elsewhere, other);
            let request = crate::task_intake::IntakeRequest {
                title: "Filed by a tool",
                description: "From an email.",
                priority: TaskPriority::Normal,
                workspace: None,
                recommended_worker: None,
                source_link: None,
                source_jira_key: None,
                requested_by: None,
                importance: None,
            };
            let filed = service.file_intake_task(tool, &request).unwrap().id;
            GateTasks {
                stale,
                held,
                abandoned,
                finished,
                active,
                loose: task("Nobody's"),
                removed,
                elsewhere,
                filed,
            }
        }

        fn principal(&self, id: WorkerId) -> AgentPrincipal {
            AgentPrincipal::from(&self.service.store().get_worker_profile(id).unwrap())
        }

        fn ids(&self) -> [TaskId; 10] {
            let t = &self.tasks;
            [
                t.stale,
                t.held,
                t.abandoned,
                t.finished,
                t.active,
                t.loose,
                t.removed,
                t.elsewhere,
                t.filed,
                TaskId::new(),
            ]
        }

        /// Every gate answers for `principal` what the whole board answered.
        fn assert_agrees(&self, who: &str, principal: AgentPrincipal) {
            let service = &self.service;
            let board = service.store().list_tasks().unwrap();
            // The old act rule, applied to the whole board as it used to be.
            let acts = board
                .iter()
                .filter(|task| {
                    principal.role == WorkerRole::Queen
                        || principal.active_session_id.is_some_and(|session_id| {
                            task.assigned_worker_id == Some(principal.worker_id)
                                && task.assigned_session_id == Some(session_id)
                                && task.state != TaskState::Completed
                        })
                })
                .map(|task| task.id)
                .collect::<Vec<_>>();
            let visible = service.list_visible_tasks(principal).unwrap();
            let visible = visible.iter().map(|task| task.id).collect::<Vec<_>>();
            assert_eq!(visible, acts, "{who}");
            let readable = service.list_tasks_readable_by(principal).unwrap();
            for id in self.ids() {
                let may_act = service.visible_task(principal, id).unwrap().is_some();
                assert_eq!(may_act, acts.contains(&id), "{who} acting on {id}");
                let may_read = service.task_readable_by(principal, id).unwrap();
                let listed = readable.iter().any(|task| task.id == id);
                assert_eq!(may_read, listed, "{who} reading {id}");
            }
            let mut finished = board
                .into_iter()
                .filter(|task| {
                    task.assigned_worker_id == Some(principal.worker_id)
                        && task.state == TaskState::Completed
                })
                .collect::<Vec<_>>();
            finished.sort_by_key(|task| std::cmp::Reverse(task.updated_at));
            let narrowed = service.tasks_this_worker_finished(principal).unwrap();
            assert_eq!(narrowed, finished, "{who}");
        }
    }

    /// The narrowed gates give exactly the answers the whole-board reads gave
    /// (ADR 0137), for every kind of principal against every kind of task.
    #[test]
    fn the_single_task_gates_agree_with_the_whole_board_they_replaced() {
        let hive = GateHive::new();
        let (worker, reader) = (hive.principal(hive.worker.id), hive.principal(hive.reader));
        for (who, principal) in [
            ("queen", hive.queen),
            ("worker", worker),
            ("worker with no session", AgentPrincipal::from(&hive.worker)),
            ("other worker", hive.principal(hive.other)),
            ("board reader", reader),
            ("tool", hive.tool),
        ] {
            hive.assert_agrees(who, principal);
        }

        // The fixture reaches every branch, so agreement is not agreement on nothing.
        let (service, t) = (&hive.service, &hive.tasks);
        let ids_of = |tasks: Vec<Task>| tasks.into_iter().map(|task| task.id).collect::<Vec<_>>();
        let visible = ids_of(service.list_visible_tasks(worker).unwrap());
        // What a worker is on comes first (ADR 0262).
        assert_eq!(visible, [t.active, t.held, t.abandoned]);
        assert!(service.task_readable_by(reader, t.elsewhere).unwrap());
        assert!(service.visible_task(reader, t.elsewhere).unwrap().is_none());
        assert_eq!(
            ids_of(service.list_tasks_readable_by(hive.tool).unwrap()),
            [t.filed]
        );
        let finished = ids_of(service.tasks_this_worker_finished(worker).unwrap());
        assert_eq!(finished, [t.finished]);
        assert!(
            service
                .visible_task(hive.queen, t.removed)
                .unwrap()
                .is_none()
        );
    }

    /// A worker records work and cannot route or bless it. Creating a draft
    /// is deliberately on the near side of that line: the work a worker finds
    /// is lost otherwise, and a draft is inert until someone readies it.
    #[test]
    fn a_worker_records_work_but_cannot_route_or_approve_it() {
        let (service, queen, worker) = setup();
        let session_id = WorkerSessionId::new();
        service
            .store()
            .bind_worker_session(worker.id, session_id)
            .unwrap();
        let running_worker = service.store().get_worker_profile(worker.id).unwrap();
        let worker_principal = AgentPrincipal::from(&running_worker);
        let task = service
            .create_task(
                AgentPrincipal::from(&queen),
                "Guarded",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .assign_task(AgentPrincipal::from(&queen), task.id, worker.id)
            .unwrap();

        let recorded = service
            .create_task(
                worker_principal,
                "Follow-up the worker found",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        assert_eq!(recorded.state, TaskState::Draft);
        assert!(recorded.assigned_worker_id.is_none());
        assert!(matches!(
            service.assign_task(worker_principal, recorded.id, worker.id),
            Err(ApplicationError::NotAuthorized)
        ));
        assert!(matches!(
            service.assign_task(worker_principal, task.id, worker.id),
            Err(ApplicationError::NotAuthorized)
        ));
        // STILL REFUSED, and now it says why and what to do instead. The
        // refusal changing shape here is the point: a worker that reads
        // "not authorized" goes looking at its assignment and its role, which
        // is the wrong place — the answer is a lifecycle rule and the route
        // that IS open to it.
        let refused = service.transition_task(worker_principal, task.id, TaskState::Completed, "");
        let Err(ApplicationError::TransitionNotPermitted(reason)) = refused else {
            panic!("a worker must not be able to complete its own work: {refused:?}");
        };
        assert!(
            reason.contains("OTHER than the author") && reason.contains("Review"),
            "and the refusal has to name the rule and the remedy: {reason}"
        );
    }

    #[test]
    fn operator_and_queen_completion_require_verification_evidence() {
        let (service, queen, worker) = setup();
        let task = service
            .create_task(
                AgentPrincipal::from(&queen),
                "Prove completion",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            service.transition_operator_task(task.id, state).unwrap();
        }

        assert!(matches!(
            service.transition_operator_task_with_note(task.id, TaskState::Completed, "  "),
            Err(ApplicationError::Store(
                TaskStoreError::CompletionEvidenceRequired
            ))
        ));
        assert!(matches!(
            service.transition_task(
                AgentPrincipal::from(&queen),
                task.id,
                TaskState::Completed,
                ""
            ),
            Err(ApplicationError::Store(
                TaskStoreError::CompletionEvidenceRequired
            ))
        ));
        // Prose no longer closes a task on its own. Operator ruling,
        // 2026-08-21: nothing completes without a deployment, whatever the
        // task's source.
        assert!(matches!(
            service.transition_task(
                AgentPrincipal::from(&queen),
                task.id,
                TaskState::Completed,
                "Tests passed and the approved release is live.",
            ),
            Err(ApplicationError::Store(
                TaskStoreError::CompletionEvidenceRequired
            ))
        ));
        service
            .store()
            .record_task_deployment(task.id, "production", "release 42", 1_000)
            .unwrap();
        let completed = service
            .transition_task(
                AgentPrincipal::from(&queen),
                task.id,
                TaskState::Completed,
                "Tests passed and the approved release is live.",
            )
            .unwrap();
        assert_eq!(completed.state, TaskState::Completed);
        assert_eq!(
            service
                .store()
                .list_task_activity(task.id, 10)
                .unwrap()
                .events
                .last()
                .unwrap()
                .note,
            "Tests passed and the approved release is live."
        );
    }

    /// ⚠️ THE STATE THAT HAD 25 OCCUPANTS IN ONE EVENING. Queen turned 22 drafts
    /// into blocked tasks in 25 minutes and assigned none of them; 24 of the 25
    /// had never been assigned to anyone at any point. Nothing objected, and
    /// `unattended_block_candidates` joins on the assignee, so nothing could see
    /// them afterwards either — the board read 32 blocked while Needs You read 0.
    #[test]
    fn work_nobody_owns_cannot_be_parked_as_blocked() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "Under-specified",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();

        let refused = service.transition_task(
            queen_principal,
            task.id,
            TaskState::Blocked,
            "Needs scoping",
        );

        match refused {
            Err(ApplicationError::TransitionNotPermitted(reason)) => assert!(
                reason.contains("somebody who owes it"),
                "the refusal has to name the missing half: {reason}"
            ),
            other => panic!("an ownerless block must be refused, got {other:?}"),
        }
        assert_ne!(
            service.store().get_task(task.id).unwrap().state,
            TaskState::Blocked
        );
    }

    /// Blocked has to name what it waits for, as a link the board can act on.
    /// Only 6 of 32 blocked tasks carried one when this was written.
    #[test]
    fn blocked_work_must_name_what_it_waits_for() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "Owned",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();

        let refused = service.transition_task(
            queen_principal,
            task.id,
            TaskState::Blocked,
            "Waiting on something",
        );

        match refused {
            Err(ApplicationError::TransitionNotPermitted(reason)) => assert!(
                reason.contains("name what it waits for"),
                "an owner alone is not enough: {reason}"
            ),
            other => panic!("a block naming nothing must be refused, got {other:?}"),
        }
    }

    /// Another worker on the board is not someone off it: a wait on them
    /// rested until its Recheck and came back unchanged (ADR 0166). It is
    /// refused with the link that works. Queen, named alone, is her own wait.
    #[test]
    fn a_wait_naming_another_worker_on_the_board_is_refused() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let other = service
            .store()
            .create_worker(
                "Platform",
                swarm_domain::ProviderKind::ClaudeCode,
                "/elsewhere",
                false,
                1,
            )
            .unwrap();
        let task = service
            .create_task(
                queen_principal,
                "Payments B1",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();
        let recheck = swarm_domain::format_rfc3339_seconds(
            i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
            )
            .unwrap()
                + 2 * 86_400,
        );
        for party in [other.name.as_str(), " platform "] {
            let refused = service.transition_task(
                queen_principal,
                task.id,
                TaskState::Blocked,
                &format!("Waiting on: {party}\nNeeds: its release of main\nRecheck: {recheck}"),
            );
            match refused {
                Err(ApplicationError::TransitionNotPermitted(reason)) => assert!(
                    reason.contains("worker on this board") && reason.contains("prerequisite_id"),
                    "{party}: {reason}"
                ),
                other => panic!("{party}: a wait on a board worker must be refused, got {other:?}"),
            }
        }
        let outside = service
            .transition_task(
                queen_principal,
                task.id,
                TaskState::Blocked,
                &format!("Waiting on: Spectrum\nNeeds: X4 back to Available\nRecheck: {recheck}"),
            )
            .unwrap();
        assert_eq!(
            outside.next_move_owner,
            swarm_domain::NextMoveOwner::Blocked
        );
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        let blocked = service
            .transition_task(
                queen_principal,
                task.id,
                TaskState::Blocked,
                "Waiting on: Queen\nNeeds: her GO on the exact head",
            )
            .unwrap();
        assert_eq!(blocked.next_move_owner, swarm_domain::NextMoveOwner::Queen);
    }

    /// ⚠️ A RELEASE ON THE BOARD IS NOT SOMEONE OFF IT (ADR 0303). Three
    /// built branches waited on a production release as an outside party,
    /// with a Recheck hours out, while the task carrying that release was on
    /// the board. It completed, and they sat until the Recheck. A wait naming
    /// an open task by its id is refused with the link that works, and the
    /// link brings the work back when that task completes. Once it is done,
    /// naming it is a citation, and so is naming the blocked task itself.
    #[test]
    fn a_wait_naming_an_open_task_on_the_board_is_refused_for_the_link() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Ship branch B");
        let release = service
            .store
            .create_task("Release the database upgrade", &worker.workspace)
            .unwrap();
        service
            .store
            .transition_task(release.id, TaskState::Ready)
            .unwrap();
        let at = unix_now();
        let recheck = swarm_domain::format_rfc3339_seconds(at + 2 * 86_400);
        let block = |note: &str, link: Option<BlockerLink>| {
            service.transition_task_naming_blocker(
                principal,
                task,
                TaskState::Blocked,
                note,
                link,
                at,
            )
        };

        let outside = format!(
            "Waiting on: the {} production release\nNeeds: it is in production\n\
             Recheck: {recheck}",
            release.id
        );
        match block(&outside, None) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => {
                assert!(reason.contains(&release.id.to_string()), "{reason}");
                assert!(reason.contains("Release the database upgrade"), "{reason}");
                assert!(reason.contains("prerequisite_id"), "{reason}");
            }
            other => panic!("a wait on an open board task must be refused, got {other:?}"),
        }
        assert_eq!(
            service.store.get_task(task).unwrap().state,
            TaskState::Active
        );

        let linked = block(
            "Needs from it: the upgraded database in production",
            Some(BlockerLink::Prerequisite(release.id)),
        )
        .unwrap();
        assert_eq!(
            linked.wait.map(|wait| wait.kind),
            Some(swarm_domain::TaskWaitKind::Task)
        );
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            service.store.transition_task(release.id, state).unwrap();
        }
        assert_eq!(
            service
                .store
                .resume_cleared_waits(unix_now())
                .unwrap()
                .resumed,
            [task]
        );

        let citing = format!(
            "Waiting on: Spectrum, as {} and {task} say\nNeeds: X4 back to Available\n\
             Recheck: {recheck}",
            release.id
        );
        block(&citing, None).unwrap();
    }

    /// Parks `task` on a decision that is PENDING at the moment it blocks.
    ///
    /// Built at the store level on purpose: the unit under test is what happens
    /// when the ANSWER arrives, and driving the block through the transition
    /// guard would test that guard instead. A decision link attaches to Blocked
    /// or Review work, so the link is recorded after the task is parked, which
    /// is also the order the real board produced.
    fn park_on_a_pending_decision(
        service: &TaskService,
        queen: &WorkerProfile,
        worker: &WorkerProfile,
        task: TaskId,
    ) -> swarm_domain::DecisionRequestId {
        let actions = vec!["Keep parked".to_owned(), "Release it".to_owned()];
        let decision = service
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(task),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Park or release?",
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "Keep parked",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        service
            .store
            .transition_task(task, TaskState::Ready)
            .unwrap();
        service
            .store
            .transition_task(task, TaskState::Active)
            .unwrap();
        service
            .store
            .transition_task(task, TaskState::Blocked)
            .unwrap();
        let revision = service
            .store
            .queen_task_review_evidence(task)
            .unwrap()
            .evidence_revision;
        service
            .store
            .add_task_decision_link(
                task,
                decision.id,
                "Waiting on the operator.",
                &revision,
                // Recording a decision link is Queen's, not a worker's.
                &TaskActivityActor::worker(queen.id),
                2_000,
            )
            .unwrap();
        decision.id
    }

    /// ⚠️ THE GUARD TOLD A WORKER TO NAME A BLOCKER IT HAD ALREADY NAMED.
    ///
    /// `swarm_request_decision` raises a decision FROM a task, which records the
    /// gate as `decision_requests.task_id` — primary membership — and writes no
    /// row in `task_decision_links`. `task_has_live_blocker` read only the
    /// link table, so the commonest gating in the system was invisible to it and
    /// the block was refused as "under-specified".
    ///
    /// This is a LIVE instance, not a shape: on the board the day it was found,
    /// 6 of the 13 blocked tasks that appeared link-less were gated this way.
    /// Whoever hit it would have been told to pass an id for something already
    /// recorded, with nothing to pass that would have satisfied the check.
    #[test]
    fn a_block_gated_by_the_decision_raised_from_it_is_not_called_under_specified() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "Gated by its own decision",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let actions = vec!["Go".to_owned(), "Stop".to_owned()];
        service
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(task.id),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Which way?",
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "Go",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        assert!(
            service
                .store
                .task_decision_links(task.id)
                .unwrap()
                .is_empty(),
            "the fixture must exercise PRIMARY membership, with no link row at all"
        );

        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();
        let principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        service
            .transition_task_naming_blocker(
                principal,
                task.id,
                TaskState::Active,
                "Starting",
                None,
                1_000,
            )
            .unwrap();

        service
            .transition_task_naming_blocker(
                principal,
                task.id,
                TaskState::Blocked,
                "Waiting on the decision this task raised.",
                None,
                2_000,
            )
            .expect("a gate recorded as primary membership IS a named blocker");
    }

    /// ⚠️ THE ANSWER IS WHAT TURNS A WAIT INTO A PARK, AND NOTHING NOTICED.
    ///
    /// This is the case a check at BLOCK time can never catch, and the reason
    /// that version was abandoned. The task blocks on a PENDING decision, which
    /// is correct and needs no date — the board can see exactly what will end
    /// it. Seven hours later on the real board, the operator answered, and at
    /// that instant the task stopped having anything to wait for. Its row did
    /// not change. Its state did not change. Only the meaning did.
    ///
    /// Measured: five tasks linked to 01a08715-9309 at 2026-09-09 12:52 while
    /// pending; it resolved at 20:06 and they sat invisible afterwards.
    #[test]
    fn answering_a_decision_asks_about_the_work_it_leaves_parked() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "Parked by an answer",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let decision = park_on_a_pending_decision(&service, &queen, &worker, task.id);
        let before = service.store.list_decision_requests().unwrap().len();

        service
            .resolve_operator_decision(decision, "Keep parked", "", "test")
            .unwrap();

        // ⚠️ NOT ASSERTED BY RE-RUNNING THE DETECTION HERE. That read would be
        // confounded by this very feature: the question it raises is itself a
        // PENDING decision on the same task, which the detection then correctly
        // excludes. Asserting on the raised question is the only uncontaminated
        // observation available after the fact.
        let after = service.store.list_decision_requests().unwrap();
        assert_eq!(
            after.len(),
            before + 1,
            "answering must raise ONE question about the work it left with no way back"
        );
        let raised = after
            .iter()
            .find(|request| request.title == "Work left parked by an answer")
            .expect("the follow-up question exists");
        assert!(
            raised.summary.contains("\"Parked by an answer\"")
                && raised.reason.contains(&task.id.to_string()),
            "it must name the task it is about: {} {}",
            raised.summary,
            raised.reason
        );
        assert_eq!(
            service.store.get_task(task.id).unwrap().state,
            TaskState::Blocked,
            "the task STAYS PARKED — only the question comes back"
        );
    }

    /// Blocks `task` on Queen, as its worker does when it needs her word.
    fn wait_on_queen(service: &TaskService, task: TaskId) {
        service
            .store
            .change_block_wait(
                task,
                "Waiting on: Queen\nNeeds: a go for the second half",
                &TaskActivityActor::system(),
            )
            .unwrap();
    }

    /// An answer that does not say to wait sends the work back to the queue,
    /// and no card asks what the operator answered the same way 79 times of 79
    /// (ADR 0281). The worker reads what they said from the note.
    #[test]
    fn an_answer_puts_the_work_it_left_parked_back_in_the_queue_without_asking() {
        let (service, queen, worker) = setup();
        let task = service
            .create_task(
                AgentPrincipal::from(&queen),
                "Parked by an answer",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let decision = park_on_a_pending_decision(&service, &queen, &worker, task.id);
        wait_on_queen(&service, task.id);
        let before = service.store.list_decision_requests().unwrap().len();

        service
            .resolve_operator_decision(decision, "Release it", "", "test")
            .unwrap();

        assert_eq!(
            service.store.list_decision_requests().unwrap().len(),
            before,
            "nobody is asked"
        );
        assert_eq!(
            service.store.get_task(task.id).unwrap().state,
            TaskState::Ready
        );
        let note = service
            .store
            .list_task_activity(task.id, 50)
            .unwrap()
            .events
            .into_iter()
            .filter(|entry| entry.to_state == Some(TaskState::Ready))
            .max_by_key(|entry| entry.sequence)
            .unwrap()
            .note;
        assert!(
            note.contains("they answered \"Park or release?\" with \"Release it\""),
            "{note}"
        );
    }

    /// A block that waited for the card itself comes back by itself, with the
    /// coordination pass's own note. The check used to race that pass, and
    /// asked about the tasks it reached first.
    #[test]
    fn work_that_waited_on_the_card_itself_is_left_to_come_back_by_itself() {
        let (service, queen, worker) = setup();
        let task = service
            .create_task(
                AgentPrincipal::from(&queen),
                "Waits on the card",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let decision = park_on_a_pending_decision(&service, &queen, &worker, task.id);
        let before = service.store.list_decision_requests().unwrap().len();

        service
            .resolve_operator_decision(decision, "Release it", "", "test")
            .unwrap();

        assert_eq!(
            service.store.list_decision_requests().unwrap().len(),
            before
        );
        assert_eq!(
            service.store.resume_cleared_waits(3_000).unwrap().resumed,
            [task.id]
        );
    }

    /// What the operator said they would do themselves waits on them, in Needs
    /// you with Done. Three times in 21 days the card asked about exactly that,
    /// a moment after they had said so.
    #[test]
    fn work_the_operator_took_on_themselves_is_not_put_back_or_asked_about() {
        let (service, queen, worker) = setup();
        let task = service
            .create_task(
                AgentPrincipal::from(&queen),
                "Needs a sign-in",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active] {
            service.store.transition_task(task.id, state).unwrap();
        }
        let actions = vec!["I will sign in later".to_owned()];
        let card = service
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: Some(task.id),
                kind: swarm_domain::DecisionRequestKind::Help,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Please sign in",
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "",
                allowed_actions: &actions,
                operator_actions: &actions,
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        let before = service.store.list_decision_requests().unwrap().len();

        service
            .resolve_operator_decision(card.id, &actions[0], "", "test")
            .unwrap();

        assert_eq!(
            service.store.list_decision_requests().unwrap().len(),
            before,
            "they are not asked what becomes of it"
        );
        let held = service.store.get_task(task.id).unwrap();
        assert_eq!(held.state, TaskState::Blocked);
        assert_eq!(
            held.wait.unwrap().kind,
            swarm_domain::TaskWaitKind::OperatorAction
        );
    }

    /// One card for everything an answer that says to wait has stopped, and
    /// its one answer settles all of it.
    #[test]
    fn one_card_settles_everything_an_answer_that_says_to_wait_has_stopped() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let [first, second] = ["The first", "The second"].map(|title| {
            service
                .create_task(
                    queen_principal,
                    title,
                    "",
                    TaskPriority::Normal,
                    &worker.workspace,
                )
                .unwrap()
                .id
        });
        let decision = park_on_a_pending_decision(&service, &queen, &worker, first);
        for state in [TaskState::Ready, TaskState::Blocked] {
            service.store.transition_task(second, state).unwrap();
        }
        let revision = service
            .store
            .queen_task_review_evidence(second)
            .unwrap()
            .evidence_revision;
        service
            .store
            .add_task_decision_link(
                second,
                decision,
                "The same question.",
                &revision,
                &TaskActivityActor::worker(queen.id),
                2_000,
            )
            .unwrap();

        service
            .resolve_operator_decision(decision, "Keep parked", "", "test")
            .unwrap();
        let asked = service
            .store
            .list_decision_requests()
            .unwrap()
            .into_iter()
            .filter(|card| card.title == PARKED_WORK_QUESTION_TITLE)
            .collect::<Vec<_>>();
        assert_eq!(asked.len(), 1);
        for task in [first, second] {
            assert!(
                asked[0].reason.contains(&task.to_string()),
                "{}",
                asked[0].reason
            );
        }
        assert!(
            service
                .store
                .resume_cleared_waits(3_000)
                .unwrap()
                .resumed
                .is_empty(),
            "the card holds both"
        );

        service
            .resolve_operator_decision(asked[0].id, RELEASE_PARKED_WORK_ACTION, "", "test")
            .unwrap();
        for task in [first, second] {
            assert_eq!(
                service.store.get_task(task).unwrap().state,
                TaskState::Ready
            );
        }
    }

    /// A former draft blocked behind a decision goes back to Queen when the
    /// operator answers it. It is not offered to the operator to release, which
    /// would start work nobody had made ready, and nothing moves it by itself
    /// (ADR 0152).
    #[test]
    fn answering_a_former_draft_s_decision_hands_it_to_queen() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let draft = service
            .create_task(
                queen_principal,
                "Fixture follow-up",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .store
            .assign_task_to_worker_as(draft.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        let actions = vec!["Proceed".to_owned()];
        let decision = service
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: queen.id,
                task_id: Some(draft.id),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Which scope?",
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "Proceed",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        service
            .transition_task(
                queen_principal,
                draft.id,
                TaskState::Blocked,
                "Waits on the scope decision.",
            )
            .unwrap();
        let before = service.store.list_decision_requests().unwrap().len();

        service
            .resolve_operator_decision(decision.id, "Proceed", "", "test")
            .unwrap();

        assert_eq!(
            service.store.list_decision_requests().unwrap().len(),
            before,
            "no card asks the operator to release a former draft"
        );
        assert!(
            service
                .store
                .resume_cleared_waits(i64::MAX / 2)
                .unwrap()
                .resumed
                .is_empty()
        );
        let answered = service.store.get_task(draft.id).unwrap();
        assert_eq!(answered.state, TaskState::Blocked);
        assert_eq!(answered.next_move_owner, swarm_domain::NextMoveOwner::Queen);
    }

    /// ⚠️ AND IT MUST STAY SILENT WHEN SOMETHING ELSE STILL ENDS THE WAIT.
    ///
    /// A task that also waits on unfinished work has a terminating condition
    /// after this answer, so there is nothing to ask about. Without this the
    /// rule would raise a card every time any decision resolved anywhere near a
    /// blocked task, which is the "queue of near-identical cards" failure the
    /// operator explicitly rejected.
    #[test]
    fn answering_asks_nothing_when_the_task_still_waits_on_real_work() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let still_open = service
            .create_task(
                queen_principal,
                "Still open",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let task = service
            .create_task(
                queen_principal,
                "Waits on both",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let decision = park_on_a_pending_decision(&service, &queen, &worker, task.id);
        service
            .store
            .add_task_prerequisite(
                task.id,
                still_open.id,
                "Also waiting on this",
                // Recording a prerequisite is Queen's, like a decision link.
                &TaskActivityActor::worker(queen.id),
                2_500,
            )
            .unwrap();
        let before = service.store.list_decision_requests().unwrap().len();

        service
            .resolve_operator_decision(decision, "Keep parked", "", "test")
            .unwrap();

        assert_eq!(
            service.store.list_decision_requests().unwrap().len(),
            before,
            "work that still waits on an unfinished task needs no question asked"
        );
    }

    /// ⚠️ THE BOARD NAMES YOUR BLOCKER AND THEN REFUSES TO SHOW IT TO YOU.
    ///
    /// A blocked worker sees THAT it is blocked and by which task — the
    /// prerequisite arrives on its own task with a title and a state — and could
    /// not read the task it was waiting on. Hit first-hand on 01a091a1-4b43,
    /// where the prerequisite's answer had to be read out of the database
    /// directly because `swarm_read_task_history` refused it.
    ///
    /// Narrow on purpose: a prerequisite RECORDED on a task this worker holds,
    /// and a read only. Nothing about tasks the board has not already named to
    /// this worker as its own blocker.
    #[test]
    fn a_worker_may_read_the_task_its_own_work_waits_on() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let waits_on = service
            .create_task(
                queen_principal,
                "The thing it waits on",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let mine = service
            .create_task(
                queen_principal,
                "Waiting",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .assign_task(queen_principal, mine.id, worker.id)
            .unwrap();
        let worker_principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };

        // Before the link exists it is somebody else's task and stays refused.
        assert!(
            service
                .may_read_task(worker_principal, waits_on.id)
                .is_err(),
            "an unrelated task must not become readable just by existing"
        );

        service
            .store
            .add_task_prerequisite(
                mine.id,
                waits_on.id,
                "Named by the worker",
                &TaskActivityActor::worker(worker.id),
                1,
            )
            .unwrap();

        service
            .may_read_task(worker_principal, waits_on.id)
            .expect("the task the board says you are waiting on must be readable");
    }

    /// A read link (ADR 0182): Queen opens another repository's task to this
    /// worker, through every read `swarm_read_task_history` makes. The worker
    /// cannot open one itself.
    #[test]
    fn a_worker_reads_a_task_queen_linked_for_it_and_cannot_link_one_itself() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let rules = service
            .create_task(
                queen_principal,
                "Holds the operator's rules",
                "",
                TaskPriority::Normal,
                "/another/repository",
            )
            .unwrap();
        let mine = service
            .create_task(
                queen_principal,
                "Follows them",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .assign_task(queen_principal, mine.id, worker.id)
            .unwrap();
        let worker_principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        let link = swarm_domain::TaskReadLinkChange {
            task_id: mine.id,
            readable_task_id: rules.id,
            operation: swarm_domain::ReadLinkOperation::Add,
            reason: "Holds the rules this work follows.".into(),
        };
        assert!(service.may_read_task(worker_principal, rules.id).is_err());
        assert!(
            service
                .change_task_read_link(worker_principal, &link, 1)
                .is_err(),
            "a worker must not open another task to itself"
        );
        assert!(service.may_read_task(worker_principal, rules.id).is_err());

        let links = service
            .change_task_read_link(queen_principal, &link, 1)
            .unwrap();
        assert_eq!(links[0].readable_task_id, rules.id);
        service
            .read_task_history(worker_principal, rules.id, 10)
            .expect("the linked task's history is readable");
        service
            .read_task_evidence(worker_principal, rules.id)
            .expect("so is its evidence");
        service
            .read_task_messages(worker_principal, rules.id)
            .expect("and its messages");

        service
            .change_operator_task_read_link(
                &swarm_domain::TaskReadLinkChange {
                    operation: swarm_domain::ReadLinkOperation::Remove,
                    ..link
                },
                2,
            )
            .unwrap();
        assert!(
            service.may_read_task(worker_principal, rules.id).is_err(),
            "removing the link closes the read"
        );
    }

    /// ⚠️ AND IT MUST NOT WIDEN INTO A GENERAL BOARD READ. The link is what
    /// grants the read; another worker's prerequisite grants nothing.
    #[test]
    fn a_prerequisite_of_somebody_elses_task_stays_refused() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let waits_on = service
            .create_task(
                queen_principal,
                "Somebody else's blocker",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        // Assigned to NOBODY, so the prerequisite below is not this worker's.
        let theirs = service
            .create_task(
                queen_principal,
                "Not mine",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .store
            .add_task_prerequisite(
                theirs.id,
                waits_on.id,
                "Named by Queen",
                &TaskActivityActor::worker(queen.id),
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();

        assert!(
            service
                .may_read_task(
                    AgentPrincipal {
                        worker_id: worker.id,
                        role: WorkerRole::Worker,
                        active_session_id: Some(session),
                    },
                    waits_on.id
                )
                .is_err(),
            "a prerequisite recorded on work this worker does not hold grants nothing"
        );
    }

    /// ⚠️ THE AFFORDANCE THIS CONTROL SHIPPED WITHOUT, for one working day.
    ///
    /// The guard above demanded a structured blocker and the refusal named two
    /// tools to record one — both Queen-only. A worker with a real, evidenced
    /// blocker was told to do something it had no way to do, and because the
    /// message named specific tools it read as a malformed call rather than a
    /// permission boundary. The honest response is to retry, reword, and leave
    /// the task Active: the exact silent stall the guard exists to prevent,
    /// reached from the other side. Hit twice in one day before it was found.
    #[test]
    fn a_worker_can_name_its_own_blocker_on_the_call_that_blocks() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let waits_on = service
            .create_task(
                queen_principal,
                "The thing it waits on",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let task = service
            .create_task(
                queen_principal,
                "Waiting",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();
        let worker_principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        service
            .transition_task(worker_principal, task.id, TaskState::Active, "")
            .unwrap();

        let blocked = service
            .transition_task_naming_blocker(
                worker_principal,
                task.id,
                TaskState::Blocked,
                "Waiting on the other task\nNeeds from it: the column it adds",
                Some(BlockerLink::Prerequisite(waits_on.id)),
                1,
            )
            .expect("a worker naming its blocker must be able to park its own work");

        assert_eq!(blocked.state, TaskState::Blocked);
        assert!(
            service.store.task_has_live_blocker(task.id).unwrap(),
            "the link must actually be recorded, not merely accepted"
        );
    }

    /// ADR 0265. Work parked behind other work only for its order looked like
    /// work that cannot start, and hid from whoever was free.
    #[test]
    fn a_worker_blocking_ready_work_on_a_task_says_what_it_needs_from_it() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Export the orders");
        service
            .store
            .transition_task(task, TaskState::Blocked)
            .unwrap();
        service
            .store
            .transition_task(task, TaskState::Ready)
            .unwrap();
        let upstream = service
            .store
            .create_task("Record when an order is paid", "/workspace/petal")
            .unwrap();
        let block = |note: &str, at: i64| {
            service.transition_task_naming_blocker(
                principal,
                task,
                TaskState::Blocked,
                note,
                Some(BlockerLink::Prerequisite(upstream.id)),
                at,
            )
        };

        for (note, says) in [
            ("Waits on the paid date.", "Needs from it: <"),
            (
                "Parked.\nNeeds from it: nothing, that one goes first",
                "not a place in the queue",
            ),
        ] {
            match block(note, 10) {
                Err(ApplicationError::TransitionNotPermitted(reason)) => {
                    assert!(reason.contains(says), "{reason}");
                    assert!(reason.contains("swarm_promote_task"), "{reason}");
                }
                other => panic!("{note:?} must be refused, got {other:?}"),
            }
            assert_eq!(
                service.store.get_task(task).unwrap().state,
                TaskState::Ready
            );
            assert!(
                service.store.task_prerequisites(task).unwrap().is_empty(),
                "a refused block leaves no link behind"
            );
        }

        let blocked = block(
            "Waits on the paid date.\nNeeds from it: the paid_at column it adds to orders",
            20,
        )
        .expect("it says what is missing");
        assert_eq!(blocked.state, TaskState::Blocked);
        assert_eq!(
            service.store.task_prerequisites(task).unwrap()[0].reason,
            "the paid_at column it adds to orders",
            "the board shows the need, not a fixed sentence"
        );
    }

    /// Active work that only makes way for something else goes back to Ready
    /// (ADR 0270). Blocked on it, the board named a wait that did not exist.
    #[test]
    fn active_work_makes_way_by_going_back_to_ready() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Tidy the labels");
        let urgent = service
            .store
            .create_task("Payments fail", "/workspace/petal")
            .unwrap();
        let state = || service.store.get_task(task).unwrap().state;
        let refused = |result: Result<Task, ApplicationError>, says: &str| match result {
            Err(ApplicationError::TransitionNotPermitted(reason)) => {
                assert!(reason.contains(says), "{reason}");
            }
            other => panic!("must be refused with {says:?}, got {other:?}"),
        };

        refused(
            service.transition_task_naming_blocker(
                principal,
                task,
                TaskState::Blocked,
                "Needs from it: nothing, Queen ordered that the other one goes first",
                Some(BlockerLink::Prerequisite(urgent.id)),
                10,
            ),
            "back to Ready",
        );
        let aside = |by: AgentPrincipal, note: &str| {
            service.transition_task(by, task, TaskState::Ready, note)
        };
        refused(aside(principal, " "), "what goes first");
        refused(
            aside(principal, "Waiting on: Queen\nNeeds: which label wins"),
            "move it to Blocked",
        );
        refused(aside(AgentPrincipal::from(&queen), ""), "what goes first");
        assert_eq!(state(), TaskState::Active, "a refused move moves nothing");

        let set_aside = aside(principal, "Payments fail, so that goes first.").unwrap();
        assert_eq!(set_aside.state, TaskState::Ready);
        assert_eq!(set_aside.assigned_worker_id, Some(worker.id));
        assert_eq!(
            set_aside.set_aside.map(|aside| aside.why).as_deref(),
            Some("Payments fail, so that goes first.")
        );

        // Work handed in is not set aside: that way back is still Queen's.
        for target in [TaskState::Active, TaskState::Review] {
            service
                .transition_task(principal, task, target, "Done")
                .unwrap();
        }
        refused(aside(principal, "One more look"), "Only Active work");
        assert_eq!(state(), TaskState::Review);
    }

    #[test]
    fn queen_cannot_link_waiting_work_only_to_order_it() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let ready = |title: &str| {
            let task = service.store.create_task(title, &worker.workspace).unwrap();
            service
                .store
                .transition_task(task.id, TaskState::Ready)
                .unwrap()
        };
        let (later, sooner) = (ready("Later"), ready("Sooner"));
        let mut change = swarm_domain::TaskPrerequisiteChange {
            task_id: later.id,
            prerequisite_id: sooner.id,
            operation: swarm_domain::PrerequisiteOperation::Add,
            reason: "Low priority; taken after the other cards.".into(),
            whole_release: false,
        };

        match service.change_task_prerequisite(queen_principal, &change, 10) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => {
                assert!(reason.contains("swarm_promote_task"), "{reason}");
            }
            other => panic!("order is not a prerequisite, got {other:?}"),
        }
        assert!(
            service
                .store
                .task_prerequisites(later.id)
                .unwrap()
                .is_empty()
        );

        change.reason = "Reads the rows it writes".into();
        service
            .change_task_prerequisite(queen_principal, &change, 11)
            .expect("a need is a prerequisite");
        // Undoing an order link says why in the same words.
        change.operation = swarm_domain::PrerequisiteOperation::Remove;
        change.reason = "It only meant that one goes first".into();
        let unlinked = service
            .change_task_prerequisite(queen_principal, &change, 12)
            .expect("taking a link away is never refused for its words");
        assert!(unlinked.prerequisites.is_empty());
    }

    /// ⚠️ THE REQUIREMENT IS UNCHANGED; ONLY ITS AFFORDANCE MOVED.
    /// Supplying the link inline must not become a way to block without one.
    #[test]
    fn a_worker_still_cannot_block_while_naming_nothing() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "Waiting",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();
        let worker_principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        service
            .transition_task(worker_principal, task.id, TaskState::Active, "")
            .unwrap();

        match service.transition_task_naming_blocker(
            worker_principal,
            task.id,
            TaskState::Blocked,
            "Waiting on something",
            None,
            1,
        ) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => assert!(
                reason.contains("name what it waits for")
                    && reason.contains("Waiting on: operator"),
                "the guard must still bite, and teach the wait format: {reason}"
            ),
            other => panic!("a block naming nothing must still be refused, got {other:?}"),
        }
    }

    /// A link that no longer holds names nothing (ADR 0240). Any link used
    /// to let a block through, so one naming only finished work sat in
    /// Blocked with no wait, and no tab could say what it waited on.
    #[test]
    fn a_block_naming_only_finished_work_is_refused() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let (task, worker_principal) =
            worker_active_on(&service, &queen, &worker, "Follows the old work");
        let finished = service
            .create_task(
                queen_principal,
                "Done already",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .store
            .add_task_prerequisite(
                task,
                finished.id,
                "older",
                &TaskActivityActor::operator(),
                1,
            )
            .unwrap();
        for state in [
            TaskState::Ready,
            TaskState::Active,
            TaskState::Review,
            TaskState::Completed,
        ] {
            service.store.transition_task(finished.id, state).unwrap();
        }

        match service.transition_task_naming_blocker(
            worker_principal,
            task,
            TaskState::Blocked,
            "Waiting on the old work",
            None,
            2,
        ) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => assert!(
                reason.contains("already finished"),
                "the refusal says why the link does not count: {reason}"
            ),
            other => panic!("a block on finished work must be refused, got {other:?}"),
        }
        assert_eq!(
            service.store.get_task(task).unwrap().state,
            TaskState::Active
        );

        let open = service
            .create_task(
                queen_principal,
                "Still to do",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let blocked = service
            .transition_task_naming_blocker(
                worker_principal,
                task,
                TaskState::Blocked,
                "Waiting on the new work\nNeeds from it: the endpoint it serves",
                Some(BlockerLink::Prerequisite(open.id)),
                3,
            )
            .expect("unfinished work still names what it waits on");
        assert_eq!(blocked.state, TaskState::Blocked);
    }

    /// A worker with an Active task, for the part-2 tests (ADR 0119).
    fn worker_active_on(
        service: &TaskService,
        queen: &WorkerProfile,
        worker: &WorkerProfile,
        title: &str,
    ) -> (TaskId, AgentPrincipal) {
        let queen_principal = AgentPrincipal::from(queen);
        let task = service
            .create_task(
                queen_principal,
                title,
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();
        let principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        service
            .transition_task(principal, task.id, TaskState::Active, "")
            .unwrap();
        (task.id, principal)
    }

    /// ADR 0119 Decision 5. RCG Networks held Phase E Active while it waited
    /// on the operator, so its next task and every message about its other
    /// work queued behind it. Asking is waiting: the task blocks on the answer.
    #[test]
    fn a_worker_asking_about_its_own_active_task_blocks_it_on_the_answer() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "SOA Phase E");

        let decision = service
            .create_decision(
                principal,
                &decision_input(
                    Some(task),
                    DecisionRequestKind::Input,
                    "Approve M2?",
                    &["Yes", "No"],
                ),
            )
            .unwrap();

        let blocked = service.store.get_task(task).unwrap();
        assert_eq!(blocked.state, TaskState::Blocked);
        assert_eq!(
            blocked.wait.map(|wait| wait.kind),
            Some(swarm_domain::TaskWaitKind::Decision)
        );
        assert_eq!(
            blocked.next_move_owner,
            swarm_domain::NextMoveOwner::Operator
        );
        assert_eq!(decision.state, swarm_domain::DecisionRequestState::Pending);
    }

    /// Nine of the twelve operator actions workers had named by 2026-10-21
    /// were decisions, each a to-do in Needs you that Done could not answer.
    #[test]
    fn a_decision_named_as_an_operator_action_is_refused_and_an_action_is_not() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Preview mode");

        match service.transition_task_naming_blocker(
            principal,
            task,
            TaskState::Blocked,
            "Waiting on: operator\nNeeds: approve the merge of PR #112",
            None,
            1,
        ) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => assert!(
                reason.contains("swarm_request_decision"),
                "the refusal names the way to ask: {reason}"
            ),
            other => panic!("an approval named as an action must be refused, got {other:?}"),
        }
        assert_eq!(
            service.store.get_task(task).unwrap().state,
            TaskState::Active
        );

        let blocked = service
            .transition_task_naming_blocker(
                principal,
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: arrange Jaco's agreement and timing",
                None,
                1,
            )
            .unwrap();
        assert_eq!(
            blocked.wait.map(|wait| wait.kind),
            Some(swarm_domain::TaskWaitKind::OperatorAction)
        );
    }

    /// Already asked, the decision is what the block waits on.
    #[test]
    fn a_decision_named_as_an_action_waits_on_it_when_it_is_already_asked() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Duplicated products");
        let mut input = decision_input(
            Some(task),
            DecisionRequestKind::Input,
            "Should a copy start Hidden?",
            &["Start Hidden", "Keep its audience"],
        );
        input.keep_working = true;
        service.create_decision(principal, &input).unwrap();

        let blocked = service
            .transition_task_naming_blocker(
                principal,
                task,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: choose whether a copy starts Hidden",
                None,
                1,
            )
            .unwrap();
        assert_eq!(
            blocked.wait.map(|wait| wait.kind),
            Some(swarm_domain::TaskWaitKind::Decision)
        );
    }

    /// Queen blocks a routed draft behind the prerequisite she already gave
    /// it by naming that prerequisite, and the link keeps her reason rather
    /// than being refused as a conflicting one. The worker it is routed to
    /// cannot make that call: triaging a draft is Queen's (ADR 0152).
    #[test]
    fn queen_blocks_a_draft_behind_its_prerequisite_and_its_worker_cannot() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let draft = service
            .create_task(
                queen_principal,
                "Fixture follow-up",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let upstream = service
            .create_task(
                queen_principal,
                "Fixture contract",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .store
            .transition_task(upstream.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .transition_task(upstream.id, TaskState::Blocked)
            .unwrap();
        service
            .store
            .add_task_prerequisite(
                draft.id,
                upstream.id,
                "Queen's own reason for the wait.",
                &TaskActivityActor::worker(queen.id),
                10,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .store
            .assign_task_to_worker_as(draft.id, worker.id, &TaskActivityActor::operator())
            .unwrap();

        let routed_worker = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        match service.transition_task_naming_blocker(
            routed_worker,
            draft.id,
            TaskState::Blocked,
            "Waiting on the contract.",
            Some(BlockerLink::Prerequisite(upstream.id)),
            20,
        ) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => {
                assert!(reason.contains("triaging a draft is Queen's"), "{reason}");
            }
            other => panic!("a worker must not triage a draft, got {other:?}"),
        }
        assert_eq!(
            service.store.get_task(draft.id).unwrap().state,
            TaskState::Draft
        );

        let blocked = service
            .transition_task_naming_blocker(
                queen_principal,
                draft.id,
                TaskState::Blocked,
                "Waits on the contract.",
                Some(BlockerLink::Prerequisite(upstream.id)),
                30,
            )
            .expect("naming the prerequisite a draft already has is not a conflict");
        assert_eq!(blocked.state, TaskState::Blocked);
        let links = service.store.task_prerequisites(draft.id).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].prerequisite_id, upstream.id);
        assert_eq!(links[0].reason, "Queen's own reason for the wait.");
    }

    /// ADR 0200: Queen parks Shared work behind its prerequisite without
    /// pinning it to anyone, and it comes back Ready and still Shared when the
    /// prerequisite completes. Work nobody owes is still refused.
    #[test]
    fn queen_blocks_shared_work_behind_its_prerequisite_and_it_returns_shared() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let sibling = service
            .store
            .create_worker(
                "Petal 2",
                ProviderKind::ClaudeCode,
                "/workspace/petal-2",
                false,
                2,
            )
            .unwrap();
        for profile in [&worker, &sibling] {
            service
                .store
                .set_worker_repository(profile.id, Some("/workspace/petal/.git"))
                .unwrap();
        }
        let ready = |title: &str| {
            let task = service
                .store
                .create_task(title, "/workspace/petal")
                .unwrap();
            service
                .store
                .transition_task(task.id, TaskState::Ready)
                .unwrap()
        };
        let follow_up = ready("Batch 2 of 2");
        let upstream = ready("Batch 1 of 2");
        let unowned = ready("Routed to nobody");
        match service.transition_task_naming_blocker(
            queen_principal,
            unowned.id,
            TaskState::Blocked,
            "Waits on batch 1.\nNeeds from it: the rows it writes",
            Some(BlockerLink::Prerequisite(upstream.id)),
            10,
        ) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => {
                assert!(reason.contains("needs somebody who owes it"), "{reason}");
            }
            other => panic!("unowned work must not be parked, got {other:?}"),
        }
        let (_, routing) = service
            .route_task(queen_principal, follow_up.id, worker.id, None)
            .unwrap();
        assert!(
            matches!(routing, swarm_persistence::TaskRouting::Shared { .. }),
            "{routing:?}"
        );

        let blocked = service
            .transition_task_naming_blocker(
                queen_principal,
                follow_up.id,
                TaskState::Blocked,
                "Waits on batch 1.\nNeeds from it: the rows it writes",
                Some(BlockerLink::Prerequisite(upstream.id)),
                20,
            )
            .expect("Shared work is owed by its repository's workers");
        assert_eq!(blocked.state, TaskState::Blocked);
        assert_eq!(blocked.assigned_worker_id, None);
        assert!(service.store.task_is_shared(follow_up.id).unwrap());

        service
            .store
            .assign_task_to_worker(upstream.id, sibling.id)
            .unwrap();
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            service.store.transition_task(upstream.id, state).unwrap();
        }
        let resumed = service.store.resume_cleared_waits(30).unwrap();

        assert_eq!(resumed.resumed, vec![follow_up.id]);
        let back = service.store.get_task(follow_up.id).unwrap();
        assert_eq!(back.state, TaskState::Ready);
        assert_eq!(back.assigned_worker_id, None);
        assert!(
            service.store.task_is_shared(follow_up.id).unwrap(),
            "it comes back to its repository's shared work, not to one worker"
        );
    }

    /// A draft waiting on a pending operator decision blocks behind it the
    /// same way, and naming a decision link it already carries keeps that
    /// link rather than refusing it as a conflict (ADR 0152).
    #[test]
    fn queen_blocks_a_draft_behind_a_pending_decision_it_already_names() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let elsewhere = service
            .create_task(
                queen_principal,
                "Fixture scope question",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let draft = service
            .create_task(
                queen_principal,
                "Fixture follow-up",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .store
            .assign_task_to_worker_as(draft.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        let actions = vec!["Proceed".to_owned()];
        let decision = service
            .store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: queen.id,
                task_id: Some(elsewhere.id),
                kind: swarm_domain::DecisionRequestKind::Input,
                urgency: swarm_domain::DecisionUrgency::Normal,
                title: "Which scope?",
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "Proceed",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        let revision = service
            .store
            .queen_task_review_evidence(draft.id)
            .unwrap()
            .evidence_revision;
        service
            .store
            .add_task_decision_link(
                draft.id,
                decision.id,
                "Queen's own reason for the wait.",
                &revision,
                &TaskActivityActor::worker(queen.id),
                10,
            )
            .unwrap();

        let blocked = service
            .transition_task_naming_blocker(
                queen_principal,
                draft.id,
                TaskState::Blocked,
                "Waits on the scope decision.",
                Some(BlockerLink::Decision(decision.id)),
                20,
            )
            .expect("naming the decision a draft already waits on is not a conflict");
        assert_eq!(blocked.state, TaskState::Blocked);
        assert_eq!(
            blocked.next_move_owner,
            swarm_domain::NextMoveOwner::Operator
        );
        let links = service.store.task_decision_links(draft.id).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].reason, "Queen's own reason for the wait.");
    }

    /// A draft's block naming work that can no longer finish is refused before
    /// the link is written. Written first, a link to abandoned work would leave
    /// the draft unable to move to Ready or Blocked (ADR 0152).
    #[test]
    fn a_draft_block_naming_finished_work_writes_nothing() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let draft = service
            .create_task(
                queen_principal,
                "Fixture follow-up",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let dropped = service
            .create_task(
                queen_principal,
                "Fixture dropped contract",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .store
            .transition_task(dropped.id, TaskState::Abandoned)
            .unwrap();
        service
            .store
            .assign_task_to_worker_as(draft.id, worker.id, &TaskActivityActor::operator())
            .unwrap();

        match service.transition_task_naming_blocker(
            queen_principal,
            draft.id,
            TaskState::Blocked,
            "Waits on the dropped contract.",
            Some(BlockerLink::Prerequisite(dropped.id)),
            20,
        ) {
            Err(ApplicationError::Store(TaskStoreError::TaskPrerequisite(
                swarm_domain::TaskPrerequisiteError::DraftBlocksOnlyBehindUnfinishedWork,
            ))) => {}
            other => panic!("a draft must not block behind abandoned work, got {other:?}"),
        }
        assert!(
            service
                .store
                .task_prerequisites(draft.id)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            service.store.get_task(draft.id).unwrap().state,
            TaskState::Draft
        );
        service
            .transition_task(queen_principal, draft.id, TaskState::Ready, "")
            .expect("nothing was left behind, so the draft can still be made ready");
    }

    /// ADR 0158: only Queen grants, hands on or lists command cards. A worker
    /// is refused here, before the store is asked.
    #[test]
    fn only_queen_grants_hands_on_or_lists_command_cards() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Merge it");
        service.store.set_queen_grants(true, 10).unwrap();
        let mut input = decision_input(Some(task), DecisionRequestKind::Approval, "Run it", &[""]);
        input.allowed_actions = Vec::new();
        input.requested_command = Some("gh pr merge 12 --squash".into());
        input.operator_reasons = Some(Vec::new());
        input.keep_working = true;
        let card = service.create_decision(principal, &input).unwrap();
        assert!(card.awaiting_queen);

        assert!(matches!(
            service.grant_command_as_queen(principal, card.id, "Mine."),
            Err(ApplicationError::NotAuthorized)
        ));
        assert!(matches!(
            service.hand_command_to_operator(
                principal,
                card.id,
                swarm_domain::QueenHandOffBasis::Unsure,
                "Theirs.",
                20
            ),
            Err(ApplicationError::NotAuthorized)
        ));
        assert!(matches!(
            service.queen_command_cards(principal),
            Err(ApplicationError::NotAuthorized)
        ));

        let queen = AgentPrincipal::from(&queen);
        assert_eq!(service.queen_command_cards(queen).unwrap().len(), 1);
        let granted = service
            .grant_command_as_queen(queen, card.id, "Reviewed the merge.")
            .unwrap();
        assert_eq!(granted.granted_by_queen, Some(queen.worker_id));
    }

    /// ADR 0187: Queen's grant is an Allow too, and is refused the same way
    /// when the script changed since the card was filed.
    #[test]
    fn queens_grant_is_refused_when_the_script_changed() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Release it");
        service.store.set_queen_grants(true, 10).unwrap();
        let folder = ScriptFolder::new();
        let body = "#!/bin/sh\ncargo test --workspace\n";
        let path = folder.write("check.sh", body);
        let mut input = decision_input(Some(task), DecisionRequestKind::Approval, "Run it", &[""]);
        input.allowed_actions = Vec::new();
        input.requested_command = Some(path.clone());
        input.requested_script = read_script(&path);
        input.operator_reasons = Some(Vec::new());
        input.keep_working = true;
        let card = service.create_decision(principal, &input).unwrap();
        assert!(card.awaiting_queen);

        let queen = AgentPrincipal::from(&queen);
        std::fs::write(&path, "#!/bin/sh\ngit push --force\n").unwrap();
        let Err(ApplicationError::Refused(refusal)) =
            service.grant_command_as_queen(queen, card.id, "Reviewed it.")
        else {
            panic!("Queen's grant of a changed script was not refused");
        };
        assert!(
            refusal.contains("has changed since it was filed"),
            "{refusal}"
        );
        assert_eq!(
            service
                .store
                .get_decision_request(card.id)
                .unwrap()
                .granted_by_queen,
            None
        );
        std::fs::write(&path, body).unwrap();
        let granted = service
            .grant_command_as_queen(queen, card.id, "Reviewed it.")
            .unwrap();
        assert_eq!(granted.granted_by_queen, Some(queen.worker_id));
    }

    /// ADR 0159: while Queen grants command cards, a worker's command card
    /// says which of the operator's reasons apply, so silence never decides
    /// whose it is. With the setting off, and for Queen's own card, it need
    /// not: those are the operator's either way.
    #[test]
    fn a_command_card_must_say_which_operator_reasons_apply_while_queen_grants() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Merge it");
        let mut input = decision_input(Some(task), DecisionRequestKind::Approval, "Run it", &[""]);
        input.allowed_actions = Vec::new();
        input.requested_command = Some("gh pr merge 12 --squash".into());
        input.keep_working = true;
        let silent = service.create_decision(principal, &input).unwrap();
        assert_eq!(silent.operator_reasons, None, "off: it may say nothing");

        service.store.set_queen_grants(true, 10).unwrap();
        match service.create_decision(principal, &input) {
            Err(ApplicationError::Refused(why)) => {
                assert!(why.contains("operator_only"), "{why}");
                assert!(why.contains("irreversible_delete"), "{why}");
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
        let mut reasoned = input.clone();
        reasoned.operator_reasons = Some(vec![swarm_domain::OperatorReason::Permissions]);
        assert!(
            !service
                .create_decision(principal, &reasoned)
                .unwrap()
                .awaiting_queen,
            "a named reason is the operator's"
        );
        let queens = service
            .create_decision(AgentPrincipal::from(&queen), &input)
            .unwrap();
        assert_eq!(
            queens.operator_reasons, None,
            "Queen's own card is the operator's"
        );
    }

    /// ADR 0119 with a card that is Queen's: the worker's own Active task
    /// waits on her answer, and its note says whose answer it waits on.
    #[test]
    fn a_task_blocked_on_a_card_with_queen_says_it_waits_on_queen() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Merge it");
        service.store.set_queen_grants(true, 10).unwrap();
        let mut input = decision_input(Some(task), DecisionRequestKind::Approval, "Run it", &[""]);
        input.allowed_actions = Vec::new();
        input.requested_command = Some("gh pr merge 12 --squash".into());
        input.operator_reasons = Some(Vec::new());
        service.create_decision(principal, &input).unwrap();
        let blocked = service.store.get_task(task).unwrap();
        assert_eq!(blocked.state, TaskState::Blocked);
        let history = service.store.list_task_activity(task, 50).unwrap().events;
        assert!(
            history
                .iter()
                .any(|entry| entry.note.contains("Waiting on Queen's answer")),
            "{history:?}"
        );
        let wait = blocked.wait.expect("the task records what it waits on");
        assert_eq!(wait.kind, swarm_domain::TaskWaitKind::Decision);
        assert!(
            wait.needs.starts_with("Queen answers \"Run it\""),
            "the board names who answers: {}",
            wait.needs
        );
    }

    #[test]
    fn keep_working_keeps_the_task_active_and_queen_is_never_blocked() {
        let (service, queen, worker) = setup();
        let (task, principal) = worker_active_on(&service, &queen, &worker, "Carry on meanwhile");
        let mut input = decision_input(
            Some(task),
            DecisionRequestKind::Input,
            "Which colour?",
            &["Amber", "Blue"],
        );
        input.keep_working = true;
        service.create_decision(principal, &input).unwrap();
        assert_eq!(
            service.store.get_task(task).unwrap().state,
            TaskState::Active
        );

        // Queen asking about a worker's task does not move the worker's work.
        let queen_input = decision_input(
            Some(task),
            DecisionRequestKind::Approval,
            "Queen asks",
            &["Go", "Stop"],
        );
        service
            .create_decision(AgentPrincipal::from(&queen), &queen_input)
            .unwrap();
        assert_eq!(
            service.store.get_task(task).unwrap().state,
            TaskState::Active
        );
    }

    /// ADR 0119 Decision 5, changing ADR 0076's "does not rewind Active": an
    /// Active task that cannot finish only holds its worker's slot.
    #[test]
    fn active_work_given_an_open_prerequisite_is_blocked_on_it() {
        let (service, queen, worker) = setup();
        let (task, _) = worker_active_on(&service, &queen, &worker, "SOA Phase F");
        let queen_principal = AgentPrincipal::from(&queen);
        let upstream = service
            .create_task(
                queen_principal,
                "SOA Phase E",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();

        let blocked = service
            .change_task_prerequisite(
                queen_principal,
                &swarm_domain::TaskPrerequisiteChange {
                    task_id: task,
                    prerequisite_id: upstream.id,
                    operation: swarm_domain::PrerequisiteOperation::Add,
                    reason: "F follows E".into(),
                    whole_release: false,
                },
                1,
            )
            .unwrap();

        assert_eq!(blocked.state, TaskState::Blocked);
        assert_eq!(
            blocked.wait.map(|wait| wait.kind),
            Some(swarm_domain::TaskWaitKind::Task)
        );
    }

    /// ADR 0119. "Waiting on the operator to sign in" used to be refused, so
    /// workers left waiting work Active. Named as a wait, it is a block that
    /// says who must act, and a wait named wrongly is refused with the format.
    #[test]
    fn a_worker_can_block_on_a_named_wait_and_a_wrong_one_is_taught() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "SOA Phase E",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();
        let worker_principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        service
            .transition_task(worker_principal, task.id, TaskState::Active, "")
            .unwrap();

        match service.transition_task_naming_blocker(
            worker_principal,
            task.id,
            TaskState::Blocked,
            "Waiting on: operator",
            None,
            1,
        ) {
            Err(ApplicationError::TransitionNotPermitted(reason)) => {
                assert!(reason.contains("Needs:"), "{reason}");
            }
            other => panic!("a wait with no Needs line must be refused, got {other:?}"),
        }

        let blocked = service
            .transition_task_naming_blocker(
                worker_principal,
                task.id,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: Sign in to the Entra portal and approve M2",
                None,
                1,
            )
            .unwrap();
        assert_eq!(blocked.state, TaskState::Blocked);
        assert_eq!(
            blocked.next_move_owner,
            swarm_domain::NextMoveOwner::Operator
        );
        assert_eq!(service.store.operator_waits(0).unwrap().len(), 1);
    }

    /// ⚠️ NAMING A BLOCKER IS SAFE; UNNAMING ONE IS NOT.
    ///
    /// The add path was widened so an assigned worker can record what its own
    /// work waits on. The remove path must NOT follow it: a worker that could
    /// delete its own prerequisite could walk itself out of the gate it was
    /// parked behind, which is a worse failure than the stall this fixed.
    #[test]
    fn a_worker_cannot_unname_the_blocker_it_is_parked_behind() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let waits_on = service
            .create_task(
                queen_principal,
                "The thing it waits on",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let task = service
            .create_task(
                queen_principal,
                "Waiting",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();
        service
            .store
            .add_task_prerequisite(
                task.id,
                waits_on.id,
                "Named by the worker",
                &TaskActivityActor::worker(worker.id),
                1,
            )
            .unwrap();

        let refused = service.store.remove_task_prerequisite(
            task.id,
            waits_on.id,
            "Trying to let myself out",
            &TaskActivityActor::worker(worker.id),
            2,
        );

        assert!(
            refused.is_err(),
            "a worker removing its own prerequisite must be refused, got {refused:?}"
        );
        assert!(
            service.store.task_has_live_blocker(task.id).unwrap(),
            "and the blocker must survive the attempt"
        );
    }

    /// ⚠️ ORDER IS THE SECURITY PROPERTY. Ownership is proven BEFORE any link is
    /// written, so a worker cannot annotate work that is not its own by
    /// attaching a blocker to somebody else's task on the way past.
    #[test]
    fn naming_a_blocker_on_a_task_that_is_not_yours_writes_nothing() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let waits_on = service
            .create_task(
                queen_principal,
                "The thing it waits on",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        // Never assigned to this worker.
        let other = service
            .create_task(
                queen_principal,
                "Somebody else's",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();

        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        // A RUNNING worker, so the refusal is about ownership rather than
        // liveness — otherwise this would pass for the wrong reason.
        let refused = service.transition_task_naming_blocker(
            AgentPrincipal {
                worker_id: worker.id,
                role: WorkerRole::Worker,
                active_session_id: Some(session),
            },
            other.id,
            TaskState::Blocked,
            "Not mine",
            Some(BlockerLink::Prerequisite(waits_on.id)),
            1,
        );

        assert!(
            matches!(refused, Err(ApplicationError::NotAuthorized)),
            "a worker must not touch a task it does not hold, got {refused:?}"
        );
        assert!(
            !service.store.task_has_live_blocker(other.id).unwrap(),
            "and the refusal must leave NOTHING written behind"
        );
    }

    /// ⚠️ THE DEADLOCK THIS NEARLY SHIPPED WITH, and the reason it is a test.
    /// A prerequisite could only be added to work that was ALREADY blocked,
    /// while blocking now requires the prerequisite first — so neither could
    /// happen. In production the only symptom would have been a refusal that
    /// reads perfectly reasonably on its own.
    #[test]
    fn a_prerequisite_can_be_named_before_the_work_is_parked() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "Waits",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let blocker = service
            .create_task(
                queen_principal,
                "Waited on",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();

        // Named while the work is Ready — impossible before this change.
        service
            .store()
            .add_task_prerequisite(
                task.id,
                blocker.id,
                "Cannot start until the other lands",
                &TaskActivityActor::worker(queen.id),
                9,
            )
            .unwrap();

        let parked = service
            .transition_task(
                queen_principal,
                task.id,
                TaskState::Blocked,
                "Waiting on the other task",
            )
            .unwrap();

        assert_eq!(parked.state, TaskState::Blocked);
    }

    #[test]
    fn queen_must_wake_the_assigned_worker_before_starting_or_resuming_work() {
        let (service, queen, worker) = setup();
        let queen_principal = AgentPrincipal::from(&queen);
        let task = service
            .create_task(
                queen_principal,
                "Wake before work",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Ready, "")
            .unwrap();
        service
            .assign_task(queen_principal, task.id, worker.id)
            .unwrap();

        assert!(matches!(
            service.transition_task(queen_principal, task.id, TaskState::Active, "Starting"),
            Err(ApplicationError::WorkerNotRunning)
        ));
        assert_eq!(
            service.store().get_task(task.id).unwrap().state,
            TaskState::Ready
        );

        let session_id = WorkerSessionId::new();
        service
            .store()
            .bind_worker_session(worker.id, session_id)
            .unwrap();
        let active = service
            .transition_task(queen_principal, task.id, TaskState::Active, "Worker loaded")
            .unwrap();
        assert_eq!(active.state, TaskState::Active);

        // Blocked now has to name what it waits for, so this setup names one.
        // The rule exists because 25 tasks were parked in one evening naming
        // nothing, and this test blocked a task as a step on the way to
        // something else — exactly the habit the rule is there to stop.
        let blocker = service
            .store()
            .create_task("The thing it waits on", "/workspace")
            .unwrap();
        service
            .store()
            .add_task_prerequisite(
                task.id,
                blocker.id,
                "Waits on the other task",
                &TaskActivityActor::worker(queen.id),
                9,
            )
            .unwrap();
        service
            .transition_task(queen_principal, task.id, TaskState::Blocked, "Waiting")
            .unwrap();
        service.store().release_worker_session(session_id).unwrap();
        assert!(matches!(
            service.transition_task(queen_principal, task.id, TaskState::Active, "Resume"),
            Err(ApplicationError::WorkerNotRunning)
        ));
        assert_eq!(
            service.store().get_task(task.id).unwrap().state,
            TaskState::Blocked
        );
    }

    /// A decision request with the fields this test does not vary.
    fn decision_input(
        task_id: Option<TaskId>,
        kind: DecisionRequestKind,
        title: &str,
        actions: &[&str],
    ) -> DecisionRequestInput {
        DecisionRequestInput {
            task_id,
            kind,
            urgency: DecisionUrgency::Normal,
            title: title.into(),
            summary: "Whether to proceed, and what it costs if we do not.".into(),
            reason: "Two valid implementations remain".into(),
            risk: String::new(),
            evidence: "Both prototypes pass".into(),
            suggested_action: actions[0].into(),
            allowed_actions: actions.iter().map(|action| (*action).to_string()).collect(),
            operator_actions: Vec::new(),
            questions: Vec::new(),
            deadline: None,
            requested_command: None,
            requested_script: None,
            operator_reasons: None,
            undo_of: None,
            keep_working: false,
        }
    }

    /// ADR 0129: a grant whose script changed since the request was filed is
    /// not spent and does not run; the unchanged script runs it, once.
    #[test]
    fn a_grant_runs_only_while_its_script_still_hashes_as_approved() {
        let (service, queen, _worker) = setup();
        service
            .store
            .bind_worker_session(queen.id, swarm_domain::WorkerSessionId::new())
            .unwrap();
        let principal = AgentPrincipal::from(&queen);
        let task = service
            .store
            .create_task("Run one script", "/workspace/petal")
            .unwrap();
        let folder = ScriptFolder::new();
        let script = folder.write("release.sh", "#!/bin/sh\nexec ./deploy --slot \"$1\"\n");
        let approved = script_sha256(&script).unwrap();
        let mut input = decision_input(
            Some(task.id),
            DecisionRequestKind::Approval,
            "Run the release script",
            &["unused"],
        );
        input.suggested_action = String::new();
        input.allowed_actions = Vec::new();
        input.requested_command = Some("/srv/app/release.sh --slot staging".into());
        input.requested_script = read_script(&script);
        let decision = service.create_decision(principal, &input).unwrap();
        service
            .resolve_operator_decision(decision.id, &decision.allowed_actions[0], "", "test")
            .unwrap();
        let command = "/srv/app/release.sh --slot staging";

        let changed = |_: &str| Some("cd".repeat(32));
        assert_eq!(
            service
                .use_command_grant(queen.id, command, None, changed)
                .unwrap(),
            None
        );
        let unreadable = |_: &str| None;
        assert_eq!(
            service
                .use_command_grant(queen.id, command, None, unreadable)
                .unwrap(),
            None
        );
        let asked = std::cell::RefCell::new(None);
        let unchanged = |path: &str| {
            asked.replace(Some(path.to_owned()));
            Some(approved.clone())
        };
        assert_eq!(
            service
                .use_command_grant(queen.id, command, None, unchanged)
                .unwrap(),
            Some(swarm_persistence::CommandGrantSource::Card(decision.id)),
            "a refused check left the grant live"
        );
        assert_eq!(asked.into_inner().as_deref(), Some(script.as_str()));
        assert_eq!(
            service
                .use_command_grant(queen.id, command, None, |_| Some(approved.clone()))
                .unwrap(),
            None,
            "and it runs once"
        );
    }

    /// A folder of real scripts for a test, removed when the test ends.
    struct ScriptFolder(std::path::PathBuf);

    impl ScriptFolder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("swarm-app-script-{}", uuid::Uuid::now_v7()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, body: &str) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, body).unwrap();
            path.to_str().unwrap().to_owned()
        }
    }

    impl Drop for ScriptFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// ADR 0187: an Allow, the operator's or Queen's, is refused when the
    /// script changed or vanished since the card was filed, and nothing is
    /// granted; the unchanged script is allowed. The card keeps the text read
    /// with the hash.
    #[test]
    fn an_allow_is_refused_when_the_script_changed_since_the_card_was_filed() {
        let (service, queen, _worker) = setup();
        service
            .store
            .bind_worker_session(queen.id, swarm_domain::WorkerSessionId::new())
            .unwrap();
        let principal = AgentPrincipal::from(&queen);
        let task = service
            .store
            .create_task("Run one script", "/workspace/petal")
            .unwrap();
        let folder = ScriptFolder::new();
        let body = "#!/bin/sh\nexec ./deploy\n";
        let card = |name: &str| {
            let path = folder.write(name, body);
            let mut input = decision_input(
                Some(task.id),
                DecisionRequestKind::Approval,
                "Run the release script",
                &["unused"],
            );
            input.suggested_action = String::new();
            input.allowed_actions = Vec::new();
            input.requested_command = Some(format!("{path} --slot staging"));
            input.requested_script = read_script(&path);
            (path, service.create_decision(principal, &input).unwrap())
        };

        let (changed_path, changed) = card("changed.sh");
        assert_eq!(
            service
                .command_card_script(changed.id)
                .unwrap()
                .unwrap()
                .text
                .as_deref(),
            Some(body),
            "the card keeps the text read with the hash"
        );
        std::fs::write(&changed_path, "#!/bin/sh\nrm -rf ./deploy\n").unwrap();
        let Err(ApplicationError::Refused(refusal)) = service.resolve_operator_decision(
            changed.id,
            swarm_persistence::GRANT_COMMAND_ACTION,
            "",
            "test",
        ) else {
            panic!("an Allow of a changed script was not refused");
        };
        assert!(
            refusal.contains("has changed since it was filed"),
            "{refusal}"
        );
        assert!(
            refusal.contains(&changed.requested_script.clone().unwrap().sha256),
            "{refusal}"
        );
        assert!(
            service
                .store
                .get_decision_request(changed.id)
                .unwrap()
                .resolved_at
                .is_none(),
            "nothing was answered, so the operator can still Deny"
        );

        let (gone_path, gone) = card("gone.sh");
        std::fs::remove_file(&gone_path).unwrap();
        let Err(ApplicationError::Refused(refusal)) = service.resolve_operator_decision(
            gone.id,
            swarm_persistence::GRANT_COMMAND_ACTION,
            "",
            "test",
        ) else {
            panic!("an Allow of a vanished script was not refused");
        };
        assert!(refusal.contains("cannot read the script"), "{refusal}");

        let (_, kept) = card("kept.sh");
        service
            .resolve_operator_decision(kept.id, swarm_persistence::GRANT_COMMAND_ACTION, "", "test")
            .unwrap();
        assert!(
            service
                .store
                .get_decision_request(kept.id)
                .unwrap()
                .resolved_at
                .is_some(),
            "the unchanged script is allowed"
        );
    }

    /// ADR 0129: Claude drops `cd <dir> &&` from a command when its shell is
    /// already in `<dir>`, so the granted `cd /srv/app && ./release` reaches the
    /// check as `./release`. It matches only when the shell is in that very
    /// directory, and still only once.
    #[test]
    fn a_grant_matches_the_command_claude_checks_after_dropping_a_cd_into_its_folder() {
        let (service, queen, _worker) = setup();
        service
            .store
            .bind_worker_session(queen.id, swarm_domain::WorkerSessionId::new())
            .unwrap();
        let task = service
            .store
            .create_task("Run one release", "/workspace/petal")
            .unwrap();
        let mut input = decision_input(
            Some(task.id),
            DecisionRequestKind::Approval,
            "Run the release",
            &["unused"],
        );
        input.suggested_action = String::new();
        input.allowed_actions = Vec::new();
        input.requested_command = Some("cd /srv/app && ./release --slot staging".into());
        let decision = service
            .create_decision(AgentPrincipal::from(&queen), &input)
            .unwrap();
        service
            .resolve_operator_decision(decision.id, &decision.allowed_actions[0], "", "test")
            .unwrap();
        let checked = "./release --slot staging";
        let unhashed = |_: &str| None;

        for elsewhere in [None, Some("/srv/other"), Some("/srv/app/"), Some("srv/app")] {
            assert_eq!(
                service
                    .use_command_grant(queen.id, checked, elsewhere, unhashed)
                    .unwrap(),
                None,
                "not run from {elsewhere:?}"
            );
        }
        assert_eq!(
            service
                .use_command_grant(queen.id, checked, Some("/srv/app"), unhashed)
                .unwrap(),
            Some(swarm_persistence::CommandGrantSource::Card(decision.id))
        );
        assert_eq!(
            service
                .use_command_grant(
                    queen.id,
                    "cd /srv/app && ./release --slot staging",
                    None,
                    unhashed
                )
                .unwrap(),
            None,
            "and once, whichever form spends it"
        );
    }

    /// ADR 0130: Swarm files a refused command bound to the folder it was
    /// refused in, so the grant runs it there again, with or without the
    /// `cd`, and nowhere else.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn a_refused_command_is_granted_only_in_the_folder_it_was_refused_in() {
        let (service, _queen, worker) = setup();
        let session = swarm_domain::WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let principal = AgentPrincipal {
            worker_id: worker.id,
            role: worker.role,
            active_session_id: Some(session),
        };
        let task = service
            .store
            .create_task("Release the app", "/workspace/petal")
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .assign_task_to_worker(task.id, worker.id)
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        let refused = "./release --slot staging";
        let report = |cwd: Option<&str>, reason: &str| {
            service
                .report_refused_command(principal, refused, cwd, reason)
                .unwrap()
        };
        assert_eq!(
            report(Some("/srv/app"), "[Production Deploy]"),
            RefusalOutcome::NotAsked(NotAskedBecause::NoApproval)
        );

        let approval = service
            .create_decision(
                principal,
                &decision_input(
                    Some(task.id),
                    DecisionRequestKind::Approval,
                    "Release it?",
                    &["Release it"],
                ),
            )
            .unwrap();
        service
            .resolve_operator_decision(approval.id, "Release it", "", "test")
            .unwrap();
        assert_eq!(
            report(None, "[Production Deploy]"),
            RefusalOutcome::NotAsked(NotAskedBecause::Unreadable),
            "a folder Claude did not give is never guessed"
        );
        let RefusalOutcome::Asked {
            decision_id,
            command,
            approval_action,
            new: true,
        } = report(Some("/srv/app"), "[Production\u{7} Deploy]")
        else {
            panic!("an approval on the task lets Swarm ask");
        };
        assert_eq!(command, "cd /srv/app && ./release --slot staging");
        assert_eq!(approval_action, "Release it");
        let filed = service.store.get_decision_request(decision_id).unwrap();
        assert_eq!(
            filed.command_refusal.map(|refusal| refusal.reason),
            Some("[Production Deploy]".to_owned()),
            "the reason is kept without its control characters"
        );
        assert!(
            filed.summary.contains("\"Release it\""),
            "{}",
            filed.summary
        );

        service
            .resolve_operator_decision(decision_id, &filed.allowed_actions[0], "", "test")
            .unwrap();
        let unhashed = |_: &str| None;
        assert_eq!(
            service
                .use_command_grant(worker.id, refused, Some("/srv/other"), unhashed)
                .unwrap(),
            None,
            "not in another folder"
        );
        assert_eq!(
            service
                .use_command_grant(worker.id, refused, Some("/srv/app"), unhashed)
                .unwrap(),
            Some(swarm_persistence::CommandGrantSource::Card(decision_id)),
            "the command Claude checks after dropping the cd is the one granted"
        );

        // A command that already changes into an absolute folder runs the
        // same from anywhere, so it is filed as Claude checked it.
        let RefusalOutcome::Asked { command, .. } = service
            .report_refused_command(
                principal,
                "cd /srv/app && ./release --slot production",
                Some("/workspace/petal"),
                "[Production Deploy]",
            )
            .unwrap()
        else {
            panic!("an approval on the task lets Swarm ask");
        };
        assert_eq!(command, "cd /srv/app && ./release --slot production");
    }

    /// ADR 0130: only a `cd` into an absolute folder, written exactly as a
    /// grant form, makes a command independent of the shell's folder.
    #[test]
    fn a_command_that_changes_into_an_absolute_folder_needs_no_other() {
        for command in [
            "cd /srv/app && ./release",
            "cd /srv/app && ./release && echo released",
            "cd '/srv/my app' && ./release",
            "cd \"/srv/my app\" && ./release",
        ] {
            assert!(changes_into_an_absolute_folder(command), "{command}");
        }
        for command in [
            "./release",
            "cd srv/app && ./release",
            "cd ../app && ./release",
            "cd /srv/app; ./release",
            "cd /srv/app&&./release",
            "cd '/srv/my app && ./release",
            "cd /srv/$HOME && ./release",
            "cd \"/srv/$HOME\" && ./release",
            "cd && ./release",
        ] {
            assert!(!changes_into_an_absolute_folder(command), "{command}");
        }
    }

    #[test]
    fn only_a_cd_into_the_shell_folder_itself_is_an_equivalent_form() {
        assert_eq!(granted_forms("x", None), vec!["x"]);
        assert_eq!(
            granted_forms("x", Some("srv/app")),
            vec!["x"],
            "never a relative folder"
        );
        assert_eq!(
            granted_forms("x", Some("/srv/my app")),
            vec!["x", "cd '/srv/my app' && x", "cd \"/srv/my app\" && x"],
            "a folder the shell would split is only ever quoted"
        );
        assert_eq!(
            granted_forms("x", Some("/srv/$HOME")),
            vec!["x", "cd '/srv/$HOME' && x"],
            "and never in double quotes when they would expand it"
        );
        assert_eq!(
            granted_forms("x", Some("/srv/it's")),
            vec!["x", "cd \"/srv/it's\" && x"]
        );
    }

    #[test]
    fn decision_overlaps_are_read_only_queen_candidates_and_clear_after_resolution() {
        let (service, queen, worker) = setup();
        let principal = AgentPrincipal::from(&queen);
        let task = service
            .store
            .create_task("Same gate", "/workspace/petal")
            .unwrap();
        let first = service
            .create_decision(
                principal,
                &decision_input(
                    Some(task.id),
                    DecisionRequestKind::Help,
                    "Operator execution",
                    &["I will do it"],
                ),
            )
            .unwrap();
        let mut command = decision_input(
            Some(task.id),
            DecisionRequestKind::Approval,
            "Worker permission",
            &["Hold"],
        );
        command.requested_command = Some("fictional-command --fixture".into());
        command.suggested_action = String::new();
        command.allowed_actions = Vec::new();
        let second = service.create_decision(principal, &command).unwrap();
        let before = service.store.list_decision_requests().unwrap();
        assert!(matches!(
            service.queen_pending_decision_overlaps(AgentPrincipal::from(&worker)),
            Err(ApplicationError::NotAuthorized)
        ));
        let snapshot = service.queen_pending_decision_overlaps(principal).unwrap();
        assert!(!snapshot.truncated);
        assert_eq!(snapshot.groups.len(), 1);
        assert_eq!(snapshot.groups[0].task_id, task.id);
        assert_eq!(snapshot.groups[0].pending_count, 2);
        assert!(snapshot.groups[0].decision_ids.contains(&first.id));
        assert!(snapshot.groups[0].decision_ids.contains(&second.id));
        assert_eq!(service.store.list_decision_requests().unwrap(), before);
        service
            .resolve_operator_decision(first.id, "I will do it", "", "test")
            .unwrap();
        assert!(
            service
                .queen_pending_decision_overlaps(principal)
                .unwrap()
                .groups
                .is_empty()
        );
        assert_eq!(
            service.store.get_decision_request(second.id).unwrap(),
            second
        );
    }

    #[test]
    fn decision_overlap_output_has_explicit_group_and_request_bounds() {
        let (service, queen, _) = setup();
        let principal = AgentPrincipal::from(&queen);
        for index in 0..33 {
            let task = service
                .store
                .create_task(&format!("Gate {index}"), "/workspace/petal")
                .unwrap();
            for kind in [DecisionRequestKind::Help, DecisionRequestKind::Approval] {
                service
                    .create_decision(
                        principal,
                        &decision_input(Some(task.id), kind, "Check scope", &["Hold"]),
                    )
                    .unwrap();
            }
        }
        let snapshot = service.queen_pending_decision_overlaps(principal).unwrap();
        assert!(snapshot.truncated);
        assert_eq!(snapshot.groups.len(), 32);
        let task = snapshot.groups[0].task_id;
        for index in 0..20 {
            service
                .create_decision(
                    principal,
                    &decision_input(
                        Some(task),
                        DecisionRequestKind::Help,
                        &format!("Another scope {index}"),
                        &["Hold"],
                    ),
                )
                .unwrap();
        }
        let snapshot = service.queen_pending_decision_overlaps(principal).unwrap();
        assert!(snapshot.truncated);
        let group = snapshot
            .groups
            .iter()
            .find(|group| group.task_id == task)
            .unwrap();
        assert_eq!(group.pending_count, 22);
        assert_eq!(group.decision_ids.len(), 16);
    }

    #[test]
    fn withdrawal_rejects_stale_sessions_and_allows_current_requester() {
        let (service, _queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        let request = service
            .create_decision(
                principal,
                &decision_input(
                    None,
                    DecisionRequestKind::Help,
                    "No longer blocked",
                    &["Wait"],
                ),
            )
            .unwrap();
        let stale = AgentPrincipal {
            active_session_id: Some(WorkerSessionId::new()),
            ..principal
        };
        assert!(matches!(
            service.withdraw_agent_decision(stale, request.id, "Recovered"),
            Err(ApplicationError::WorkerNotRunning)
        ));
        assert_eq!(
            service
                .withdraw_agent_decision(principal, request.id, "Recovered")
                .unwrap()
                .state,
            swarm_domain::DecisionRequestState::Withdrawn
        );
    }

    #[test]
    fn unrelated_pending_decisions_cannot_hide_a_workers_resolved_ruling() {
        let (service, queen, worker) = setup();
        let principal = AgentPrincipal::from(&worker);
        let own = service
            .create_decision(
                principal,
                &decision_input(None, DecisionRequestKind::Input, "My question", &["wait"]),
            )
            .unwrap();
        service
            .resolve_operator_decision(own.id, "wait", "", "test")
            .unwrap();
        for _ in 0..swarm_persistence::MAX_DECISION_RESULTS {
            service
                .create_decision(
                    AgentPrincipal::from(&queen),
                    &decision_input(None, DecisionRequestKind::Input, "Other work", &["wait"]),
                )
                .unwrap();
        }
        // Queen's index pages settled history apart from the pending inbox, so
        // a full inbox does not push the ruling out of it either (ADR 0145).
        let hive = service
            .decision_index_page(AgentPrincipal::from(&queen), 0, 20)
            .unwrap();
        let pending = usize::try_from(swarm_persistence::MAX_DECISION_RESULTS).unwrap();
        assert_eq!(hive.pending.len(), pending);
        assert!(hive.pending.iter().all(|d| d.id != own.id));
        assert_eq!(hive.settled[0].id, own.id);
        let visible = service.decision_index_page(principal, 0, 20).unwrap();
        assert!(visible.pending.is_empty());
        assert_eq!(visible.settled.len(), 1);
        assert_eq!(visible.settled[0].id, own.id);
        assert_eq!(visible.settled_total, 1);
    }

    #[test]
    fn decision_visibility_and_task_correlation_follow_agent_authority() {
        let (service, queen, worker) = setup();
        let session_id = WorkerSessionId::new();
        service
            .store()
            .bind_worker_session(worker.id, session_id)
            .unwrap();
        let running_worker = service.store().get_worker_profile(worker.id).unwrap();
        let worker_principal = AgentPrincipal::from(&running_worker);
        let queen_principal = AgentPrincipal::from(&queen);
        let assigned = service
            .create_task(
                queen_principal,
                "Assigned",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        let foreign = service
            .create_task(
                queen_principal,
                "Foreign",
                "",
                TaskPriority::Normal,
                "/workspace/other",
            )
            .unwrap();
        service
            .assign_task(queen_principal, assigned.id, worker.id)
            .unwrap();

        let worker_request = service
            .create_decision(
                worker_principal,
                &decision_input(
                    Some(assigned.id),
                    DecisionRequestKind::Input,
                    "Choose the safer path",
                    &["durable", "minimal"],
                ),
            )
            .unwrap();
        service
            .create_decision(
                queen_principal,
                &decision_input(
                    None,
                    DecisionRequestKind::Approval,
                    "Approve release",
                    &["ship", "hold"],
                ),
            )
            .unwrap();

        let worker_index = service
            .decision_index_page(worker_principal, 0, 20)
            .unwrap();
        assert_eq!(worker_index.pending, [worker_request]);
        assert!(worker_index.settled.is_empty());
        assert_eq!(
            service
                .decision_index_page(queen_principal, 0, 20)
                .unwrap()
                .pending
                .len(),
            2
        );
        assert!(matches!(
            service.create_decision(
                worker_principal,
                &DecisionRequestInput {
                    task_id: Some(foreign.id),
                    kind: DecisionRequestKind::Help,
                    urgency: DecisionUrgency::Normal,
                    title: "Foreign work".into(),
                    summary: "Whether to proceed, and what it costs if we do not.".into(),
                    reason: "Should remain private".into(),
                    risk: String::new(),
                    evidence: String::new(),
                    suggested_action: "Do not allow".into(),
                    allowed_actions: vec!["acknowledge".into()],
                    operator_actions: Vec::new(),
                    questions: Vec::new(),
                    deadline: None,
                    requested_command: None,
                    requested_script: None,
                    operator_reasons: None,
                    undo_of: None,
                    keep_working: false,
                },
            ),
            Err(ApplicationError::NotAuthorized)
        ));
    }

    /// A worker has no channel to Queen: her inbox is written by detectors and
    /// nothing else, so a worker wanting work routed had to interrupt the
    /// operator instead. It can file a draft, but nothing said one was waiting.
    ///
    /// Deliberately not a messaging system. The worker states a fact once, to
    /// the one who routes, and cannot reply or address another worker — there
    /// is nothing here for two workers to argue over.
    #[test]
    fn filing_work_a_worker_cannot_route_tells_queen() {
        let (service, queen, worker) = setup();
        let session_id = WorkerSessionId::new();
        service
            .store()
            .bind_worker_session(worker.id, session_id)
            .unwrap();
        let running_worker = service.store().get_worker_profile(worker.id).unwrap();

        let filed = service
            .create_task(
                AgentPrincipal::from(&running_worker),
                "Cross-repository follow-up the worker found",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();

        let waiting = service.store().current_coordinator_attention(0).unwrap();
        let notice = waiting
            .iter()
            .find(|item| item.kind == "worker_filed_draft_attention")
            .expect("Queen is told a worker filed work it cannot route");
        assert_eq!(notice.task_id, Some(filed.id));
        assert_eq!(notice.worker_id, worker.id);

        // Once Queen routes it, the notice has done its job and stops asking.
        service
            .store()
            .transition_task(filed.id, TaskState::Ready)
            .unwrap();
        service
            .assign_task(AgentPrincipal::from(&queen), filed.id, worker.id)
            .unwrap();
        assert!(
            service
                .store()
                .current_coordinator_attention(0)
                .unwrap()
                .iter()
                .all(|item| item.kind != "worker_filed_draft_attention"),
            "a routed draft is no longer waiting on Queen"
        );
    }

    /// Queen filing her own draft needs no notice to herself.
    #[test]
    fn queen_filing_her_own_draft_tells_no_one() {
        let (service, queen, worker) = setup();
        // THE SESSION IS THE WHOLE TEST. The rule reads
        // `role != Queen && let Some(session_id) = active_session_id`, and
        // setup() leaves Queen with no session — so this short-circuited on the
        // SESSION and never reached the role check. Deleting the Queen
        // exemption entirely left this test green, which is the definition of a
        // test that cannot fail. With a session bound it goes red, so the check
        // is real and was merely out of reach.
        //
        // Found 2026-09-02 by the stratified sweep in 01a0635f, not by anyone
        // depending on it — the first instance of this class caught on purpose
        // rather than as collateral inside another fix.
        let queen_session = WorkerSessionId::new();
        service
            .store()
            .bind_worker_session(queen.id, queen_session)
            .unwrap();
        let queen = service.store().get_worker_profile(queen.id).unwrap();
        service
            .create_task(
                AgentPrincipal::from(&queen),
                "Queen's own note",
                "",
                TaskPriority::Normal,
                &worker.workspace,
            )
            .unwrap();
        assert!(
            service
                .store()
                .current_coordinator_attention(0)
                .unwrap()
                .iter()
                .all(|item| item.kind != "worker_filed_draft_attention")
        );
    }

    /// Queen's job is to accept or reject finished work. The outcome
    /// notification carries only an excerpt of a handoff — it has to — and
    /// until this existed the excerpt pointed at task history nothing could
    /// read. She was asked to judge work on evidence she could not see.
    #[test]
    fn queen_can_read_the_whole_handoff_the_excerpt_pointed_at() {
        let (service, queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let task = service
            .store
            .create_task_with_details("Fix the gate", "", TaskPriority::Normal, "/workspace/petal")
            .unwrap();
        service.store.assign_task(task.id, session).unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Active)
            .unwrap();

        // The kind of report that does not survive an excerpt.
        let handoff = format!(
            "TWO INCIDENTS WERE MERGED INTO ONE TICKET. {}",
            "detail ".repeat(500)
        );
        service
            .transition_task(
                AgentPrincipal {
                    worker_id: worker.id,
                    role: WorkerRole::Worker,
                    active_session_id: Some(session),
                },
                task.id,
                TaskState::Review,
                &handoff,
            )
            .unwrap();

        let page = service
            .read_task_history(AgentPrincipal::from(&queen), task.id, 50)
            .unwrap();

        let notes = page
            .events
            .iter()
            .map(|event| event.note.as_str())
            .collect::<Vec<_>>();
        assert!(
            notes.iter().any(|note| *note == handoff),
            "the complete handoff must be readable, not an excerpt of it"
        );
    }

    #[test]
    fn worker_history_survives_completion_and_session_replacement() {
        let (service, _queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let task = service
            .store
            .create_task_with_details(
                "Finished evidence",
                "",
                TaskPriority::Normal,
                "/workspace/petal",
            )
            .unwrap();
        service.store.assign_task(task.id, session).unwrap();
        for state in [
            TaskState::Ready,
            TaskState::Active,
            TaskState::Review,
            TaskState::Completed,
        ] {
            service.store.transition_task(task.id, state).unwrap();
        }
        let replacement = WorkerSessionId::new();
        service.store.release_worker_session(session).unwrap();
        service
            .store
            .bind_worker_session(worker.id, replacement)
            .unwrap();
        let principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(replacement),
        };
        assert!(
            !service
                .list_visible_tasks(principal)
                .unwrap()
                .iter()
                .any(|item| item.id == task.id)
        );
        let history = service.read_task_history(principal, task.id, 50).unwrap();
        assert!(!history.events.is_empty());
        service.read_task_evidence(principal, task.id).unwrap();
        service.read_task_messages(principal, task.id).unwrap();
        service
            .read_returned_review_request(principal, task.id)
            .unwrap();
    }

    /// Reading durable history does not grant a worker unrelated task access.
    #[test]
    fn a_worker_cannot_read_the_history_of_a_task_that_is_not_its_own() {
        let (service, _queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let other = service
            .store
            .create_task_with_details("Not yours", "", TaskPriority::Normal, "/workspace/other")
            .unwrap();

        let denied = service.read_task_history(
            AgentPrincipal {
                worker_id: worker.id,
                role: WorkerRole::Worker,
                active_session_id: Some(session),
            },
            other.id,
            50,
        );

        assert!(matches!(denied, Err(ApplicationError::NotAuthorized)));
    }

    /// WHO CAN TAKE WORK OUT OF BLOCKED, established by trying it.
    ///
    /// Recorded because the board says otherwise. The escalation task asserts
    /// "Queen remains the only actor that moves a task out of Blocked... that
    /// property is already built and tested", and the operator asked for the
    /// arbitrator design to be preserved. Neither the lifecycle nor the role
    /// gate enforces it: `Blocked -> Active` is a legal transition and a worker
    /// is permitted to reach Active for its own assignment.
    ///
    /// This test does not argue for changing that -- a worker resuming its own
    /// work when its blocker clears is defensible, and narrowing it would be a
    /// behaviour change nobody asked for. It exists so the next person who
    /// relies on the stronger claim finds out here rather than from a worker
    /// that resumed itself.
    #[test]
    fn a_worker_can_move_its_own_blocked_task_back_to_active() {
        let (service, _queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let task = service
            .store
            .create_task_with_details("Mine", "", TaskPriority::Normal, "/workspace/worker")
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        service
            .store
            .transition_task_with_note(task.id, TaskState::Blocked, "Blocked on Queen deciding")
            .unwrap();

        let principal = AgentPrincipal {
            worker_id: worker.id,
            role: WorkerRole::Worker,
            active_session_id: Some(session),
        };
        let resumed = service.transition_task(principal, task.id, TaskState::Active, "Resuming");

        assert!(
            resumed.is_ok(),
            "a worker CAN unblock its own task today; the arbitrator property is \
             weaker than the board records it as"
        );
        assert_eq!(
            service.store.get_task(task.id).unwrap().state,
            TaskState::Active
        );
    }

    /// The dead end Queen hit: a worker records that a task had nothing to
    /// deploy, the store waits for an approval, and nothing above the store
    /// could ever give one. Three finished tasks sat in review with no legal
    /// path to completed.
    #[test]
    fn queen_can_approve_work_that_had_nothing_to_deploy() {
        let (service, queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let task = service
            .store
            .create_task_with_details(
                "Correct a standard",
                "",
                TaskPriority::Normal,
                "/workspace/petal",
            )
            .unwrap();
        service.store.assign_task(task.id, session).unwrap();
        service
            .store
            // Reported before claiming, which is the documented path since
            // 2026-09-04: a no-deployment claim needs a commit report to stand
            // on, and an empty list is how "nothing was built" is said. This
            // test is about who may APPROVE a claim, so it takes that route
            // rather than exercising a shape the tools no longer permit.
            .record_task_commits(
                task.id,
                "/workspace/petal",
                CommitRepositoryState::Read,
                &[],
                900,
            )
            .unwrap();
        service
            .store
            .claim_completion_exemption(
                task.id,
                "Documentation only; nothing ships.",
                Some(worker.id),
                1_000,
            )
            .unwrap();

        service
            .approve_completion_exemption(
                AgentPrincipal::from(&queen),
                task.id,
                "Read the handoff.",
            )
            .unwrap();

        // The gate is satisfied, so the work can finally be recorded as done.
        service
            .store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Active)
            .unwrap();
        service
            .store
            .transition_task(task.id, TaskState::Review)
            .unwrap();
        service
            .transition_task(
                AgentPrincipal::from(&queen),
                task.id,
                TaskState::Completed,
                "Approved: nothing to deploy.",
            )
            .unwrap();
    }

    /// The second pair of eyes is the whole point. A worker approving its own
    /// claim would make the gate a formality.
    /// A refusal names the rule AND the route, because the rule alone is not
    /// actionable.
    ///
    /// Queen lost hours on 2026-09-01 to a belief about the lifecycle that was
    /// simply false, and her brief already carried the correct procedure — so
    /// more standing instruction was the one fix with a proven failure record.
    /// This is the same lesson `MalformedIdentifier` records: a refusal that says
    /// nothing true sends the reader to check the wrong thing.
    #[test]
    fn a_refused_transition_says_which_rule_and_what_to_do_instead() {
        let ready = worker_transition_refusal(TaskState::Ready);
        assert!(
            ready.contains("handed out to be done again"),
            "it must say WHY, not just that it is refused: {ready}"
        );
        assert!(
            ready.contains("Only Active work goes back to Ready"),
            "and which move to Ready is the worker's own: {ready}"
        );
        assert!(
            ready.contains("swarm_message_queen") && ready.contains("Blocked"),
            "and it must name the routes that ARE the worker's: {ready}"
        );

        let completed = worker_transition_refusal(TaskState::Completed);
        assert!(completed.contains("deterministic coordinator"));
        assert!(completed.contains("without another Queen approval"));
        assert!(
            completed.contains("OTHER than the author"),
            "the completion rule is about a second pair of eyes, not about trust: {completed}"
        );
        assert!(
            completed.contains("Review"),
            "and Review is the move that IS available: {completed}"
        );

        // The permitted ones must not read as refusals if they are ever shown.
        for target in [TaskState::Active, TaskState::Blocked, TaskState::Review] {
            assert!(
                worker_transition_refusal(target).contains("may report"),
                "a permitted move must never imply otherwise"
            );
        }
    }

    #[test]
    fn a_worker_cannot_approve_its_own_no_deployment_claim() {
        let (service, _queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let task = service
            .store
            .create_task_with_details("Spike", "", TaskPriority::Normal, "/workspace/petal")
            .unwrap();
        service.store.assign_task(task.id, session).unwrap();
        service
            .store
            // Same precondition as above; this test is about a worker being
            // refused its own approval, not about how the claim was made.
            .record_task_commits(
                task.id,
                "/workspace/petal",
                CommitRepositoryState::Read,
                &[],
                900,
            )
            .unwrap();
        service
            .store
            .claim_completion_exemption(task.id, "Investigation only.", Some(worker.id), 1_000)
            .unwrap();

        let denied = service.approve_completion_exemption(
            AgentPrincipal {
                worker_id: worker.id,
                role: WorkerRole::Worker,
                active_session_id: Some(session),
            },
            task.id,
            "Read the handoff.",
        );

        assert!(matches!(denied, Err(ApplicationError::NotAuthorized)));
    }

    /// The operator ruled "retire all four" and Queen had no way to carry it
    /// out, so four tasks went to Blocked with notes saying they were retired.
    /// Blocked means work waiting on something, so the board was lying and the
    /// next reader would try to unblock them.
    #[test]
    fn queen_can_retire_work_that_should_not_exist_and_the_reason_survives() {
        let (service, queen, _worker) = setup();
        let task = service
            .store
            .create_task_with_details(
                "Measures the legacy swarm",
                "",
                TaskPriority::Normal,
                "/workspace/petal",
            )
            .unwrap();

        service
            .retire_task(
                AgentPrincipal::from(&queen),
                task.id,
                "No work: the system it measures is gone.",
            )
            .unwrap();

        // Off the live board.
        assert!(
            !service
                .list_tasks()
                .unwrap()
                .iter()
                .any(|open| open.id == task.id)
        );

        // And the reason is what a later reader finds, not a bare "removed".
        let history = service.store.list_task_activity(task.id, 50).unwrap();
        assert!(
            history
                .events
                .iter()
                .any(|event| event.note.contains("the system it measures is gone")),
            "the reason for retiring must survive on the task"
        );
    }

    /// Retiring is a routing judgement. A worker deciding its own work should
    /// not exist is exactly the call Queen is there to make.
    #[test]
    fn a_worker_cannot_retire_a_task() {
        let (service, _queen, worker) = setup();
        let session = WorkerSessionId::new();
        service
            .store
            .bind_worker_session(worker.id, session)
            .unwrap();
        let task = service
            .store
            .create_task_with_details("Still wanted", "", TaskPriority::Normal, "/workspace/petal")
            .unwrap();

        let denied = service.retire_task(
            AgentPrincipal {
                worker_id: worker.id,
                role: WorkerRole::Worker,
                active_session_id: Some(session),
            },
            task.id,
            "I would rather not",
        );

        assert!(matches!(denied, Err(ApplicationError::NotAuthorized)));
        assert!(
            service
                .list_tasks()
                .unwrap()
                .iter()
                .any(|open| open.id == task.id)
        );
    }
}
