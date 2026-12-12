use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};
use uuid::Uuid;

mod apiary;
mod workspace_settings;
pub use workspace_settings::WorkspaceSearchSettings;
mod apiary_directory;
mod apiary_policy;
mod apiary_prerequisite;
mod apiary_watch;
mod check_gate;
mod claude_transcripts;
mod control_room;
mod conversation_recovery;
mod conversation_selection;
mod date_sources;
mod decision_clarification;
mod decisions;
mod deployment_completion;
mod dogfood_evidence;
mod due_fit;
mod federation_events;
mod fleet_version;
mod github_asks;
mod hand_back_waits;
mod hive_capability;
mod hive_diagnostics;
mod hive_health;
mod hive_usage;
mod independent_check;
mod membership_renewal;
mod must_not_touch;
mod night_watch;
mod notices;
mod operator_answers;
mod operator_interviews;
mod operator_orders;
mod ops_tickets;
mod prerequisite_need;
mod presence_policy;
mod prompt_passes;
mod queen_limits;
mod queen_recovery;
mod queen_review;
mod queen_run_history;
mod ready_rank;
mod release;
mod release_waits;
mod resource_pressure;
mod set_aside;
mod settings_restart;
mod spare_workers;
mod steps_left;
mod support;
mod support_attachments;
mod support_conversations;
mod support_outbox;
mod task_block;
mod task_checks;
mod task_decision_links;
mod task_importance;
mod task_intake;
mod task_prerequisites;
mod task_read_links;
mod task_splits;
mod task_waits;
mod tasks;
mod terminal_control;
mod terminal_history;
mod unanswered_prompts;
mod version;
mod worker_model;
mod workers;

pub use apiary::*;
pub use apiary_directory::*;
pub use apiary_policy::*;
pub use apiary_prerequisite::*;
pub use apiary_watch::*;
pub use check_gate::*;
pub use claude_transcripts::{
    claude_conversations_newest_first, claude_project_directory, claude_project_slugs,
};
pub use control_room::*;
pub use conversation_recovery::*;
pub use conversation_selection::*;
pub use date_sources::*;
pub use decision_clarification::*;
pub use decisions::*;
pub use deployment_completion::*;
pub use dogfood_evidence::*;
pub use due_fit::{
    DueShortage, DueWork, FINISH_RATE_DAYS, FinishRate, due_shortages, due_work, worst_shortage,
};
pub use federation_events::*;
pub use fleet_version::*;
pub use github_asks::*;
pub use hand_back_waits::*;
pub use hive_capability::*;
pub use hive_diagnostics::*;
pub use hive_health::*;
pub use hive_usage::*;
pub use independent_check::*;
pub use membership_renewal::*;
pub use must_not_touch::*;
pub use night_watch::*;
pub use notices::*;
pub use operator_answers::*;
pub use operator_interviews::*;
pub use operator_orders::*;
pub use ops_tickets::*;
pub use prerequisite_need::*;
pub use presence_policy::*;
pub use prompt_passes::*;
pub use queen_limits::*;
pub use queen_recovery::*;
pub use queen_review::*;
pub use queen_run_history::*;
pub use ready_rank::*;
pub use release::*;
pub use release_waits::*;
pub use resource_pressure::*;
pub use set_aside::*;
pub use settings_restart::*;
pub use spare_workers::*;
pub use steps_left::*;
pub use support::*;
pub use support_attachments::*;
pub use support_conversations::*;
pub use support_outbox::*;
pub use task_block::*;
pub use task_checks::*;
pub use task_decision_links::*;
pub use task_importance::*;
pub use task_intake::*;
pub use task_prerequisites::*;
pub use task_read_links::*;
pub use task_splits::*;
pub use task_waits::*;
pub use tasks::*;
pub use terminal_control::*;
pub use terminal_history::*;
pub use unanswered_prompts::*;
pub use version::{DevelopmentBuild, SwarmVersion};
pub use worker_model::*;
pub use workers::*;

macro_rules! domain_id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(formatter)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(value).map(Self)
            }
        }
    };
}

domain_id!(OperatorId);
domain_id!(PromptAnswerId);
domain_id!(OperatorStatementId);
domain_id!(OperatorSubmissionId);
domain_id!(HiveId);
domain_id!(ApiaryId);
domain_id!(ApiaryInvitationId);
domain_id!(ApiaryJoinLinkId);
domain_id!(FederationNodeId);
domain_id!(FederationMembershipReceiptId);
domain_id!(FederationDepartureReceiptId);
domain_id!(FederationClaimId);
domain_id!(FederationClaimHandoffId);
domain_id!(ApiaryTaskId);
domain_id!(FederationTaskCommandId);
domain_id!(FederationStewardTaskCommandId);
domain_id!(FederationStewardAssistCommandId);
domain_id!(FederationStewardAssistRequestId);
domain_id!(FederationStewardTakeoverCommandId);
domain_id!(FederationStewardTakeoverLeaseId);
domain_id!(ApiaryWatchId);
domain_id!(StewardshipId);
domain_id!(ProviderConversationId);
domain_id!(ConversationRecoveryId);
domain_id!(WorkerRevivalAttemptId);
domain_id!(NoticeId);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerReturnAttention {
    Failed,
    Unconfirmed,
}
domain_id!(PresenceDeviceId);
domain_id!(TerminalViewId);
domain_id!(JiraProjectBindingId);
domain_id!(DeploymentGrantId);
domain_id!(DeploymentAuthorizationId);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedWorkBackend {
    Jira,
    Native,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JiraConnectionState {
    NotConnected,
    Ready,
    NetworkUnavailable,
    CredentialsInvalid,
    PermissionDenied,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JiraProjectScope {
    Hive,
    Apiary,
}

impl fmt::Display for JiraProjectScope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Hive => "hive",
            Self::Apiary => "apiary",
        })
    }
}

impl FromStr for JiraProjectScope {
    type Err = ParseJiraProjectScopeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "hive" => Ok(Self::Hive),
            "apiary" => Ok(Self::Apiary),
            _ => Err(ParseJiraProjectScopeError),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseJiraProjectScopeError;

impl fmt::Display for ParseJiraProjectScopeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown Jira project scope")
    }
}

impl std::error::Error for ParseJiraProjectScopeError {}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent setting or check on one binding, not states of one machine"
)]
pub struct JiraProjectBinding {
    pub id: JiraProjectBindingId,
    pub project_id: String,
    pub project_key: String,
    pub project_name: String,
    pub scope: JiraProjectScope,
    pub hive_id: HiveId,
    pub apiary_id: Option<ApiaryId>,
    pub access_verified: bool,
    pub workflow_mapped: bool,
    pub auto_sync_assigned: bool,
    /// Whether Swarm asks the operator before resolving this project's
    /// tickets. When on, a completion the operator did not make holds the Jira
    /// write for their confirmation (ADR 0120).
    #[serde(default)]
    pub confirm_resolution: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct JiraStatusMapping {
    pub jira_status_id: String,
    pub jira_status_name: String,
    pub task_state: TaskState,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct JiraIssueLink {
    pub issue_id: String,
    pub issue_key: String,
    pub binding_id: JiraProjectBindingId,
    pub task_id: TaskId,
    pub jira_status_id: String,
    pub jira_status_name: String,
    pub jira_assignee_account_id: Option<String>,
    pub jira_assignee_name: Option<String>,
    pub remote_updated_at: String,
    pub last_synced_at: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JiraProjectReadiness {
    Ready,
    OfflineOwnedWorkOnly,
    ConnectionRequired,
    AccessRequired,
    WorkflowMappingRequired,
    ApiaryMembershipRequired,
}

impl JiraProjectBinding {
    /// Evaluates whether this Hive can synchronize or claim work without treating
    /// temporary network loss as an authorization failure.
    #[must_use]
    pub fn readiness(
        &self,
        connection: JiraConnectionState,
        hive_apiary_id: Option<ApiaryId>,
        already_owned: bool,
    ) -> JiraProjectReadiness {
        if self.scope == JiraProjectScope::Apiary
            && (self.apiary_id.is_none() || self.apiary_id != hive_apiary_id)
        {
            return JiraProjectReadiness::ApiaryMembershipRequired;
        }
        match connection {
            JiraConnectionState::NetworkUnavailable if already_owned => {
                return JiraProjectReadiness::OfflineOwnedWorkOnly;
            }
            JiraConnectionState::NotConnected | JiraConnectionState::NetworkUnavailable => {
                return JiraProjectReadiness::ConnectionRequired;
            }
            JiraConnectionState::CredentialsInvalid | JiraConnectionState::PermissionDenied => {
                return JiraProjectReadiness::AccessRequired;
            }
            JiraConnectionState::Ready => {}
        }
        if !self.access_verified {
            JiraProjectReadiness::AccessRequired
        } else if !self.workflow_mapped {
            JiraProjectReadiness::WorkflowMappingRequired
        } else {
            JiraProjectReadiness::Ready
        }
    }
}

impl fmt::Display for SharedWorkBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Jira => "jira",
            Self::Native => "native",
        })
    }
}

impl FromStr for SharedWorkBackend {
    type Err = ParseSharedWorkBackendError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "jira" => Ok(Self::Jira),
            "native" => Ok(Self::Native),
            _ => Err(ParseSharedWorkBackendError),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseSharedWorkBackendError;

impl fmt::Display for ParseSharedWorkBackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown shared-work backend")
    }
}

impl std::error::Error for ParseSharedWorkBackendError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceMode {
    AtHive,
    /// Reachable retains the existing storage/wire token and saved autonomy policy.
    #[serde(rename = "away")]
    Reachable,
    NightWatch,
}

/// Highest class of work Queen may continue without a new operator decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueenAutonomyLevel {
    Advisory,
    Coordinate,
    LocalExecution,
}

impl fmt::Display for QueenAutonomyLevel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Advisory => "advisory",
            Self::Coordinate => "coordinate",
            Self::LocalExecution => "local_execution",
        })
    }
}

impl FromStr for QueenAutonomyLevel {
    type Err = ParseQueenAutonomyLevelError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "advisory" => Ok(Self::Advisory),
            "coordinate" => Ok(Self::Coordinate),
            "local_execution" => Ok(Self::LocalExecution),
            _ => Err(ParseQueenAutonomyLevelError),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseQueenAutonomyLevelError;
impl fmt::Display for ParseQueenAutonomyLevelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown Queen autonomy level")
    }
}
impl std::error::Error for ParseQueenAutonomyLevelError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct QueenAutonomyPolicy {
    pub at_hive: QueenAutonomyLevel,
    pub away: QueenAutonomyLevel,
    pub night_watch: QueenAutonomyLevel,
}

/// One operator-created rule that Queen may consume during Night Watch.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DeploymentGrant {
    pub id: DeploymentGrantId,
    pub worker_id: WorkerId,
    pub worker_name: String,
    pub repository: String,
    pub environment: String,
    pub max_uses: u32,
    pub uses: u32,
    pub expires_at: i64,
    pub revoked_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DeploymentAuthorization {
    pub id: DeploymentAuthorizationId,
    pub grant_id: DeploymentGrantId,
    pub task_id: TaskId,
    pub worker_id: WorkerId,
    pub environment: String,
    pub authorized_at: i64,
}

impl Default for QueenAutonomyPolicy {
    fn default() -> Self {
        Self {
            at_hive: QueenAutonomyLevel::Coordinate,
            away: QueenAutonomyLevel::Coordinate,
            night_watch: QueenAutonomyLevel::LocalExecution,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueenActionClass {
    Advise,
    Coordinate,
    ModifyWorkspace,
    ExternalSideEffect,
}

/// Durable lifecycle of one bounded, unattended Queen review.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueenAutomationState {
    Idle,
    Queued,
    Delivering,
    Running,
    Completed,
    Uncertain,
}

impl fmt::Display for QueenAutomationState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Idle => "idle",
            Self::Queued => "queued",
            Self::Delivering => "delivering",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Uncertain => "uncertain",
        })
    }
}

impl FromStr for QueenAutomationState {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "idle" => Ok(Self::Idle),
            "queued" => Ok(Self::Queued),
            "delivering" => Ok(Self::Delivering),
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "uncertain" => Ok(Self::Uncertain),
            _ => Err(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueenAutomationTrigger {
    ActionableWork,
    Manual,
}

impl fmt::Display for QueenAutomationTrigger {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ActionableWork => "actionable_work",
            Self::Manual => "manual",
        })
    }
}

impl FromStr for QueenAutomationTrigger {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "actionable_work" => Ok(Self::ActionableWork),
            "manual" => Ok(Self::Manual),
            _ => Err(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueenAutomationOutcome {
    Completed,
    NeedsOperator,
    NoAction,
    Incomplete,
}

impl fmt::Display for QueenAutomationOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Completed => "completed",
            Self::NeedsOperator => "needs_operator",
            Self::NoAction => "no_action",
            Self::Incomplete => "incomplete",
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct QueenAutomationStatus {
    pub enabled: bool,
    pub state: QueenAutomationState,
    pub run_id: Option<String>,
    pub trigger: Option<QueenAutomationTrigger>,
    pub actionable_count: usize,
    /// Current board ownership, not the model's claimed outcome or trigger count.
    /// Missing on older servers is unknown, never an empty queue.
    #[serde(default)]
    pub queen_owned_count: Option<usize>,
    pub attempts: usize,
    pub requested_at: Option<i64>,
    pub delivered_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub outcome: Option<QueenAutomationOutcome>,
    pub waiting_reason: Option<String>,
}

impl QueenAutonomyPolicy {
    /// Applies the deterministic presence policy. External effects always require a
    /// separately recorded approval; model confidence never expands authority.
    #[must_use]
    pub const fn permits(
        self,
        presence: PresenceMode,
        action: QueenActionClass,
        explicit_external_approval: bool,
    ) -> bool {
        let level = match presence {
            PresenceMode::AtHive => self.at_hive,
            PresenceMode::Reachable => self.away,
            PresenceMode::NightWatch => self.night_watch,
        };
        match action {
            QueenActionClass::Advise => true,
            QueenActionClass::Coordinate => !matches!(level, QueenAutonomyLevel::Advisory),
            QueenActionClass::ModifyWorkspace => {
                matches!(level, QueenAutonomyLevel::LocalExecution)
            }
            QueenActionClass::ExternalSideEffect => {
                matches!(level, QueenAutonomyLevel::LocalExecution) && explicit_external_approval
            }
        }
    }
}

impl fmt::Display for PresenceMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::AtHive => "at_hive",
            Self::Reachable => "away",
            Self::NightWatch => "night_watch",
        })
    }
}

impl FromStr for PresenceMode {
    type Err = ParsePresenceModeError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "at_hive" => Ok(Self::AtHive),
            "away" => Ok(Self::Reachable),
            "night_watch" => Ok(Self::NightWatch),
            _ => Err(ParsePresenceModeError),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsePresenceModeError;
impl fmt::Display for ParsePresenceModeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown operator presence mode")
    }
}
impl std::error::Error for ParsePresenceModeError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceDeviceClass {
    Desktop,
    Mobile,
}
impl fmt::Display for PresenceDeviceClass {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Desktop => "desktop",
            Self::Mobile => "mobile",
        })
    }
}
impl FromStr for PresenceDeviceClass {
    type Err = ParsePresenceDeviceClassError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "desktop" => Ok(Self::Desktop),
            "mobile" => Ok(Self::Mobile),
            _ => Err(ParsePresenceDeviceClassError),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsePresenceDeviceClassError;
impl fmt::Display for ParsePresenceDeviceClassError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown presence device class")
    }
}
impl std::error::Error for ParsePresenceDeviceClassError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceObservationState {
    Active,
    Idle,
    Locked,
    Hidden,
}
impl fmt::Display for PresenceObservationState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Active => "active",
            Self::Idle => "idle",
            Self::Locked => "locked",
            Self::Hidden => "hidden",
        })
    }
}
impl FromStr for PresenceObservationState {
    type Err = ParsePresenceObservationStateError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "active" => Ok(Self::Active),
            "idle" => Ok(Self::Idle),
            "locked" => Ok(Self::Locked),
            "hidden" => Ok(Self::Hidden),
            _ => Err(ParsePresenceObservationStateError),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsePresenceObservationStateError;
impl fmt::Display for ParsePresenceObservationStateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown presence observation state")
    }
}
impl std::error::Error for ParsePresenceObservationStateError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceSource {
    Manual,
    Scheduled,
    ActiveDevice,
    ScreenLocked,
    InactiveDevice,
    TimedOut,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OperatorPresence {
    pub mode: PresenceMode,
    pub manual_mode: Option<PresenceMode>,
    pub source: PresenceSource,
}
/// Whether a resolved decision's authorised act has been performed.
///
/// ⚠️ THREE VALUES BECAUSE THE THIRD IS THE HONEST ONE. Three times on
/// 2026-09-03 the operator approved an act, the act did not happen, and no
/// surface anywhere said so — each was found by accident. The obvious query
/// cannot see it: a decision names the task that RAISED it, never the task that
/// EXECUTES it, and the work is routinely filed on a later ticket precisely
/// because the first went quiet.
///
/// So the link is the executing task naming the decision in its own text, which
/// is derivable from what is already written rather than a field anyone has to
/// remember. Where nobody wrote it down there is no link at all, and that case
/// reports `Unknown` rather than folding into either answer. A screen that
/// cannot see returning the same value as a clean board is the failure this
/// exists to end.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionDischarge {
    /// A task naming this decision carries evidence recorded AFTER the ruling.
    ///
    /// The timestamp matters and is not decoration. The CA renewal's originating
    /// ticket already carried a deployment from eleven hours BEFORE the ruling;
    /// counting it would have read discharged for the entire twenty-six hours
    /// the act sat undone.
    Discharged,
    /// A task names this decision and none of them carries evidence since it.
    Outstanding,
    /// No task names this decision, so nothing can be said either way.
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DecisionRequest {
    pub id: DecisionRequestId,
    /// An answer typed in a terminal that Swarm saw and could not use.
    ///
    /// ⚠️ THE DIFFERENCE BETWEEN FIXING THE BUG AND APPEARING TO. The whole
    /// complaint is "you answer in the terminal and the alarm stays up". If the
    /// bridge refuses an answer and says nothing, the operator's experience is
    /// unchanged — they answered, nothing happened, nothing explained it — and
    /// the feature looks broken in exactly the way it looked broken before.
    ///
    /// `None` means no answer has been refused for this decision, NOT that one
    /// was accepted. An accepted answer resolves the decision and it leaves the
    /// inbox entirely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused_native_answer: Option<RefusedNativeAnswer>,
    pub hive_id: HiveId,
    pub requesting_worker_id: WorkerId,
    pub task_id: Option<TaskId>,
    /// Additional explicit blockers, never additional command authorization.
    #[serde(default)]
    pub linked_tasks: Vec<TaskDecisionLink>,
    pub kind: DecisionRequestKind,
    pub urgency: DecisionUrgency,
    pub title: String,
    /// One or two sentences saying what the operator is deciding and what turns
    /// on it. Bounded hard, because the reason, risk and evidence around it are
    /// bounded at ten thousand characters each and routinely run to thousands —
    /// roughly five thousand characters to read before a decision can be made.
    #[serde(default)]
    pub summary: String,
    pub reason: String,
    pub risk: String,
    pub evidence: String,
    /// Empty means the requester explicitly has no preference. It is not an
    /// answer, authorization, or permission to omit the available choices.
    pub suggested_action: String,
    pub allowed_actions: Vec<String>,
    /// The one command this request asks to be allowed to run.
    ///
    /// READ BACK SO THE OPERATOR CAN SEE IT. It was stored and never returned,
    /// which left the grant button — "Allow the command shown in this request"
    /// — with no command shown. Approving a grant you cannot read is worse than
    /// having no grant mechanism at all, so this field is what makes the button
    /// safe to press rather than a detail of it.
    ///
    /// Defaulted for records written before the column existed.
    #[serde(default)]
    pub requested_command: Option<String>,
    /// The local script `requested_command` runs, as hashed when the request
    /// was filed. A grant binds to this hash and is refused once the file has
    /// changed (ADR 0129).
    #[serde(default)]
    pub requested_script: Option<RequestedScript>,
    /// Which of the operator's own reasons the asking worker said apply to
    /// `requested_command` (ADR 0158). `None` means it said nothing, and such
    /// a card is the operator's; `Some` and empty means none applies, which is
    /// what lets Queen grant it while the operator's setting is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_reasons: Option<Vec<OperatorReason>>,
    /// The Queen who granted `requested_command`, when she did rather than the
    /// operator (ADR 0158). Written only by Swarm's Queen grant, so it is
    /// evidence of who allowed the command, unlike `resolution_surface`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_by_queen: Option<WorkerId>,
    /// Why Queen handed this card to the operator instead of granting it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queen_handoff_reason: Option<String>,
    /// A pending command card that is Queen's to grant now (ADR 0158). It is
    /// shown to the operator but is not theirs to act on, so it is not counted
    /// in Needs you.
    #[serde(default)]
    pub awaiting_queen: bool,
    /// Present when Swarm filed this request itself, because the worker's
    /// Claude reported that auto mode refused `requested_command` after the
    /// operator approved something on the task (ADR 0130). The worker wrote
    /// none of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_refusal: Option<CommandRefusal>,
    pub deadline: Option<i64>,
    pub state: DecisionRequestState,
    #[serde(default)]
    pub withdrawn_at: Option<i64>,
    #[serde(default)]
    pub withdrawn_by_worker_id: Option<WorkerId>,
    #[serde(default)]
    pub withdrawal_reason: Option<String>,
    /// The decision that replaced this one, when the card turned out mis-framed.
    ///
    /// ⚠️ THIS DOES NOT CHANGE `state`, `resolution_action` OR
    /// `resolution_answers`. A resolved decision read from the store IS the
    /// operator, and an agent must not be able to make one stop reading as
    /// resolved — someone may already have acted on it, and their authority has
    /// to stay auditable afterwards. Supersession is additive: the record gains
    /// a pointer and a reason, and is never rewritten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<DecisionRequestId>,
    /// The END of the supersession chain, which is what a reader should follow.
    ///
    /// ⚠️ AN EDGE IS NOT A TERMINUS. If Z superseded Y which superseded X, then
    /// handing a reader of X the direct pointer Y gives them another dead card
    /// and trusts them to keep walking. This is Z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_terminal: Option<DecisionRequestId>,
    /// Whether the replacement has been ANSWERED, and so whether this record has
    /// actually stopped authorising anything.
    ///
    /// ⚠️ FALSE IS THE INTERESTING CASE. A card marked superseded whose
    /// replacement is still pending KEEPS its authority — otherwise there is a
    /// window where the old ruling is dead and the new one unanswered, and work
    /// gated on either has no authority at all. Authority transfers when the
    /// operator answers, not when an agent files the replacement.
    #[serde(default)]
    pub supersession_effective: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_worker_id: Option<WorkerId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersession_reason: Option<String>,
    /// Present when this record is an interview rather than a ruling. Empty
    /// means a ruling, and such records behave exactly as they did before
    /// interviews existed.
    #[serde(default)]
    pub questions: Vec<DecisionQuestion>,
    pub resolution_action: Option<String>,
    /// The operator's answers, keyed by question header. Empty for a ruling.
    #[serde(default)]
    pub resolution_answers: std::collections::BTreeMap<String, Vec<String>>,
    pub resolution_note: String,
    /// Which surface submitted the resolution, for diagnosis after the fact.
    /// Empty on records written before this was captured. Reported by the
    /// client, so it identifies where an answer came from; it is not evidence
    /// of who was allowed to give it.
    pub resolution_surface: String,
    pub resolved_by_operator_id: Option<OperatorId>,
    pub created_at: i64,
    pub updated_at: i64,
    pub resolved_at: Option<i64>,
    pub delivery_state: Option<DecisionDeliveryState>,
    /// Whether the act this ruling authorised has evidence of having happened.
    ///
    /// `None` until the decision resolves — an unanswered question authorises
    /// nothing, so there is no act to discharge.
    pub discharge: Option<DecisionDischarge>,
}

/// A local script a requested command runs, and its content when the request
/// was filed (ADR 0129).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RequestedScript {
    /// Absolute path, as the worker named it.
    pub path: String,
    /// Lowercase hex sha256 of the file's bytes.
    pub sha256: String,
}

/// What keeps a command card with the operator even while Queen may grant
/// cards (ADR 0158). The operator named exactly these on 2026-11-05.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatorReason {
    /// Creates, sets, rotates, revokes or exposes a credential or secret.
    /// Authenticating through 1Password without printing one is not this.
    Credentials,
    /// Grants, removes or changes a permission or role.
    Permissions,
    /// Expected to cost more than $25, the limit the operator chose.
    #[serde(rename = "spend_over_25_usd")]
    SpendOver25Usd,
    /// Deletes something that cannot be brought back.
    IrreversibleDelete,
}

impl OperatorReason {
    pub const ALL: [Self; 4] = [
        Self::Credentials,
        Self::Permissions,
        Self::SpendOver25Usd,
        Self::IrreversibleDelete,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Credentials => "credentials",
            Self::Permissions => "permissions",
            Self::SpendOver25Usd => "spend_over_25_usd",
            Self::IrreversibleDelete => "irreversible_delete",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|reason| reason.as_str() == value)
    }
}

/// Why Queen hands the operator a command card that is hers to grant
/// (ADR 0243). Each is a kind her grant guidance sends to the operator.
///
/// A rule only she carries is none of them. From 2026-12-09 she handed every
/// production data write and every deploy to the operator under "my standing
/// sweep rule", which no operator decision said. So a ruling is a basis only
/// with the resolved decision that made it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueenHandOffBasis {
    /// One of the operator's own reasons applies, whatever the worker said.
    Operator(OperatorReason),
    /// It writes something with no undo.
    NoUndo,
    /// It emails or messages people.
    MessagesPeople,
    /// A migration that alters, drops, rewrites or backfills.
    AlteringMigration,
    /// It does more than the reviewed work on its task needs.
    BeyondTheWork,
    /// A merge only the operator can make (ADR 0179).
    OperatorsMerge,
    /// Auto mode refused her grant, so she cannot make it.
    AutoModeRefused,
    /// She could not establish whether it is hers.
    Unsure,
    /// A resolved operator decision keeps this kind of card with them.
    OperatorRuling(DecisionRequestId),
}

impl QueenHandOffBasis {
    /// The basis names, as Queen's hand-off tool takes them.
    pub const NAMES: [&'static str; 12] = [
        "credentials",
        "permissions",
        "spend_over_25_usd",
        "irreversible_delete",
        "no_undo",
        "messages_people",
        "altering_migration",
        "beyond_the_work",
        "operators_merge",
        "auto_mode_refused",
        "unsure",
        "operator_ruling",
    ];

    /// Reads Queen's `basis` and the decision she cites. A ruling needs its
    /// decision, and nothing else takes one.
    ///
    /// # Errors
    /// Says what is wrong with the pair, for Queen to correct.
    pub fn parse(name: &str, source: Option<DecisionRequestId>) -> Result<Self, &'static str> {
        let basis = match name {
            "no_undo" => Self::NoUndo,
            "messages_people" => Self::MessagesPeople,
            "altering_migration" => Self::AlteringMigration,
            "beyond_the_work" => Self::BeyondTheWork,
            "operators_merge" => Self::OperatorsMerge,
            "auto_mode_refused" => Self::AutoModeRefused,
            "unsure" => Self::Unsure,
            "operator_ruling" => {
                return source.map(Self::OperatorRuling).ok_or(
                    "basis operator_ruling needs source_decision_id: the resolved operator \
                     decision that keeps this kind of card with them. A rule in your own \
                     prompt, sweep or memory is not one; grant the card, or ask the operator.",
                );
            }
            other => {
                Self::Operator(OperatorReason::parse(other).ok_or("basis is not one Swarm knows")?)
            }
        };
        if source.is_some() {
            return Err("source_decision_id goes only with basis operator_ruling");
        }
        Ok(basis)
    }

    /// What the operator reads before Queen's reason on the card.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Operator(OperatorReason::Credentials) => "Credentials".to_owned(),
            Self::Operator(OperatorReason::Permissions) => "A person's access".to_owned(),
            Self::Operator(OperatorReason::SpendOver25Usd) => "May cost over $25".to_owned(),
            Self::Operator(OperatorReason::IrreversibleDelete) => {
                "A delete that cannot be restored".to_owned()
            }
            Self::NoUndo => "A write with no undo".to_owned(),
            Self::MessagesPeople => "It messages people".to_owned(),
            Self::AlteringMigration => "A migration that alters data".to_owned(),
            Self::BeyondTheWork => "More than the reviewed work needs".to_owned(),
            Self::OperatorsMerge => "A merge only you can make".to_owned(),
            Self::AutoModeRefused => "Auto mode refused Queen's grant".to_owned(),
            Self::Unsure => "Queen is unsure".to_owned(),
            Self::OperatorRuling(decision) => format!("Your ruling {decision}"),
        }
    }
}

/// Why Swarm filed a command request on a worker's behalf (ADR 0130).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommandRefusal {
    /// Claude's own reason for the refusal, such as `[Production Deploy]`.
    pub reason: String,
    /// The operator approval on the task that the refused command followed.
    pub follows_decision_id: DecisionRequestId,
}

impl DecisionRequest {
    /// Whether a terminal answer could ever settle this, ignoring the switch.
    ///
    /// ⚠️ THIS IS NOT THE MATCHING TEST AND MUST NOT BECOME IT.
    /// `decisions_matching_native_answer` asks whether a SPECIFIC captured
    /// answer settles this decision, and ends by comparing the converted
    /// questions against that capture. This asks the weaker question underneath
    /// it: could any capture ever match — do the questions convert at all.
    ///
    /// The ticket that asked for the inbox label said to reuse that filter.
    /// Copying it whole would compare against a capture that does not exist and
    /// mark every item un-answerable. So the CONVERSION is shared and the
    /// comparison is not, which is the only part that was ever common.
    #[must_use]
    pub fn questions_convert_for_a_terminal(&self) -> bool {
        !self.questions.is_empty()
            && self
                .questions
                .iter()
                .map(NativeInterviewQuestion::from_decision)
                .collect::<Option<Vec<_>>>()
                .is_some()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPolicy {
    ImportantOnly,
    AllDecisions,
    Off,
}

impl NotificationPolicy {
    #[must_use]
    pub fn allows(self, urgency: DecisionUrgency, presence: PresenceMode) -> bool {
        presence != PresenceMode::AtHive
            && match self {
                Self::ImportantOnly => matches!(urgency, DecisionUrgency::TimeSensitive),
                Self::AllDecisions => true,
                Self::Off => false,
            }
    }
}

impl fmt::Display for NotificationPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ImportantOnly => "important_only",
            Self::AllDecisions => "all_decisions",
            Self::Off => "off",
        })
    }
}

impl FromStr for NotificationPolicy {
    type Err = ParseNotificationPolicyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "important_only" => Ok(Self::ImportantOnly),
            "all_decisions" => Ok(Self::AllDecisions),
            "off" => Ok(Self::Off),
            _ => Err(ParseNotificationPolicyError),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseNotificationPolicyError;

impl fmt::Display for ParseNotificationPolicyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown notification policy")
    }
}

impl std::error::Error for ParseNotificationPolicyError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR 0243: every basis Queen's tool offers parses, a ruling needs the
    /// decision that made it, and nothing else takes one.
    #[test]
    fn a_hand_off_basis_names_its_ruling_and_nothing_else_does() {
        let ruling = DecisionRequestId::new();
        for name in QueenHandOffBasis::NAMES {
            let source = (name == "operator_ruling").then_some(ruling);
            let basis = QueenHandOffBasis::parse(name, source)
                .unwrap_or_else(|why| panic!("{name}: {why}"));
            assert!(!basis.label().is_empty(), "{name}");
        }
        assert_eq!(
            QueenHandOffBasis::parse("operator_ruling", Some(ruling)),
            Ok(QueenHandOffBasis::OperatorRuling(ruling))
        );
        assert!(
            QueenHandOffBasis::parse("operator_ruling", None)
                .unwrap_err()
                .contains("not one")
        );
        assert!(
            QueenHandOffBasis::parse("unsure", Some(ruling))
                .unwrap_err()
                .contains("only with basis operator_ruling")
        );
        assert_eq!(
            QueenHandOffBasis::parse("credentials", None),
            Ok(QueenHandOffBasis::Operator(OperatorReason::Credentials))
        );
        assert!(QueenHandOffBasis::parse("standing_sweep_rule", None).is_err());
        assert!(
            QueenHandOffBasis::OperatorRuling(ruling)
                .label()
                .contains(&ruling.to_string())
        );
    }

    #[test]
    fn night_watch_provider_policy_requires_builder_promotion() {
        for provider in [ProviderKind::ClaudeCode, ProviderKind::Codex] {
            assert!(provider.permits_automation_in(PresenceMode::NightWatch));
        }
        for provider in [
            ProviderKind::Gemini,
            ProviderKind::Grok,
            ProviderKind::OpenCode,
            ProviderKind::Unsupported,
        ] {
            assert!(!provider.permits_automation_in(PresenceMode::NightWatch));
            assert!(provider.permits_automation_in(PresenceMode::AtHive));
            assert!(provider.permits_automation_in(PresenceMode::Reachable));
        }
    }

    #[test]
    fn federation_retry_backoff_is_bounded() {
        let delays = (0..=8)
            .map(federation_retry_delay_seconds)
            .collect::<Vec<_>>();
        assert_eq!(delays, vec![5, 5, 15, 30, 60, 120, 300, 300, 300]);
    }

    #[test]
    fn session_identity_is_not_worker_identity() {
        let worker_id = WorkerId::new();
        let first = WorkerSession {
            id: WorkerSessionId::new(),
            worker_id,
            provider: ProviderKind::ClaudeCode,
            state: WorkerSessionState::Running,
        };
        let second = WorkerSession {
            id: WorkerSessionId::new(),
            worker_id,
            provider: ProviderKind::ClaudeCode,
            state: WorkerSessionState::Starting,
        };
        assert_ne!(first.id, second.id);
        assert_eq!(first.worker_id, second.worker_id);
    }

    #[test]
    fn worker_profile_identity_outlives_its_session() {
        let profile = WorkerProfile {
            id: WorkerId::new(),
            hive_id: HiveId::new(),
            name: "Queen".into(),
            description: "Coordinates this Hive.".into(),
            role: WorkerRole::Queen,
            provider: ProviderKind::ClaudeCode,
            workspace: "/workspace/queen".into(),
            autostart: true,
            position: 0,
            active_session_id: None,
            provider_conversation_id: None,
            has_session_history: false,
            engagement_expires_at: None,
            created_at: 1,
            updated_at: 1,
            ephemeral: false,
            mark: None,
            board_read: false,
            operator_word: false,
            system_access: crate::SystemAccess::None,
        };
        assert_eq!(profile.role, WorkerRole::Queen);
        assert!(profile.autostart);
    }

    #[test]
    fn task_transitions_are_explicit() {
        assert!(TaskState::Draft.can_transition_to(TaskState::Ready));
        assert!(TaskState::Review.can_transition_to(TaskState::Completed));
        // Sending work back to the queue is a normal outcome of review. It was
        // not permitted, so the only rejection path was Review -> Active, which
        // put the task where nobody was working it.
        assert!(TaskState::Review.can_transition_to(TaskState::Ready));
        // So is setting Active work aside for something that goes first
        // (ADR 0270).
        assert!(TaskState::Active.can_transition_to(TaskState::Ready));
        assert!(TaskState::Blocked.can_transition_to(TaskState::Active));
        assert!(!TaskState::Ready.can_transition_to(TaskState::Completed));
        assert!(!TaskState::Completed.can_transition_to(TaskState::Active));
        // A draft waiting on a task is Blocked, with its link (ADR 0152). It
        // still cannot skip triage into work: Active and Review stay closed.
        assert!(TaskState::Draft.can_transition_to(TaskState::Blocked));
        assert!(!TaskState::Draft.can_transition_to(TaskState::Active));
        assert!(!TaskState::Draft.can_transition_to(TaskState::Review));
        assert!(!TaskState::Blocked.can_transition_to(TaskState::Draft));
    }

    /// The operator's task view lists `moves()` (ADR 0239): it must name each
    /// move the lifecycle accepts and no other, in lifecycle order.
    #[test]
    fn each_state_lists_exactly_the_moves_it_accepts() {
        for from in TaskState::ALL {
            let moves = from.moves();
            for to in TaskState::ALL {
                assert_eq!(
                    moves.contains(&to),
                    from.can_transition_to(to),
                    "{from} -> {to}"
                );
            }
        }
        assert_eq!(
            TaskState::Blocked.moves(),
            [TaskState::Ready, TaskState::Active, TaskState::Abandoned]
        );
        assert!(TaskState::Completed.moves().is_empty());
        assert!(TaskState::Abandoned.moves().is_empty());
    }

    #[test]
    fn hive_membership_is_exclusive_and_requires_leaving_first() {
        let operator_id = OperatorId::new();
        let first_apiary = ApiaryId::new();
        let second_apiary = ApiaryId::new();
        let mut hive = Hive::personal("Violet Hive", operator_id);

        hive.join(first_apiary).unwrap();
        assert_eq!(hive.apiary_id, Some(first_apiary));
        assert_eq!(
            hive.join(second_apiary),
            Err(HiveMembershipError::AlreadyJoined(first_apiary))
        );

        assert_eq!(hive.leave(), Some(first_apiary));
        hive.join(second_apiary).unwrap();
        assert_eq!(hive.apiary_id, Some(second_apiary));
    }

    #[test]
    fn apiary_join_readiness_names_every_unmet_boundary() {
        let operator_id = OperatorId::new();
        let hive = Hive::personal("Daisy", operator_id);
        let apiary = Apiary::new("Garden", OperatorId::new(), SharedWorkBackend::Jira);
        let invitation = ApiaryInvitation {
            id: ApiaryInvitationId::new(),
            apiary_id: apiary.id,
            invited_hive_id: hive.id,
            invited_by_operator_id: apiary.keeper_operator_id,
            state: ApiaryInvitationState::Pending,
            created_at: 10,
            expires_at: 100,
            resolved_at: None,
            required_policy_revision: 1,
            accepted_policy_revision: None,
            policy_accepted_at: None,
        };

        let blocked = ApiaryJoinReadiness::evaluate(
            &hive,
            &apiary,
            Some(&invitation),
            ApiaryJoinChecks {
                identity: ApiaryJoinCheckState::Blocked,
                integration: ApiaryJoinCheckState::Blocked,
                project_access: ApiaryJoinCheckState::Blocked,
                protocol: ApiaryJoinCheckState::Blocked,
            },
            50,
        );
        assert_eq!(
            blocked.blockers(),
            [
                ApiaryJoinBlocker::IdentityNotVerified,
                ApiaryJoinBlocker::IntegrationNotReady,
                ApiaryJoinBlocker::ProjectAccessNotReady,
                ApiaryJoinBlocker::PolicyNotAccepted,
                ApiaryJoinBlocker::ProtocolMismatch,
            ]
        );

        let mut accepted_invitation = invitation;
        accepted_invitation.accepted_policy_revision = Some(1);
        accepted_invitation.policy_accepted_at = Some(40);
        let ready = ApiaryJoinReadiness::evaluate(
            &hive,
            &apiary,
            Some(&accepted_invitation),
            ApiaryJoinChecks {
                identity: ApiaryJoinCheckState::Ready,
                integration: ApiaryJoinCheckState::Ready,
                project_access: ApiaryJoinCheckState::Ready,
                protocol: ApiaryJoinCheckState::Ready,
            },
            50,
        );
        assert!(ready.can_join());
    }

    #[test]
    fn imported_invitation_membership_requires_policy_not_optional_jira() {
        let operator_id = OperatorId::new();
        let hive = Hive::personal("Daisy", operator_id);
        let invitation = FederationJoinInvitation {
            invitation_id: ApiaryInvitationId::new(),
            apiary_id: ApiaryId::new(),
            apiary_name: "Garden".into(),
            shared_work_backend: SharedWorkBackend::Jira,
            required_policy_revision: 3,
            promoted_project_catalog_digest: "digest".into(),
            promoted_projects: Vec::new(),
            keeper_node_id: FederationNodeId::new(),
            keeper_hive_id: HiveId::new(),
            keeper_hive_name: "Rose Hive".into(),
            keeper_operator_id: OperatorId::new(),
            keeper_operator_display_name: "Rosa".into(),
            keeper_endpoint: "https://keeper.example.test".into(),
            state: FederationJoinInvitationState::KeeperPinned,
            imported_at: 10,
            expires_at: 100,
        };
        let project = FederationProjectReadiness {
            project: FederationProjectManifestEntry {
                project_id: "10000".into(),
                project_key: "WWD".into(),
                project_name: "Website Development".into(),
            },
            binding_id: None,
            access_verified: false,
            workflow_mapped: false,
        };
        let blocked = FederationJoinReadiness::evaluate(
            &hive,
            &invitation,
            JiraConnectionState::NotConnected,
            vec![project.clone()],
            50,
        );
        assert_eq!(blocked.blockers, vec![ApiaryJoinBlocker::PolicyNotAccepted]);
        assert!(!blocked.can_submit());

        let without_jira = FederationJoinReadiness::evaluate(
            &hive,
            &FederationJoinInvitation {
                state: FederationJoinInvitationState::PolicyAccepted,
                ..invitation.clone()
            },
            JiraConnectionState::NotConnected,
            vec![project.clone()],
            50,
        );
        assert!(without_jira.can_submit());
        assert_eq!(
            without_jira.submission_schema_version(),
            FEDERATION_PROJECT_SCOPED_JOIN_SCHEMA_VERSION
        );

        let ready = FederationJoinReadiness::evaluate(
            &hive,
            &FederationJoinInvitation {
                state: FederationJoinInvitationState::PolicyAccepted,
                ..invitation.clone()
            },
            JiraConnectionState::Ready,
            vec![FederationProjectReadiness {
                binding_id: Some(JiraProjectBindingId::new()),
                access_verified: true,
                workflow_mapped: true,
                ..project
            }],
            50,
        );
        assert!(ready.can_submit());
        assert_eq!(
            ready.submission_schema_version(),
            FEDERATION_MEMBERSHIP_SCHEMA_VERSION
        );
        let retry_ready = FederationJoinReadiness::evaluate(
            &hive,
            &FederationJoinInvitation {
                state: FederationJoinInvitationState::Submitted,
                ..invitation
            },
            JiraConnectionState::Ready,
            ready.projects,
            50,
        );
        assert!(retry_ready.can_submit());
    }

    #[test]
    fn apiary_join_requires_a_current_matching_invitation_and_personal_hive() {
        let operator_id = OperatorId::new();
        let mut hive = Hive::personal("Daisy", operator_id);
        let apiary = Apiary::new("Garden", OperatorId::new(), SharedWorkBackend::Jira);
        let invitation = ApiaryInvitation {
            id: ApiaryInvitationId::new(),
            apiary_id: apiary.id,
            invited_hive_id: hive.id,
            invited_by_operator_id: apiary.keeper_operator_id,
            state: ApiaryInvitationState::Pending,
            created_at: 10,
            expires_at: 20,
            resolved_at: None,
            required_policy_revision: 1,
            accepted_policy_revision: Some(1),
            policy_accepted_at: Some(12),
        };
        let checks = ApiaryJoinChecks {
            identity: ApiaryJoinCheckState::Ready,
            integration: ApiaryJoinCheckState::Ready,
            project_access: ApiaryJoinCheckState::Ready,
            protocol: ApiaryJoinCheckState::Ready,
        };

        assert_eq!(
            ApiaryJoinReadiness::evaluate(&hive, &apiary, Some(&invitation), checks, 20).blockers(),
            [ApiaryJoinBlocker::InvitationExpired]
        );
        // ⚠️ A BLOCKER WITHOUT A SENTENCE IS A BLOCKER NOBODY CAN CLEAR. These
        // are computed correctly and were then discarded for one opaque code;
        // adding a ninth variant without a description would quietly put the
        // next operator back where this one was.
        let described = [
            ApiaryJoinBlocker::HiveAlreadyFederated,
            ApiaryJoinBlocker::InvitationRequired,
            ApiaryJoinBlocker::InvitationExpired,
            ApiaryJoinBlocker::IdentityNotVerified,
            ApiaryJoinBlocker::IntegrationNotReady,
            ApiaryJoinBlocker::ProjectAccessNotReady,
            ApiaryJoinBlocker::PolicyNotAccepted,
            ApiaryJoinBlocker::ProtocolMismatch,
        ]
        .map(|blocker| blocker.describe());
        for sentence in described {
            assert!(!sentence.is_empty());
        }
        let mut unique = described.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(
            unique.len(),
            described.len(),
            "two blockers reading the same leaves the operator unable to tell them apart"
        );
        hive.join(ApiaryId::new()).unwrap();
        assert_eq!(
            ApiaryJoinReadiness::evaluate(&hive, &apiary, None, checks, 15).blockers(),
            [
                ApiaryJoinBlocker::HiveAlreadyFederated,
                ApiaryJoinBlocker::InvitationRequired,
                ApiaryJoinBlocker::PolicyNotAccepted,
            ]
        );
    }

    #[test]
    fn apiary_backend_is_selected_at_creation() {
        let keeper_id = OperatorId::new();
        let jira = Apiary::new("Garden", keeper_id, SharedWorkBackend::Jira);
        let native = Apiary::new("Workshop", keeper_id, SharedWorkBackend::Native);

        assert_eq!(jira.shared_work_backend(), SharedWorkBackend::Jira);
        assert_eq!(native.shared_work_backend(), SharedWorkBackend::Native);
        assert_ne!(jira.id, native.id);
    }

    #[test]
    fn persisted_apiary_context_keeps_backend_and_local_role_explicit() {
        let keeper_id = OperatorId::new();
        let apiary = Apiary::persisted(
            ApiaryId::new(),
            "Garden",
            keeper_id,
            SharedWorkBackend::Jira,
            3,
        );
        let context = LocalApiaryContext::Federated {
            apiary: apiary.clone(),
            local_role: LocalApiaryRole::Keeper,
        };

        assert_eq!(apiary.shared_work_backend(), SharedWorkBackend::Jira);
        assert_eq!(apiary.policy_revision(), 3);
        assert!(matches!(
            context,
            LocalApiaryContext::Federated {
                local_role: LocalApiaryRole::Keeper,
                ..
            }
        ));
    }

    #[test]
    fn stewardship_authority_is_explicitly_scoped() {
        let managed_hive = HiveId::new();
        let other_hive = HiveId::new();
        let stewardship = Stewardship {
            id: StewardshipId::new(),
            apiary_id: ApiaryId::new(),
            steward_operator_id: OperatorId::new(),
            managed_hive_ids: vec![managed_hive],
            capabilities: vec![StewardCapability::Observe, StewardCapability::Takeover],
        };

        assert!(stewardship.allows(managed_hive, StewardCapability::Observe));
        assert!(stewardship.allows(managed_hive, StewardCapability::Takeover));
        assert!(!stewardship.allows(managed_hive, StewardCapability::Assign));
        assert!(!stewardship.allows(other_hive, StewardCapability::Takeover));
    }

    #[test]
    fn hive_authorization_is_owner_keeper_or_explicitly_scoped_steward() {
        let owner_id = OperatorId::new();
        let keeper_id = OperatorId::new();
        let steward_id = OperatorId::new();
        let stranger_id = OperatorId::new();
        let mut hive = Hive::personal("Developer Hive", owner_id);

        let owner =
            authorize_hive_capability(owner_id, &hive, None, &[], StewardCapability::Takeover)
                .unwrap();
        assert_eq!(owner.authority, HiveAuthority::Owner);

        let apiary = Apiary::new("Garden", keeper_id, SharedWorkBackend::Jira);
        hive.join(apiary.id).unwrap();
        let keeper = authorize_hive_capability(
            keeper_id,
            &hive,
            Some(&apiary),
            &[],
            StewardCapability::ManageProjects,
        )
        .unwrap();
        assert_eq!(keeper.authority, HiveAuthority::Keeper);

        let stewardship = Stewardship {
            id: StewardshipId::new(),
            apiary_id: apiary.id,
            steward_operator_id: steward_id,
            managed_hive_ids: vec![hive.id],
            capabilities: vec![StewardCapability::Observe],
        };
        let steward = authorize_hive_capability(
            steward_id,
            &hive,
            Some(&apiary),
            std::slice::from_ref(&stewardship),
            StewardCapability::Observe,
        )
        .unwrap();
        assert_eq!(steward.authority, HiveAuthority::Steward(stewardship.id));

        assert!(
            authorize_hive_capability(
                steward_id,
                &hive,
                Some(&apiary),
                std::slice::from_ref(&stewardship),
                StewardCapability::Takeover,
            )
            .is_err()
        );
        assert!(
            authorize_hive_capability(
                stranger_id,
                &hive,
                Some(&apiary),
                std::slice::from_ref(&stewardship),
                StewardCapability::Observe,
            )
            .is_err()
        );
        let wrong_apiary = Apiary::new("Other", keeper_id, SharedWorkBackend::Jira);
        assert!(
            authorize_hive_capability(
                keeper_id,
                &hive,
                Some(&wrong_apiary),
                &[],
                StewardCapability::Observe,
            )
            .is_err()
        );
    }

    #[test]
    fn sole_hive_collapse_fails_closed_on_any_federation_state() {
        let ready = ApiaryCollapseReadiness {
            active_hive_count: 1,
            ..ApiaryCollapseReadiness::default()
        };
        assert!(ready.can_collapse());

        for blocked in [
            ApiaryCollapseReadiness {
                active_hive_count: 2,
                ..ready
            },
            ApiaryCollapseReadiness {
                pending_invitation_count: 1,
                ..ready
            },
            ApiaryCollapseReadiness {
                active_stewardship_count: 1,
                ..ready
            },
            ApiaryCollapseReadiness {
                open_cross_hive_work_count: 1,
                ..ready
            },
            ApiaryCollapseReadiness {
                departed_node_count: 1,
                ..ready
            },
        ] {
            assert!(!blocked.can_collapse());
        }
    }

    #[test]
    fn queen_autonomy_is_presence_bounded_and_external_actions_fail_closed() {
        let policy = QueenAutonomyPolicy::default();
        assert!(policy.permits(PresenceMode::Reachable, QueenActionClass::Coordinate, false));
        assert!(!policy.permits(
            PresenceMode::Reachable,
            QueenActionClass::ModifyWorkspace,
            false
        ));
        assert!(policy.permits(
            PresenceMode::NightWatch,
            QueenActionClass::ModifyWorkspace,
            false
        ));
        assert!(!policy.permits(
            PresenceMode::NightWatch,
            QueenActionClass::ExternalSideEffect,
            false
        ));
        assert!(policy.permits(
            PresenceMode::NightWatch,
            QueenActionClass::ExternalSideEffect,
            true
        ));

        let advisory = QueenAutonomyPolicy {
            at_hive: QueenAutonomyLevel::Advisory,
            away: QueenAutonomyLevel::Advisory,
            night_watch: QueenAutonomyLevel::Advisory,
        };
        assert!(advisory.permits(PresenceMode::AtHive, QueenActionClass::Advise, false));
        assert!(!advisory.permits(PresenceMode::AtHive, QueenActionClass::Coordinate, true));
    }

    #[test]
    fn jira_readiness_preserves_owned_offline_work_and_blocks_new_shared_claims() {
        let hive_id = HiveId::new();
        let apiary_id = ApiaryId::new();
        let binding = JiraProjectBinding {
            id: JiraProjectBindingId::new(),
            project_id: "10001".into(),
            project_key: "WEB".into(),
            project_name: "Website Services".into(),
            scope: JiraProjectScope::Apiary,
            hive_id,
            apiary_id: Some(apiary_id),
            access_verified: true,
            workflow_mapped: true,
            auto_sync_assigned: true,
            confirm_resolution: false,
        };
        assert_eq!(
            binding.readiness(JiraConnectionState::Ready, Some(apiary_id), false),
            JiraProjectReadiness::Ready
        );
        assert_eq!(
            binding.readiness(
                JiraConnectionState::NetworkUnavailable,
                Some(apiary_id),
                true
            ),
            JiraProjectReadiness::OfflineOwnedWorkOnly
        );
        assert_eq!(
            binding.readiness(
                JiraConnectionState::NetworkUnavailable,
                Some(apiary_id),
                false
            ),
            JiraProjectReadiness::ConnectionRequired
        );
        assert_eq!(
            binding.readiness(JiraConnectionState::Ready, None, false),
            JiraProjectReadiness::ApiaryMembershipRequired
        );
    }

    #[test]
    fn jira_readiness_distinguishes_access_from_workflow_configuration() {
        let hive_id = HiveId::new();
        let mut binding = JiraProjectBinding {
            id: JiraProjectBindingId::new(),
            project_id: "10002".into(),
            project_key: "OPS".into(),
            project_name: "Operations".into(),
            scope: JiraProjectScope::Hive,
            hive_id,
            apiary_id: None,
            access_verified: false,
            workflow_mapped: false,
            auto_sync_assigned: true,
            confirm_resolution: false,
        };
        assert_eq!(
            binding.readiness(JiraConnectionState::CredentialsInvalid, None, false),
            JiraProjectReadiness::AccessRequired
        );
        binding.access_verified = true;
        assert_eq!(
            binding.readiness(JiraConnectionState::Ready, None, false),
            JiraProjectReadiness::WorkflowMappingRequired
        );
    }
}

#[cfg(test)]
mod abandoned_state_tests {
    use crate::tasks::TaskState;

    #[test]
    fn every_unfinished_state_can_be_abandoned_directly() {
        // Directly, with no detour. Forcing a trip through Blocked to abandon
        // something would be clicking, which is what this state exists to delete.
        for from in [
            TaskState::Draft,
            TaskState::Ready,
            TaskState::Active,
            TaskState::Blocked,
            TaskState::Review,
        ] {
            assert!(
                from.can_transition_to(TaskState::Abandoned),
                "{from} should reach Abandoned directly"
            );
        }
    }

    #[test]
    fn abandoned_is_terminal_exactly_like_completed() {
        for target in [
            TaskState::Draft,
            TaskState::Ready,
            TaskState::Active,
            TaskState::Blocked,
            TaskState::Review,
            TaskState::Completed,
        ] {
            assert!(
                !TaskState::Abandoned.can_transition_to(target),
                "Abandoned must not reopen into {target}"
            );
        }
    }

    #[test]
    fn completed_and_abandoned_do_not_convert_into_each_other() {
        // Two different outcomes, not two spellings of one. Converting between
        // them would be a correction of the record, not a transition.
        assert!(!TaskState::Completed.can_transition_to(TaskState::Abandoned));
        assert!(!TaskState::Abandoned.can_transition_to(TaskState::Completed));
    }

    #[test]
    fn abandoned_survives_the_round_trip_through_text() {
        // It is stored as text and read back through FromStr, so a Display that
        // disagrees with the parser is a task that cannot be loaded.
        let parsed: TaskState = TaskState::Abandoned.to_string().parse().unwrap();
        assert_eq!(parsed, TaskState::Abandoned);
        assert_eq!(TaskState::Abandoned.to_string(), "abandoned");
    }
}

#[cfg(test)]
mod commit_settlement_tests {
    use crate::tasks::{
        CommitRepositoryState, CommitSettlement, CommitVerdict, TaskCommit, TaskCommitReport,
        TaskId, commit_settlement, documentation_path,
    };

    fn report(commits: Vec<TaskCommit>) -> TaskCommitReport {
        TaskCommitReport {
            task_id: TaskId::new(),
            workspace: "/workspace/petal".to_owned(),
            repository_state: CommitRepositoryState::Read,
            reported_at: 1_000,
            commits,
        }
    }

    fn commit(verdict: CommitVerdict, paths: &[&str]) -> TaskCommit {
        TaskCommit {
            sha: "aaa1111".to_owned(),
            verdict,
            subject: "something".to_owned(),
            changed_paths: paths.iter().map(|p| (*p).to_owned()).collect(),
            found_in: None,
            on_default_branch: Some(true),
        }
    }

    #[test]
    fn nobody_reporting_is_not_the_same_as_reporting_nothing() {
        // The distinction the previous task exists to preserve. If these ever
        // agree, work whose worker simply forgot closes itself.
        //
        // ⚠️ AND SINCE 2026-09-04 IT IS A THREE-WAY DISTINCTION, not two. Nobody
        // reporting is NotReported, reporting an empty list is NothingBuilt, and
        // a report that cannot be settled is Unestablished. The first two used to
        // differ here and then be folded back together by every caller reading
        // Unknown, which is how reporting your commits became the only route to
        // a refused no-deployment claim.
        assert_eq!(commit_settlement(None), CommitSettlement::NotReported);
        assert_eq!(
            commit_settlement(Some(&report(vec![]))),
            CommitSettlement::NothingBuilt
        );
    }

    #[test]
    fn documentation_is_recognised_where_this_project_keeps_it() {
        for path in [
            "docs/41-verification.md",
            "README.md",
            "crates/swarm-api/docs/notes.md",
            "NOTICE",
            "CHANGELOG.md",
            "some/deep/path/notes.txt",
        ] {
            assert!(documentation_path(path), "{path} should be documentation");
        }
    }

    #[test]
    fn anything_unrecognised_is_code_because_that_error_is_the_cheap_one() {
        for path in [
            "crates/swarm-api/src/lib.rs",
            "web/src/App.tsx",
            "Cargo.toml",
            "packaging/linux/swarm-package",
            "docsomething/file.rs",
            ".github/workflows/ci.yml",
        ] {
            assert!(!documentation_path(path), "{path} must not read as docs");
        }
    }

    #[test]
    fn a_documentation_only_report_settles_and_a_mixed_one_does_not() {
        assert_eq!(
            commit_settlement(Some(&report(vec![
                commit(CommitVerdict::Present, &["docs/a.md"]),
                commit(CommitVerdict::Present, &["README.md", "docs/b.md"]),
            ]))),
            CommitSettlement::DocumentationOnly
        );
        assert_eq!(
            commit_settlement(Some(&report(vec![commit(
                CommitVerdict::Present,
                &["docs/a.md", "crates/swarm-api/src/lib.rs"],
            )]))),
            CommitSettlement::BuiltCode
        );
    }

    #[test]
    fn one_commit_nobody_could_check_leaves_the_whole_report_unsettled() {
        // A report is read as a set. One commit nobody looked at means the set
        // has not been established, whatever the others say.
        for unchecked in [
            CommitVerdict::Missing,
            CommitVerdict::Unreachable,
            CommitVerdict::Unchecked,
        ] {
            assert_eq!(
                commit_settlement(Some(&report(vec![
                    commit(CommitVerdict::Present, &["docs/a.md"]),
                    commit(unchecked, &["docs/b.md"]),
                ]))),
                CommitSettlement::Unestablished,
                "{unchecked} must not settle"
            );
        }
    }

    /// THE MERGE COMMIT, which is the case vacuous truth gets wrong.
    ///
    /// `git show --name-only` summarises a merge as no paths at all, so "every
    /// path is documentation" is trivially true of a commit that may carry an
    /// entire release. Settling on that would close shipped work automatically.
    #[test]
    fn a_commit_reporting_no_paths_is_unsettled_rather_than_documentation() {
        assert_eq!(
            commit_settlement(Some(&report(vec![commit(CommitVerdict::Present, &[])]))),
            CommitSettlement::Unestablished
        );
    }

    /// ⚠️ A PULL REQUEST'S BRANCH IS A REF, so `Present` alone said nothing
    /// about whether the work had landed. Documentation still on its branch
    /// was settled as finished, the task closed, and the merge card it needed
    /// was refused because the task was no longer open (ADR 0189).
    #[test]
    fn documentation_the_default_branch_does_not_hold_is_not_settled() {
        let off = |on_default_branch| TaskCommit {
            on_default_branch,
            ..commit(CommitVerdict::Present, &["docs/b.md"])
        };
        for (label, second) in [
            ("on a branch", off(Some(false))),
            ("never asked", off(None)),
        ] {
            assert_eq!(
                commit_settlement(Some(&report(vec![
                    commit(CommitVerdict::Present, &["docs/a.md"]),
                    second,
                ]))),
                CommitSettlement::DocumentationOffDefaultBranch,
                "a commit {label} must keep documentation from settling"
            );
        }
        // Code is code wherever it is. A branch does not soften a contradicted
        // no-deployment claim into an unfinished one.
        assert_eq!(
            commit_settlement(Some(&report(vec![TaskCommit {
                on_default_branch: Some(false),
                ..commit(CommitVerdict::Present, &["crates/swarm-api/src/lib.rs"])
            }]))),
            CommitSettlement::BuiltCode
        );
    }
}

/// Why an answer typed in a worker's terminal could not resolve this decision.
///
/// Each variant is a DIFFERENT thing for the operator to do, which is the reason
/// this is an enum rather than a flag. Answer again where it can be verified;
/// answer here because Swarm cannot tell two questions apart; nothing, because
/// the question has moved on.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeAnswerRefusal {
    /// The engine never confirmed the answer as an exact final batch, so nothing
    /// captured is known to be what the operator submitted.
    ///
    /// ⚠️ ABSENCE OF CONFIRMATION IS NOT FAILURE OF THE ANSWER. Older captures
    /// carry no confirmation at all. This says Swarm could not tell, never that
    /// the operator got it wrong.
    Unverified,
    /// Two or more pending decisions for this worker carry exactly these
    /// questions, so which one was answered cannot be established.
    Ambiguous,
    /// The decision, its questions, or the session moved between the answer and
    /// the attempt to use it.
    NoLongerApplicable,
    /// The evidence is already bound elsewhere, or contradicts what is stored.
    Conflicting,
    /// The interview was asked and never completed: the operator answered in a
    /// way the engine does not report, so nothing was captured to use.
    ///
    /// ⚠️ MEASURED, NOT INFERRED. Claude Code 2.1.270 emits no `PostToolUse` for
    /// an `AskUserQuestion` answered with typed free text — reproduced with every
    /// refusal gate instrumented, and nothing arrived at all. Selecting an
    /// offered option captures reliably. So Swarm cannot capture a typed answer
    /// and the operator was left with an item that stayed up and said nothing,
    /// which is the complaint this whole bridge exists to end.
    ///
    /// The wording deliberately does not assert HOW they answered. A cancelled
    /// interview may leave the same trace — asked, never completed — and
    /// telling someone who pressed Escape to choose an option would be wrong.
    /// What is true of both is that nothing was captured and that choosing an
    /// offered option is what works.
    NeverCompleted,
}

impl NativeAnswerRefusal {
    /// What the operator should read, and what to do about it.
    #[must_use]
    pub const fn explanation(self) -> &'static str {
        match self {
            Self::Unverified => {
                "An answer was typed in this worker's terminal, but the engine did not confirm it as a completed answer, so Swarm cannot treat it as yours. Answer here, or answer in the terminal again."
            }
            Self::Ambiguous => {
                "An answer was typed in this worker's terminal, and more than one open question has exactly these options — so Swarm cannot tell which one you answered. Answer here to settle it."
            }
            Self::NoLongerApplicable => {
                "An answer was typed in this worker's terminal, but this question or the worker's session changed before Swarm could use it. Answer here."
            }
            Self::NeverCompleted => {
                "This was asked in the worker's terminal but never came back as a completed answer, so Swarm captured nothing to use. Answering in the terminal settles it only when you CHOOSE one of the offered options — typed text is not reported to Swarm. Choose an option there, or answer here."
            }
            Self::Conflicting => {
                "An answer was typed in this worker's terminal, but it is already recorded against a different question. Answer here."
            }
        }
    }

    /// The stored spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::Ambiguous => "ambiguous",
            Self::NoLongerApplicable => "no_longer_applicable",
            Self::Conflicting => "conflicting",
            Self::NeverCompleted => "never_completed",
        }
    }

    /// Reads a stored spelling back.
    ///
    /// Not `FromStr`: an unreadable value is dropped by the caller rather than
    /// raised, because a notice naming the wrong remedy is worse than none.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "unverified" => Some(Self::Unverified),
            "ambiguous" => Some(Self::Ambiguous),
            "no_longer_applicable" => Some(Self::NoLongerApplicable),
            "conflicting" => Some(Self::Conflicting),
            "never_completed" => Some(Self::NeverCompleted),
            _ => None,
        }
    }
}

/// One refused answer, with when Swarm saw it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RefusedNativeAnswer {
    pub reason: NativeAnswerRefusal,
    pub seen_at: i64,
}
