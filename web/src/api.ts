import {
  authenticatedFetch,
  BROWSER_SESSION_AUTH,
  recoverTransientRuntime,
  RuntimeRequestError,
} from "./api/request";
import type { PresenceDeviceClass } from "./api/presence";
import type { SentImage } from "./decisions/answerImages";
import type { JiraConnectionState } from "./api/jira";
import type { Task, TaskPriority, TaskState } from "./api/tasks";

export {
  authenticatedFetch,
  BROWSER_SESSION_AUTH,
  recoverTransientRuntime,
  RuntimeRequestError,
} from "./api/request";
export {
  fetchPresence,
  observePresence,
  setManualPresence,
} from "./api/presence";
export type {
  OperatorPresence,
  PresenceDeviceClass,
  PresenceMode,
  PresenceObservationState,
  PresenceSource,
} from "./api/presence";
export {
  createWorker,
  draftWorkerDescription,
  fetchWorkerLatest,
  fetchWorkerRepository,
  fetchWorkers,
  fetchWorkerConversations,
  broadcastToWorkers,
  fetchWorkspaces,
  adoptWorker,
  improveWorkerDescription,
  openWorkerShell,
  spawnTemporaryWorker,
  TEMPORARY_PROVIDERS,
  fetchReleaseNotes,
  removeWorker,
  reorderWorkers,
  startWorker,
  stopWorker,
  updateWorker,
  claimWorker,
} from "./api/workers";
export {
  assignTask,
  createTask,
  fetchRecentTaskActivity,
  recordTaskUnverifiable,
  fetchRemovedTasks,
  fetchTaskActivity,
  fetchTasks,
  fetchOpenChecks,
  fetchSettledTasks,
  reorderTasks,
  placeTask,
  clearTaskPlace,
  removeTask,
  restoreTask,
  completeTaskWait,
  answerTaskWait,
  changeTaskWait,
  fetchTaskMoves,
  transitionTask,
  updateTask,
} from "./api/tasks";
export {
  commitLegacyTaskMigration,
  commitLegacyWorkerMigration,
  listActiveLegacyWorkerMigrations,
  previewLegacyTaskMigration,
  previewLegacyWorkerMigration,
  rollbackLegacyTaskMigration,
  rollbackLegacyWorkerMigration,
} from "./api/migration";
export type {
  LegacyImportDisposition,
  LegacyMigrationBundle,
  LegacyMigrationPreview,
  LegacyMigrationReceipt,
  LegacyTaskPreview,
  LegacyWorkerImportDisposition,
  LegacyWorkerMigrationPreview,
  LegacyWorkerMigrationReceipt,
  LegacyWorkerPreview,
} from "./api/migration";
export {
  addJiraComment,
  fetchJiraAudience,
  connectJiraWithApiToken,
  createJiraBinding,
  disconnectJira,
  fetchJiraBindingIssues,
  fetchJiraBindings,
  fetchJiraComments,
  fetchJiraMappings,
  fetchJiraProjects,
  fetchJiraProjectStatuses,
  fetchJiraReadiness,
  fetchJiraTaskLinks,
  fetchJiraTaskDetail,
  fetchJiraTaskAttachment,
  reconcileJira,
  replaceJiraMappings,
  retryJiraTaskLink,
  setJiraAssignedSync,
  setJiraConfirmResolution,
  fetchHeldJiraResolutions,
  confirmJiraResolution,
  leaveJiraTicketOpen,
  fetchJiraReplies,
  postJiraReply,
  reviseJiraReply,
  writeJiraReply,
  discardJiraReply,
  syncJiraBinding,
} from "./api/jira";
export { dropOutgoingDraft, fetchOutgoingDrafts, sendOutgoingDraft } from "./api/outgoing";
export type { OutgoingAction, OutgoingContent, OutgoingDraft, OutgoingList, OutgoingMailbox, OutgoingPress } from "./api/outgoing";
export { fetchGithubReviewsOwed, submitGithubReview } from "./api/github";
export type { GithubReviewOwed, GithubReviewSubmitted, GithubReviewVerdict } from "./api/github";
export {
  beginEmailAuthorization,
  disconnectEmail,
  disconnectEmailAccount,
  fetchEmailAttachmentPreview,
  fetchEmailConfiguration,
  fetchEmailInbox,
  fetchEmailMessage,
  fetchEmailReadiness,
  fetchEmailReply,
  fetchEmailTaskSource,
  fetchEmailTaskSources,
  fetchEmailTasksAwaitingReply,
  fetchEmailTaskAttachment,
  fetchTaskDeployments,
  importEmailMessage,
  importEmailTask,
  prepareEmailReply,
  recordTaskDeployment,
  retryEmailReply,
  closeEmailReplyUnsent,
  saveEmailReplyAsOutlookDraft,
  reviseEmailReplyDraft,
  sendEmailReply,
  updateEmailReplyDraft,
} from "./api/email";
export type {
  EmailAttachment,
  EmailConnectionState,
  EmailImport,
  EmailMessage,
  EmailMessageSummary,
  EmailOAuthConfiguration,
  EmailLinkedAccount,
  EmailReadiness,
  EmailReply,
  EmailReplyState,
  EmailReplyTarget,
  EmailTaskAttachment,
  EmailTaskImportInput,
  EmailTaskSource,
  UnansweredEmailTask,
  TaskDeployment,
} from "./api/email";
export type {
  HeldJiraResolution,
  JiraReplyAwaiting,
  JiraReplyPosted,
  JiraReplyPress,
  JiraAudience,
  JiraComment,
  JiraCommentDispatch,
  JiraConnectionState,
  JiraIssue,
  JiraProject,
  JiraProjectBinding,
  JiraProjectStatus,
  JiraReadiness,
  JiraStatusMapping,
  JiraTaskLink,
  JiraTaskDetail,
  JiraTaskAttachment,
} from "./api/jira";
export type {
  Task,
  TaskActivity,
  TaskActivityActorKind,
  TaskActivityKind,
  TaskActivityPage,
  TaskCheck,
  TaskCreateInput,
  TaskDraftInput,
  TaskLane,
  TaskMoves,
  TaskPriority,
  TaskState,
  TaskUpdateInput,
  TaskImpact,
  TaskImportance,
  TaskWait,
  WaitMover,
} from "./api/tasks";
export type {
  CreateWorkerInput,
  ProviderKind,
  ReleaseNote,
  ReleaseNotesResponse,
  ReleaseVersionNotes,
  UpdateWorkerInput,
  RepositoryState,
  WorkerLatest,
  SystemAccess,
  Worker,
  WorkerAttentionState,
  WorkerRole,
  WorkspaceChoice,
} from "./api/workers";

/** A subsystem that did not start, and why. */
export type DegradedSubsystem = {
  subsystem: string;
  reason: string;
};
export type Health = {
  /** In-process integrity failure latch; recovery requires verified reopening. */
  database_recovery_required?: boolean;
  /**
   * "degraded" means serving with something switched off, NOT failing.
   *
   * The HTTP status is 200 either way, deliberately: the updater's health
   * check reads only the status code, and a degraded Hive that answered an
   * error would fail every update and roll back — leaving an operator unable
   * to install their way out of a misconfiguration. That is the trap this
   * exists to prevent, so the distinction lives here rather than in the code.
   */
  status: "ok" | "degraded";
  version: string;
  worker_engine_build_id?: string;
  /** Largest image this Hive accepts; absent on older builds. */
  attachment_max_bytes?: number;
  /** What is switched off; absent on older builds, empty when nothing is. */
  degraded?: DegradedSubsystem[];
  /**
   * The protocol a prepared-but-deferred migration is waiting to activate.
   *
   * Absent when nothing is waiting, and on builds before 0.8.20. Carried on
   * health because it has to reach a Hive with development mode off.
   */
  protocol_migration_pending?: number;
};
export type ProcessResources = {
  resident_memory_bytes: number | null;
  process_tree_resident_memory_bytes?: number | null;
  process_tree_process_count?: number | null;
};
/** Startup provenance, not confirmation that the provider restored context. */
export type ConversationRecoveryAttempt = {
  recovery_id: string;
  number: number;
  step: { kind: "exact"; conversation: string } | { kind: "continue" } | { kind: "fresh" };
};
export type ConversationRecoveryOutcome =
  | { state: "restored"; conversation: string; via_continue: boolean }
  | { state: "fresh"; conversation: string }
  | { state: "manual"; reason: "provider_cannot_resume" | "uncertain_outcome" | "unexpected_conversation" | "fresh_start_failed" };
export type SessionSummary = { session_id: string; running: boolean; resources?: ProcessResources | null; recovery_attempt?: ConversationRecoveryAttempt | null; recovery_outcome?: ConversationRecoveryOutcome | null; confirmed_selection?: { revision: number; conversation: string } | null };
export type SessionsResponse = { type: "sessions"; sessions: SessionSummary[] };
export type SessionStartedResponse = { type: "session_started"; session_id: string };
/** A provider release on disk that some running workers have not picked up. */
export type SupersededProvider = {
  provider: "claude_code" | "codex" | "gemini" | "grok" | "opencode";
  version: string | null;
  installed_at: number | null;
  worker_ids: string[];
  /** The roster name of each of those workers, by id. */
  worker_names: Record<string, string>;
  /** Of those, the Claude workers Swarm moves onto it by itself: with /restart (ADR 0122), or by stopping and starting each as it rests where Claude has no /restart (ADR 0197). */
  in_place_worker_ids: string[];
  /** Of those, the ones already asked and still on the older release: Claude refused. */
  asked_worker_ids: string[];
};
export type ProviderCapabilities = {
  claude_code: boolean;
  codex: boolean;
  /** Missing/null means the running engine has not reported this capability. */
  experimental?: { gemini: boolean; grok: boolean; opencode: boolean } | null;
  /** Empty when every running worker is on the installed release. */
  superseded?: SupersededProvider[];
};
export type PresentationDeviceClass = "desktop" | "mobile";
export type PresentationPreferences = {
  device_class: PresentationDeviceClass;
  color_theme: "light" | "dark";
  terminal_keys_visible: boolean;
  configured: boolean;
};
export type ControlRoomEventKind = "tasks_changed" | "workers_changed" | "sessions_changed" | "runtime_changed" | "decisions_changed" | "presence_changed" | "notifications_changed";
export type NotificationPolicy = "important_only" | "all_decisions" | "off";
/** The screen Swarm opens on, chosen once for every device. */
export async function fetchStartSurface(operatorToken: string): Promise<string> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/preferences/start-surface");
  return ((await response.json()) as { start_surface: string }).start_surface;
}

export async function setStartSurface(operatorToken: string, startSurface: string): Promise<string> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/preferences/start-surface", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ start_surface: startSurface }),
  });
  return ((await response.json()) as { start_surface: string }).start_surface;
}

export type NotificationSettings = { policy: NotificationPolicy; subscription_count: number; vapid_public_key: string };
export type QueenAutonomyLevel = "advisory" | "coordinate" | "local_execution";
export type QueenAutonomyPolicy = {
  at_hive: QueenAutonomyLevel;
  away: QueenAutonomyLevel;
  night_watch: QueenAutonomyLevel;
  /** The tiers this Hive's Apiary sets (ADR 0113): locked here, changed only by its Keeper. */
  set_by_apiary?: Partial<Record<"at_hive" | "away" | "night_watch", QueenAutonomyLevel | null>>;
};
export type QueenAutomationStatus = {
  enabled: boolean;
  state: "idle" | "queued" | "delivering" | "running" | "completed" | "uncertain";
  run_id: string | null;
  trigger: "actionable_work" | "manual" | null;
  actionable_count: number;
  attempts: number;
  requested_at: number | null;
  delivered_at: number | null;
  finished_at: number | null;
  outcome: "completed" | "needs_operator" | "no_action" | "incomplete" | null;
  queen_owned_count?: number | null;
  waiting_reason: string | null;
};
export type RecoveryQueueItem = {
  attention_id: string;
  task_id: string;
  worker_id: string;
  session_id: string;
  task_revision: number;
  observed_at: number;
  reason: string;
  state: "needs_queen_check" | "awaiting_delivery" | "verify_worker_response" | "delivery_needs_recovery" | "observation_unavailable";
  delivery: { message_id: string; state: string; updated_at: number } | null;
  last_assessment: { reason: string; source: string } | null;
};
export type RecoveryQueueSnapshot = { items: RecoveryQueueItem[]; truncated: boolean };

export type QueenReviewQueueSnapshot = {
  checked_at: number;
  truncated: boolean;
  items: {
    task: Task;
    previous_assessment: {
      assessment: { kind: "operator_deferral" | "external_condition" | "insufficient_evidence"; condition: string; evidence: string; source: string };
      recorded_at: number;
      status: "covered_for_current_run" | "fresh_external_check_required" | "evidence_changed" | "no_active_review" | "insufficient_evidence";
    } | null;
  }[];
};

export type CoordinatorStatus = {
  /** Additive mixed-build field; absence is unavailable, not proof of no recovery work. */
  recovery?: RecoveryQueueSnapshot;
  /** Queue UI owns the unavailable fallback until supported APIs provide this. */
  review_queue?: QueenReviewQueueSnapshot | null;
  completed_actions: number;
  queen_calls_avoided: number;
  uncertain_actions: number;
  queued_actions: number;
  stale_attention_actions: number;
  worker_exit_attention_actions: number;
  unstarted_attention_actions: number;
  last_action_at: number | null;
  automatic_start_admission: "allowed" | "deferred_advisory" | "deferred_critical" | "deferred_unavailable";
  automatic_start_batch_limit: number;
  /** What the coordinator is holding, once it has been true long enough to say. */
  held: HeldDelivery[];
  /** Blocks past the twelve hours the operator asked to hear about directly. */
  blocked_escalations?: BlockedEscalation[];
  /**
   * Finished work that nothing has settled, and why each one waits.
   *
   * NAMED FOR ITS SUBJECT rather than called "unverified", because that word
   * covers four different populations and picking the wrong one is how this
   * design started: a count of 49 that was really 31. This is work in review
   * carrying neither a deployment nor an approved exemption — everything the
   * coordinator can settle is already gone before this is computed.
   */
  unsettled_review?: UnsettledReview[];
  /**
   * Briefings queued and not yet handed over, with what each waits on.
   *
   * NOT AN ATTENTION ITEM, and that is measured rather than assumed. Every hold
   * reason is a queue behaving correctly — the worker is on something else, an
   * earlier task is ahead of it, or a person is typing in that terminal — and
   * they clear themselves: two on this Hive went to zero within minutes with
   * nothing done about them. Counting self-resolving states in "Needs you"
   * teaches the operator to distrust the badge, which is the one thing it
   * cannot afford.
   *
   * Shown anyway, because the server computed them and nothing rendered them:
   * a briefing held for hours means the task ahead of it never moved, and that
   * is a stall wearing a healthy label.
   */
  held_briefings?: HeldBriefing[];
  /**
   * What blocked work is waiting for the operator to DO (ADR 0119). Each is a
   * Needs you item with Done, because nothing moves until they act.
   */
  operator_waits?: OperatorWait[];
};
/**
 * A blocked task waiting on the operator to do something (ADR 0119), or a
 * wait off the board that three Rechecks found unanswered (ADR 0221).
 */
export type OperatorWait = {
  task_id: string;
  task_title: string;
  /** The worker that holds the task. */
  worker_name: string | null;
  /**
   * The worker that asked: whoever blocked the task, else its holder, else
   * whoever filed it. Absent when the operator filed it, and for Queen's own.
   */
  asked_by?: { worker_id: string; name: string };
  needs: string;
  /**
   * What else the worker wrote when it blocked: where, how and why (ADR 0255).
   * Absent when it wrote only the wait's own lines.
   */
  details?: string;
  /**
   * The pending card this wait has joined (ADR 0255). Needs you shows the
   * wait on that card, whose answer answers it, not as an item of its own.
   */
  asked_on?: string;
  /** When the action was named, or when the silent wait began. */
  waiting_since: number;
  /** Present for a silent wait: who has not answered, and in how many Rechecks. */
  silence?: { party: string; rechecks: number };
  /**
   * Present for a draft or review Queen has left untouched past her limit
   * (ADR 0249). `waiting_since` is when it was last hers afresh. Nothing is
   * owed by the operator: it goes once she touches it or it moves.
   */
  queen_late?: { state: "draft" | "review"; due_at: number };
};
export type UnsettledReview = {
  task_id: string;
  title: string;
  workspace: string;
  /**
   * Whose work this is — the operator's first question about waiting work.
   *
   * "Unassigned" when the task names no worker, or names one since archived.
   */
  worker_name: string;
  /**
   * Which state this row is in, as a stable label rather than prose:
   * "claim_unapproved", "code_no_deployment", "docs_off_default_branch",
   * "nothing_reported", "report_unsettled", "scope_crossed",
   * "scope_unreadable" or "settling".
   *
   * The card chips this and says `reason` once, because seven of eleven rows
   * carried the same forty-eight character sentence and it drowned the titles.
   */
  kind: string;
  /** Why a person is needed, derived from what the task recorded. */
  reason: string;
  /** When the work was filed. The only field on this row that carries age. */
  created_at: number;
};

export type HeldBriefing = {
  task_id: string;
  title: string;
  worker_id: string;
  worker_name: string;
  queued_at: number;
  queued_at_is_lower_bound?: boolean;
  /** Operator engagement, active work, queue order, or experimental_during_night_watch. */
  reason: string;
  /**
   * The Active or earlier Ready task responsible for this hold.
   *
   * Without it "waiting its turn" is unfalsifiable — sixteen briefings reported
   * it at once on 2026-08-24 and named nothing to go and look at.
   */
  blocked_by?: string | null;
  /** Exact Active/earlier Ready task selected for this hold; absent on older APIs. */
  blocking_task_id?: string | null;
  /** Historical prompt observation fenced to this dispatch; absent on older APIs. */
  last_delivery_check?: string | null;
};
export type HeldDelivery = {
  /**
   * "delivery_held_open_prompt", "delivery_held_unsent_text" or
   * "wake_uncertain" need distinct terminal remedies. "wake_not_admitted"
   * is a start-policy hold, not an unanswered question. Unknown kinds must
   * display their supplied reason without inventing a terminal action.
   */
  kind: string;
  subject: string;
  worker_name: string | null;
  reason: string;
  first_observed_at: number;
  last_observed_at?: number;
  observations: number;
};
export type ControlRoomEvent = { sequence: number; hive_id: string; kind: ControlRoomEventKind; occurred_at: number };
export type ControlRoomEventPage = { events: ControlRoomEvent[]; next_cursor: number; reset_required: boolean };
export type TerminalHostStatus = {
  protocol_version: number;
  host_version: string;
  host_build_id?: string | null;
  draining: boolean;
  running_sessions: number;
  retained_sessions: number;
  resources?: ProcessResources | null;
};
export type WorkerEngineMaintenanceResult = {
  previous_version: string;
  current_version: string;
  stopped_sessions: number;
  restarted_workers: number;
};
export type DevelopmentRuntime = {
  enabled: boolean;
  version: string;
  state: "disabled" | "idle" | "requested" | "building" | "failed" | "ready" | "deferred" | "source_mismatch"
    /** Progress stopped, or the paths it reports progress to do not exist. */
    | "stalled" | "unavailable";
  reload_available: boolean;
  deployed_source_revision?: string | null;
  source_revision: string | null;
  source_dirty: boolean;
  /** Whether the running revision exists on a remote, and so survives losing this machine. */
  deployed_source_published: boolean;
  /**
   * Whether the worker engine is behind the running API.
   *
   * A reload deliberately does NOT restart the terminal host — that is what
   * stops it killing every worker's terminal mid-turn — so a reload can leave
   * the engine behind. null means the host could not be asked, which is a
   * different claim from being up to date.
   */
  worker_engine_update_required?: boolean | null;
  /**
   * How many worker sessions are running, from the same host snapshot.
   *
   * A plain count. The card phrases what it costs; this only says how many there
   * are, so the number cannot drift from the flag it is shown beside.
   */
  running_worker_sessions?: number | null;
  /**
   * Whether the checkout changes the terminal-host protocol.
   *
   * A reload CANNOT install this. It leaves the terminal host running on
   * purpose — that is what keeps worker terminals alive across a reload — so a
   * new protocol needs both processes swapped together, which stops every
   * worker. That makes it a decision about timing, and the operator cannot make
   * it if nothing says it is pending.
   */
  protocol_migration_required?: boolean | null;
  prepared_migration_version?: string | null;
  /** Which step failed: "build", "install", "protocol-change", or absent. */
  failure_reason?: string | null;
  /** The failing step's own last words, one bounded line. */
  failure_detail?: string | null;
  /**
   * The last time this Hive tried to replace its worker engine.
   *
   * Absent means it never has, or the store could not be read. Neither is a
   * claim that the last one went well.
   */
  last_worker_engine_update?: WorkerEngineUpdateAttempt | null;
  /**
   * Whether a waiting worker engine update applies by itself, why it has not
   * yet, and whom the last update stopped (ADR 0156). Absent when the store
   * could not be read, which is not a claim that it is off.
   */
  worker_engine_auto_update?: WorkerEngineAutoUpdateView | null;
};

/** Why a waiting worker engine update has not applied itself (ADR 0156). */
export type EngineUpdateRefusal = {
  reason: string;
  /** The worker whose session held it up, when one did. */
  worker?: string | null;
  /** How many sessions the engine counted as busy, when that held it up. */
  count?: number | null;
  /** Since when this same reason has held it up. */
  since: number;
};

/** A worker an engine update stopped, and whether it is back. */
export type StoppedWorker = { name: string; status: "back" | "returning" | "needs_you" };

/** A worker Swarm restarts, or restarted, alone while an update waits (ADR 0161). */
export type WorkerRestart = { worker: string; at: number };

/**
 * A session the engine refused, and what Swarm does about it (ADR 0162):
 * restarts it at the next check, or leaves it because the worker is in use,
 * does not read as resting, or was already restarted for this update. No
 * `swarm` for a refusal a restart would not clear.
 */
export type EngineHolder = {
  worker?: string | null;
  reason: string;
  swarm?: "stops_with_update" | "in_use" | "not_resting" | "typed" | "already_restarted" | null;
};

export type WorkerEngineAutoUpdateView = {
  enabled: boolean;
  /** Since when an engine update has waited, from the first build that was not applied. */
  waiting_since?: number | null;
  refusal?: EngineUpdateRefusal | null;
  /** Every worker the engine's last answer refused, and what Swarm does about each. */
  holders?: EngineHolder[];
  /** Workers Swarm stopped itself for this update, though the engine could not vouch for them. */
  restarted?: WorkerRestart[];
  last_update_workers: StoppedWorker[];
};

/**
 * One recorded engine-update attempt.
 *
 * `outcome: null` means started and never heard from again — which is what a
 * protocol migration looks like when it replaces Swarm itself, and is NOT a
 * success. The row is written before any worker is stopped precisely so this
 * case can be recorded at all.
 */
export type WorkerEngineUpdateAttempt = {
  id: string;
  started_at: number;
  from_version: string;
  to_version: string;
  to_protocol?: number | null;
  /**
   * `null` means nobody counted.
   *
   * An observed swap learns the engine moved and cannot know what it cost; 0
   * would say it cost nothing, which is a claim rather than a silence.
   */
  stopped_sessions?: number | null;
  /**
   * Whether anybody asked for this.
   *
   * "automatic" is Swarm replacing the engine on its own — a timer swaps it
   * whenever no session reports mid-turn. That is the common case and the one
   * worth saying out loud.
   */
  initiated?: "operator" | "automatic";
  outcome?: "succeeded" | "timed_out" | "failed" | null;
  detail: string;
  finished_at?: number | null;
};
/** One release the origin currently offers. Absent from the manifest means withdrawn. */
export type ReleaseOffer = {
  version: string;
  protocol: string;
  artifact_url: string;
  artifact_sha256: string;
  artifact_bytes: number;
  worker_engine_build_id: string;
  notes_url: string | null;
};
export type ReleaseStatus = {
  /** False when this build has no verifying key or no origin: the path is inert, not broken. */
  available: boolean;
  /** "unset" is a Hive nobody asked, which is not the same as one that said no. */
  mode: "unset" | "off" | "daily";
  /** Whether an ordinary release installs itself once every worker is idle or the operator is away (ADR 0110, ADR 0167), as in effect. */
  auto_install: boolean;
  /** Whether this Hive's Apiary requires `auto_install`, which locks it here (ADR 0113). */
  auto_install_required_by_apiary: boolean;
  current_version: string;
  development_build: boolean;
  last_checked_at: number | null;
  last_outcome: "offered" | "current" | "unreachable" | "rejected" | null;
  offer: ReleaseOffer | null;
  upgrade_available: boolean;
  /**
   * Whether the release carries a different worker engine. NOT "installing
   * stops your workers" — the install preserves the running terminal host and
   * the engine is swapped later, when sessions are idle.
   */
  carries_new_worker_engine: boolean;
  /**
   * Whether installing this release ends every worker session.
   *
   * `true` swaps the API and the engine together. `false` does not: once the
   * release is downloaded, that includes a newer protocol whose API still
   * drives the installed engine (ADR 0167). `null` means the Hive could not
   * tell — the host did not answer, or the offer carries no readable protocol,
   * and the card must say so rather than fall back to the reassuring sentence.
   */
  carries_protocol_change: boolean | null;
  /**
   * How an offer that swaps the engine gets swapped (ADR 0169): by itself once
   * every worker rests, by the operator's press, or by nothing, because a swap
   * of it stopped workers and did not finish. `null` for an offer that does
   * not swap the engine, or when the Hive cannot tell.
   */
  engine_swap: "waits_for_rest" | "waits_for_press" | "attempted" | null;
  /** Commits this working copy is ahead of the released tag; null when uncountable. */
  commits_ahead_of_release: number | null;
  downloaded_version: string | null;
  /** What the install unit last reported, so a failure is visible. */
  apply_state: "installing" | "installed" | "failed" | "refused" | "deferred" | null;
  /** Why it refused, when it did. */
  apply_reason: string | null;
  /** Which step it failed at, in the operator's vocabulary. */
  apply_step: string | null;
  /** What the failing bundle itself said, one bounded line. */
  apply_detail: string | null;
  /** What the failure left behind, read back rather than assumed. */
  apply_changed: "nothing" | "partial" | "unknown" | null;
};

export async function fetchReleaseStatus(operatorToken: string): Promise<ReleaseStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/release");
  return response.json() as Promise<ReleaseStatus>;
}

export async function setReleaseCheckMode(operatorToken: string, mode: "off" | "daily"): Promise<ReleaseStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/release", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ mode }),
  });
  return response.json() as Promise<ReleaseStatus>;
}

/** Turns this Hive's automatic install of ordinary releases on or off. */
export async function setReleaseAutoInstall(operatorToken: string, enabled: boolean): Promise<ReleaseStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/release/auto-install", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<ReleaseStatus>;
}

/** Whether answering in a worker's terminal may settle a Needs You item. */
export type NativeAnswerResolution = { enabled: boolean };

export async function fetchNativeAnswerResolution(operatorToken: string): Promise<NativeAnswerResolution> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/settings/native-answer-resolution");
  return response.json() as Promise<NativeAnswerResolution>;
}

/**
 * ⚠️ THIS WRITE NEEDS AN OPERATOR CREDENTIAL, not merely a local request.
 *
 * Workers run on this same machine, and the ordinary authorisation path trusts
 * a loopback request with no credential — so the server checks the credential
 * explicitly here. A 401 from this call is that rule working, not a bug.
 */
export async function setNativeAnswerResolution(
  operatorToken: string,
  enabled: boolean,
): Promise<NativeAnswerResolution> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/settings/native-answer-resolution", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<NativeAnswerResolution>;
}

export async function checkForRelease(operatorToken: string): Promise<ReleaseStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/release/check", { method: "POST" });
  return response.json() as Promise<ReleaseStatus>;
}

export async function downloadRelease(operatorToken: string): Promise<ReleaseStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/release/download", { method: "POST" });
  return response.json() as Promise<ReleaseStatus>;
}

export async function applyRelease(operatorToken: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/runtime/release/apply", { method: "POST" });
}

export type ResourcePressure = "normal" | "advisory" | "critical" | "unavailable";
export type RuntimeResources = {
  sampled_at: number;
  policy: { mode: "observe_only"; advisory_percent: number; critical_percent: number };
  api: ProcessResources & { pressure: ResourcePressure };
  terminal_host: ProcessResources & { pressure: ResourcePressure };
  machine?: MachineResources;
  daily_backup?: DailyBackupStatus;
  storage?: StorageObservation[];
};
export type StorageObservation = {
  scope: "system" | "temporary" | "database";
  total_bytes: number | null;
  available_bytes: number | null;
  pressure: ResourcePressure;
  advisory_available_bytes: number;
  critical_available_bytes: number;
};
export type DailyBackupStatus = { state: "not_reported" | "unavailable" | "failed" } | { state: "ready"; snapshot_day: string };
export type MachineResources = {
  memory_total_bytes: number | null;
  memory_available_bytes: number | null;
  memory_used_percent: number | null;
  swap_total_bytes: number | null;
  swap_used_bytes: number | null;
  swap_used_percent: number | null;
  load_average: [number, number, number] | null;
  logical_cpus: number | null;
  memory_pressure_avg10: number | null;
  cpu_pressure_avg10: number | null;
  io_pressure_avg10: number | null;
  /** Separate server-owned verdicts; absent on older runtimes, never inferred from CPU pressure. */
  memory_pressure?: ResourcePressure;
  memory_stall_pressure?: ResourcePressure;
  pressure: ResourcePressure;
};
export type HistoryDiagnostics = {
  retained_bytes: number;
  session_count: number;
  segment_count: number;
  dropped_records: number;
  dropped_bytes: number;
  recovered_truncated_bytes: number;
  recovered_corrupt_segments: number;
};
export type Apiary = {
  id: string;
  name: string;
  keeper_operator_id: string;
  shared_work_backend: "jira" | "native";
};
export type LocalApiaryContext = { mode: "personal" } | {
  mode: "federated";
  apiary: Apiary;
  local_role: "keeper" | "member";
};
export type ApiaryMember = {
  hive_id: string;
  hive_name: string;
  operator_id: string;
  operator_display_name: string;
  operator_email?: string | null;
  role: "keeper" | "member";
  is_local: boolean;
  /** When this Hive last reached the Keeper; only the Keeper knows, and only for members. */
  last_contact_at?: number | null;
  /** When this member's credential expires, as the Keeper holds it (ADR 0117). Keeper only. */
  credential_expires_at?: number | null;
};
export type StewardCapability =
  | "observe"
  | "assign"
  | "assist"
  | "takeover"
  | "manage_projects"
  | "manage_members";
export type Stewardship = {
  id: string;
  apiary_id: string;
  steward_operator_id: string;
  managed_hive_ids: string[];
  capabilities: StewardCapability[];
};
export type FederationStewardHiveObservation = {
  hive_id: string;
  ready_swarm_task_count: number;
  active_swarm_task_count: number;
  /** The Blocked lane only: waits on another task (ADR 0210, ADR 0240). */
  blocked_swarm_task_count: number;
  /** Waiting on a date. Absent from a Keeper before ADR 0210; one before ADR 0219 counted waits on others here too. */
  scheduled_swarm_task_count?: number;
  /** Waiting on a person: Queen, the operator, a decision or someone off the board (ADR 0219, ADR 0240). Absent from a Keeper before ADR 0219. */
  waiting_on_others_swarm_task_count?: number;
  review_swarm_task_count: number;
  active_jira_claim_count: number;
  last_shared_activity_at: number | null;
};
export type FederationStewardshipSnapshot = {
  schema_version: number;
  protocol_version: number;
  apiary_id: string;
  member_node_id: string;
  member_operator_id: string;
  stewardship: Stewardship | null;
  observations?: FederationStewardHiveObservation[];
  generated_at: number;
};
export type FederationStewardTaskCommand = {
  id: string;
  apiary_id: string;
  target_hive_id: string;
  title: string;
  description: string;
  priority: TaskPriority;
  created_at: number;
};
export type FederationStewardTaskReceipt = {
  command_id: string;
  outcome: "applied" | "rejected";
  stewardship_id: string | null;
  task: ApiaryTask | null;
  processed_at: number;
};
export type FederationStewardTaskAuditEntry = {
  command_id: string;
  member_hive_id: string;
  member_operator_id: string;
  target_hive_id: string;
  stewardship_id: string | null;
  task_id: string | null;
  title: string;
  priority: TaskPriority;
  outcome: "applied" | "rejected";
  processed_at: number;
};
export type FederationStewardTaskOutboxEntry = {
  command: FederationStewardTaskCommand;
  state: "queued" | "applied" | "rejected";
  attempt_count: number;
  last_attempt_at: number | null;
  receipt: FederationStewardTaskReceipt | null;
};
export type FederationStewardAssistState = "pending" | "accepted" | "declined";
export type FederationStewardAssistRequest = {
  id: string;
  apiary_id: string;
  source_hive_id: string;
  target_hive_id: string;
  message: string;
  state: FederationStewardAssistState;
  created_at: number;
  resolved_at: number | null;
};
export type FederationStewardAssistCommand = {
  id: string;
  apiary_id: string;
  action: { kind: "request"; target_hive_id: string; message: string }
    | { kind: "respond"; request_id: string; decision: FederationStewardAssistState };
  created_at: number;
};
export type FederationStewardAssistOutboxEntry = {
  command: FederationStewardAssistCommand;
  state: "queued" | "applied" | "rejected";
  attempt_count: number;
  last_attempt_at: number | null;
  receipt: {
    command_id: string;
    outcome: "applied" | "rejected";
    stewardship_id: string | null;
    request: FederationStewardAssistRequest | null;
    processed_at: number;
  } | null;
};
export type FederationStewardAssistLocalState = {
  incoming: FederationStewardAssistRequest[];
  sent?: FederationStewardAssistRequest[];
  outbox: FederationStewardAssistOutboxEntry[];
};
export type ApiarySharedWorkClaim = {
  id: string;
  apiary_id: string;
  project_id: string;
  issue_id: string;
  issue_key: string;
  home_node_id: string;
  home_hive_id: string;
  home_operator_id: string;
  state: "reserved" | "confirmed";
  reserved_at: number;
  reservation_expires_at: number;
  confirmed_at: number | null;
  released_at: null;
  project_key: string;
  project_name: string;
  home_hive_name: string;
  home_operator_display_name: string;
};
export type FederationHandoffTarget = {
  node_id: string;
  hive_id: string;
  hive_name: string;
  operator_id: string;
  operator_display_name: string;
};
export type FederationClaimHandoff = {
  id: string;
  apiary_id: string;
  claim_id: string;
  project_id: string;
  issue_id: string;
  issue_key: string;
  source_node_id: string;
  source_hive_id: string;
  source_operator_id: string;
  target_node_id: string;
  target_hive_id: string;
  target_operator_id: string;
  state: "offered" | "accepted" | "completed" | "declined" | "cancelled";
  reason: string | null;
  offered_at: number;
  accepted_at: number | null;
  completed_at: number | null;
  closed_at: number | null;
};
export type FederationSyncCondition =
  | "idle"
  | "current"
  | "offline"
  | "authentication_required"
  | "incompatible";
export type FederationSyncHealth = {
  condition: FederationSyncCondition;
  last_attempt_at: number | null;
  last_success_at: number | null;
  consecutive_failures: number;
  next_attempt_at: number | null;
  /** Which part of synchronization last failed, e.g. "project catalog". */
  failed_step?: string | null;
};
/** What Blocked shared work waits for (ADR 0119). The kind is open: a Hive
 *  on a later release may send one this page does not know. */
export type ApiaryTaskWait = {
  kind: string;
  needs: string;
  party?: string | null;
  resume_at?: number | null;
  /** The Hive whose operator must act, for an operator wait. */
  hive_id?: string | null;
};
export type ApiaryTask = {
  id: string;
  apiary_id: string;
  source: "swarm";
  title: string;
  description: string;
  priority: TaskPriority;
  state: TaskState;
  home_node_id: string | null;
  home_hive_id: string | null;
  revision: number;
  /** Absent unless Blocked and its home Hive said why. */
  wait?: ApiaryTaskWait | null;
  created_at: number;
  updated_at: number;
};
export type LocalApiaryTaskExecution = {
  apiary_task_id: string;
  local_task_id: string;
  worker_id: string;
  state: TaskState;
  created_at: number;
};
export type FederationTaskSyncStatus = {
  cursor: number;
  task_count: number;
  last_applied_at: number | null;
};
export type FederationTaskCommandOutcome = "applied" | "conflict" | "rejected";
export type FederationTaskOutboxState = "queued" | FederationTaskCommandOutcome;
export type FederationTaskOutboxEntry = {
  command: {
    id: string;
    apiary_id: string;
    task_id: string;
    expected_revision: number;
    kind: "claim" | "transition";
    target_state: TaskState | null;
    created_at: number;
  };
  state: FederationTaskOutboxState;
  attempt_count: number;
  last_attempt_at: number | null;
  receipt: { command_id: string; outcome: FederationTaskCommandOutcome; task_revision: number | null; processed_at: number } | null;
};
export type FederationTaskOutboxStatus = {
  queued_count: number;
  conflict_count: number;
  rejected_count: number;
  last_attempt_at: number | null;
};
export type FederationTransportReadiness = {
  configured: boolean;
  endpoint: string | null;
  reachability: "remote_https" | "local_only" | "unconfigured";
};
export type FederationCatalogReadiness = {
  acknowledgement: {
    apiary_id: string;
    policy_revision: number;
    promoted_project_catalog_digest: string;
    project_count: number;
    snapshot_issued_at: number;
    snapshot_expires_at: number;
    acknowledged_at: number;
  } | null;
  jira_connection: JiraConnectionState;
  projects: FederationProjectReadiness[];
  blockers: ("catalog_missing" | "catalog_stale" | "integration_not_ready" | "policy_revision_changed" | "project_access_not_ready")[];
};
export type ApiaryCollapseReadiness = {
  active_hive_count: number;
  pending_invitation_count: number;
  active_stewardship_count: number;
  open_cross_hive_work_count: number;
  departed_node_count: number;
};
export type FederationDepartureReadiness = {
  apiary_id: string;
  member_node_id: string;
  member_hive_id: string;
  active_jira_claim_count: number;
  open_swarm_task_count: number;
  active_stewardship_count: number;
  pending_task_command_count: number;
  pending_jira_claim_count: number;
};
export type ApiaryDepartureStatus = {
  state: "active" | "departing";
  readiness: FederationDepartureReadiness;
  keeper_reachable: boolean;
};
export type ApiaryJiraProject = {
  apiary_id: string;
  project_id: string;
  project_key: string;
  project_name: string;
  promoted_by_operator_id: string;
  promoted_at: number;
};
export type HiveConnectionCard = {
  payload: {
    schema_version: number;
    protocol_version: number;
    node_id: string;
    hive_id: string;
    hive_name: string;
    operator_id: string;
    operator_display_name: string;
    public_key: string;
    issued_at: number;
    expires_at: number;
  };
  signature: string;
};
export type ApiaryHiveCandidate = {
  apiary_id: string;
  node_id: string;
  hive_id: string;
  hive_name: string;
  operator_id: string;
  operator_display_name: string;
  public_key: string;
  card_issued_at: number;
  card_expires_at: number;
  pinned_by_operator_id: string;
  pinned_at: number;
  last_verified_at: number;
  invitation_pending?: boolean;
};
export type ApiaryInvitationBundle = {
  keeper_connection_card: HiveConnectionCard;
  invitation: {
    payload: {
      schema_version: number;
      protocol_version: number;
      invitation_id: string;
      apiary_id: string;
      apiary_name: string;
      shared_work_backend: "jira" | "native";
      required_policy_revision: number;
      promoted_project_catalog_digest: string;
      keeper_node_id: string;
      keeper_hive_id: string;
      keeper_operator_id: string;
      invited_node_id: string;
      invited_hive_id: string;
      invited_operator_id: string;
      keeper_endpoint: string;
      issued_at: number;
      expires_at: number;
      nonce: string;
    };
    signature: string;
  };
  promoted_projects: FederationProjectManifestEntry[];
  one_time_secret: string;
};
export type ApiaryJoinLinkState = "open" | "awaiting_approval" | "approved" | "invitation_issued" | "revoked" | "expired";
export type ApiaryJoinLink = {
  id: string;
  apiary_id: string;
  apiary_name: string;
  keeper_endpoint: string;
  state: ApiaryJoinLinkState;
  candidate: ApiaryHiveCandidate | null;
  membership_confirmed?: boolean;
  issued_at: number;
  expires_at: number;
};
export type ApiaryJoinLinkBundle = {
  link: ApiaryJoinLink;
  one_time_secret: string;
  enrollment_offer?: ApiaryEnrollmentOffer;
};
export type ApiaryEnrollmentOffer = {
  payload: {
    schema_version: number;
    link_id: string;
    apiary_id: string;
    apiary_name: string;
    keeper_endpoint: string;
    keeper: HiveConnectionCard;
    policy_revision: number;
    management_terms_version: number;
    issued_at: number;
    expires_at: number;
  };
  signature: string;
};
export type ApiaryKeeperLink = {
  link_id: string;
  keeper_endpoint: string;
  apiary_name: string | null;
  state: ApiaryJoinLinkState;
  created_at: number;
  updated_at: number;
  expires_at: number | null;
};
export type ApiaryKeeperJoinCapability = {
  link_id: string;
  keeper_endpoint: string;
  secret: string;
  enrollment_offer?: ApiaryEnrollmentOffer;
};
export type ApiaryKeeperLinkPoll = {
  link: ApiaryJoinLink;
  invitation_received: boolean;
};
export type FederationProjectManifestEntry = {
  project_id: string;
  project_key: string;
  project_name: string;
};
export type FederationJoinInvitation = {
  invitation_id: string;
  apiary_id: string;
  apiary_name: string;
  shared_work_backend: "jira" | "native";
  required_policy_revision: number;
  promoted_project_catalog_digest: string;
  promoted_projects: FederationProjectManifestEntry[];
  keeper_node_id: string;
  keeper_hive_id: string;
  keeper_hive_name: string;
  keeper_operator_id: string;
  keeper_operator_display_name: string;
  keeper_endpoint: string;
  state: "keeper_pinned" | "policy_accepted" | "submitted" | "consumed" | "revoked" | "expired";
  imported_at: number;
  expires_at: number;
};
export type FederationProjectReadiness = {
  project: FederationProjectManifestEntry;
  binding_id: string | null;
  access_verified: boolean;
  workflow_mapped: boolean;
};
export type ApiaryJoinBlocker =
  | "hive_already_federated"
  | "invitation_required"
  | "invitation_expired"
  | "identity_not_verified"
  | "integration_not_ready"
  | "project_access_not_ready"
  | "policy_not_accepted"
  | "protocol_mismatch";
export type FederationJoinInvitationOverview = FederationJoinInvitation & {
  readiness: {
    jira_connection: JiraConnectionState;
    projects: FederationProjectReadiness[];
    blockers: ApiaryJoinBlocker[];
  };
  readiness_compatibility_fallback?: true;
};
export type HiveIdentity = {
  operator: { id: string; display_name: string };
  hive: { id: string; name: string; operator_id: string; apiary_id: string | null };
  apiary_context?: LocalApiaryContext;
};
export type DogfoodReport = {
  id: string;
  expectation: string;
  observation: string;
  diagnostic_bundle: string;
  attachment_name: string | null;
  created_at: number;
  /** Where it went, if anywhere. Null means it is on this Hive and nowhere else. */
  github_issue_url?: string | null;
};
/** One question in an interview-shaped decision request. */
export type DecisionQuestion = {
  header: string;
  question: string;
  options: string[];
  option_descriptions?: Record<string, string>;
  multi_select?: boolean;
};

/** Why an answer typed in a worker's terminal could not settle this question. */
export type NativeAnswerRefusal =
  | "unverified"
  | "ambiguous"
  | "no_longer_applicable"
  | "conflicting"
  | "never_completed";

export type DecisionRequest = {
  /**
   * An answer Swarm saw in a terminal and could not use.
   *
   * Absent means no answer has been refused — NOT that one was accepted. An
   * accepted answer resolves the question and it leaves this inbox.
   */
  refused_native_answer?: { reason: NativeAnswerRefusal; seen_at: number } | null;
  /**
   * Whether answering this in the asking worker's terminal can settle it.
   *
   * Absent or false means it cannot, and false is the safe direction: an item
   * that wrongly invites a terminal answer sends the operator somewhere that
   * cannot work, which is the failure this exists to stop.
   */
  terminal_answerable?: boolean;
  /** Images the operator sent with the answer or a question (ADR 0174). */
  images?: DecisionImage[];
  /** Compact server-owned facts; history text is fetched only on demand. */
  clarification?: {
    round_count: number;
    waiting_clarification_id: string | null;
    delivery_state: DecisionClarification["delivery_state"] | null;
    latest_reply_at: number | null;
    latest_reply_id?: string | null;
    next_move: "operator" | "requester" | "none";
  } | null;
  id: string;
  hive_id: string;
  requesting_worker_id: string;
  task_id: string | null;
  /** Shared blockers, not additional command authorization. */
  linked_tasks?: { task_id: string; decision_id: string; reason: string; created_at: number }[];
  kind: "input" | "approval" | "credentials" | "conflict" | "help";
  urgency: "normal" | "time_sensitive";
  title: string;
  /** What the operator is deciding, in one or two sentences. */
  summary?: string;
  reason: string;
  risk: string;
  evidence: string;
  suggested_action: string;
  allowed_actions: string[];
  /**
   * The one command this request asks to be allowed to run.
   *
   * Present means one of the buttons grants permission to run it. The operator
   * must be able to READ it before pressing that button — a grant you cannot
   * read is worse than no grant mechanism at all.
   */
  requested_command?: string | null;
  /**
   * The local script the command runs, hashed when the request was filed. The
   * grant lets the command run only while the file still has this hash.
   */
  requested_script?: { path: string; sha256: string } | null;
  /**
   * Present only when Swarm filed this itself, because Claude's auto mode
   * refused the command after the operator approved something on the task
   * (ADR 0130). A worker cannot set it, so the card can say who asked.
   */
  command_refusal?: { reason: string; follows_decision_id: string } | null;
  /** On a card that records an order: what the operator said, and the wording a press saves (ADR 0354). */
  order?: { said?: string | null; saved: string } | null;
  /** Non-empty makes this an interview: answered by answering, not by a button. */
  questions?: DecisionQuestion[];
  deadline: number | null;
  state: "pending" | "resolved" | "withdrawn";
  withdrawn_at?: number | null;
  withdrawn_by_worker_id?: string | null;
  withdrawal_reason?: string | null;
  resolution_action: string | null;
  /** The operator's answers, keyed by question header. Empty for a ruling. */
  resolution_answers?: Record<string, string[]>;
  resolution_note: string;
  resolved_by_operator_id: string | null;
  /**
   * Which of the operator's reasons the asking worker said apply to its
   * command (ADR 0158). Empty says none; absent says nothing.
   */
  operator_reasons?: ("credentials" | "permissions" | "spend_over_25_usd" | "irreversible_delete")[] | null;
  /** Queen granted this command card, not the operator (ADR 0158). */
  granted_by_queen?: string | null;
  /** Why Queen handed this card to the operator instead of granting it. */
  queen_handoff_reason?: string | null;
  /**
   * Pending and Queen's to grant right now, so it is not in the operator's
   * Needs you. They can still answer it themselves.
   */
  awaiting_queen?: boolean;
  created_at: number;
  updated_at: number;
  resolved_at: number | null;
  delivery_state: "queued" | "dispatching" | "delivered" | "uncertain" | null;
};

export async function fetchControlRoomEvents(
  operatorToken: string,
  after: number,
  signal?: AbortSignal,
): Promise<ControlRoomEventPage> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/control-room/events?after=${encodeURIComponent(String(after))}`,
    { signal },
  );
  return response.json() as Promise<ControlRoomEventPage>;
}

export async function fetchNotificationSettings(operatorToken: string, signal?: AbortSignal): Promise<NotificationSettings> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/notifications/settings", { signal });
  return response.json() as Promise<NotificationSettings>;
}

/**
 * Tells the Hive the operator is looking at Needs you right now.
 *
 * The watermark this advances is what stops every push notification firing for
 * the standing queue the moment they step away. So it must be called while the
 * queue is genuinely ON SCREEN — never from a background poll, which would mark
 * work seen that nobody read and silence the queue for good.
 *
 * Failure is ignored on purpose. Not recording a look means at worst one extra
 * notification; surfacing an error here would put a banner over the queue they
 * came to read.
 */
export async function recordAttentionSeen(operatorToken: string): Promise<void> {
  try {
    await authenticatedFetch(operatorToken, "/api/v1/notifications/seen", { method: "POST" });
  } catch {
    // Nothing useful to tell them, and nothing broken from their side.
  }
}

export async function setNotificationPolicy(
  operatorToken: string,
  policy: NotificationPolicy,
): Promise<NotificationSettings> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/notifications/settings", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ policy }),
  });
  return response.json() as Promise<NotificationSettings>;
}

export async function saveNotificationSubscription(
  operatorToken: string,
  deviceId: string,
  input: { device_class: PresenceDeviceClass; endpoint: string; keys: { p256dh: string; auth: string } },
): Promise<NotificationSettings> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/notifications/subscriptions/${encodeURIComponent(deviceId)}`,
    { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(input) },
  );
  return response.json() as Promise<NotificationSettings>;
}

export async function removeNotificationSubscription(
  operatorToken: string,
  deviceId: string,
): Promise<NotificationSettings> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/notifications/subscriptions/${encodeURIComponent(deviceId)}`,
    { method: "DELETE" },
  );
  return response.json() as Promise<NotificationSettings>;
}

export async function sendTestNotification(operatorToken: string, deviceId: string): Promise<NotificationSettings> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/notifications/subscriptions/${encodeURIComponent(deviceId)}/test`,
    { method: "POST" },
  );
  return response.json() as Promise<NotificationSettings>;
}
export async function fetchTerminalHostStatus(operatorToken: string, signal?: AbortSignal): Promise<TerminalHostStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/terminal-host", signal ? { signal } : undefined);
  const payload = (await response.json()) as { type: "host_status"; status: TerminalHostStatus };
  return payload.status;
}

/** An outside tool connected to this Hive through MCP. */
export type Connection = {
  id: string;
  name: string;
  connected_at: number;
  last_seen_at: number;
};

export async function fetchConnections(operatorToken: string): Promise<Connection[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/connections");
  const payload = (await response.json()) as { connections: Connection[] };
  return Array.isArray(payload.connections) ? payload.connections : [];
}

export async function revokeConnection(operatorToken: string, id: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/connections/${id}`, { method: "DELETE" });
}

export async function fetchRuntimeResources(operatorToken: string, signal?: AbortSignal): Promise<RuntimeResources> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/resources", signal ? { signal } : undefined);
  return response.json() as Promise<RuntimeResources>;
}

export async function fetchHistoryDiagnostics(operatorToken: string, signal?: AbortSignal): Promise<HistoryDiagnostics | null> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/terminal/history/diagnostics", signal ? { signal } : undefined);
  const payload = (await response.json()) as { type: "history_diagnostics"; diagnostics: HistoryDiagnostics | null };
  return payload.diagnostics;
}

export async function fetchHive(operatorToken: string, signal?: AbortSignal): Promise<HiveIdentity> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/hive", { signal });
  return response.json() as Promise<HiveIdentity>;
}

export type PublicHiveProfile = {
  hive_name: string;
  operator_display_name: string;
  contact_email: string | null;
};

export type LocalPublicHiveProfile = { revision: number; profile: PublicHiveProfile };

export async function fetchPublicHiveProfile(operatorToken: string, signal?: AbortSignal): Promise<LocalPublicHiveProfile> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/hive/public-profile", { signal });
  return response.json() as Promise<LocalPublicHiveProfile>;
}

export async function saveJoinPublicProfile(operatorToken: string, profile: PublicHiveProfile): Promise<LocalPublicHiveProfile> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/hive/join-profile", {
    method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(profile),
  });
  return response.json() as Promise<LocalPublicHiveProfile>;
}

export async function savePublicHiveProfile(operatorToken: string, profile: PublicHiveProfile): Promise<LocalPublicHiveProfile> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/hive/public-profile", {
    method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(profile),
  });
  return response.json() as Promise<LocalPublicHiveProfile>;
}

export async function renameHive(operatorToken: string, name: string): Promise<HiveIdentity> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/hive", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name }),
  });
  return response.json() as Promise<HiveIdentity>;
}

export async function createApiary(
  operatorToken: string,
  name: string,
  sharedWorkBackend: "jira",
): Promise<LocalApiaryContext> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, shared_work_backend: sharedWorkBackend }),
  });
  return response.json() as Promise<LocalApiaryContext>;
}

export async function renameApiary(
  operatorToken: string,
  name: string,
): Promise<LocalApiaryContext> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name }),
  });
  return response.json() as Promise<LocalApiaryContext>;
}

export type ApiaryDirectory = { revision: number; issued_at: number; expires_at: number };

export async function requestApiarySyncRetry(operatorToken: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/apiary/sync-retry", { method: "POST" });
}

export async function fetchApiaryDirectory(operatorToken: string, signal?: AbortSignal): Promise<ApiaryDirectory | null> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/directory", { signal });
  const directory = await response.json() as ApiaryDirectory | null;
  if (directory !== null && (!Number.isSafeInteger(directory.revision) || directory.revision < 1
    || !Number.isFinite(directory.issued_at) || !Number.isFinite(directory.expires_at))) {
    throw new Error("Directory status was not readable.");
  }
  return directory;
}

export async function fetchApiaryMembers(operatorToken: string, signal?: AbortSignal): Promise<ApiaryMember[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/members", { signal });
  return response.json() as Promise<ApiaryMember[]>;
}

export async function fetchApiaryStewardships(operatorToken: string, signal?: AbortSignal): Promise<Stewardship[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/stewardships", { signal });
  return response.json() as Promise<Stewardship[]>;
}

export async function fetchApiaryStewardTaskAudit(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<FederationStewardTaskAuditEntry[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/steward-task-audit", { signal });
  return response.json() as Promise<FederationStewardTaskAuditEntry[]>;
}

export async function setApiaryStewardship(
  operatorToken: string,
  stewardOperatorId: string,
  managedHiveIds: string[],
  capabilities: StewardCapability[],
): Promise<Stewardship> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/stewardships/by-operator/${encodeURIComponent(stewardOperatorId)}`,
    {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ managed_hive_ids: managedHiveIds, capabilities }),
    },
  );
  return response.json() as Promise<Stewardship>;
}

export async function revokeApiaryStewardship(
  operatorToken: string,
  stewardshipId: string,
): Promise<void> {
  await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/stewardships/${encodeURIComponent(stewardshipId)}`,
    { method: "DELETE" },
  );
}

export async function fetchApiarySharedWork(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<ApiarySharedWorkClaim[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/shared-work", { signal });
  return response.json() as Promise<ApiarySharedWorkClaim[]>;
}

export async function fetchApiaryHandoffTargets(operatorToken: string, signal?: AbortSignal): Promise<FederationHandoffTarget[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/handoff-targets", { signal });
  return response.json() as Promise<FederationHandoffTarget[]>;
}

export async function fetchApiaryClaimHandoffs(operatorToken: string, signal?: AbortSignal): Promise<FederationClaimHandoff[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/handoffs", { signal });
  return response.json() as Promise<FederationClaimHandoff[]>;
}

export async function offerApiaryClaimHandoff(
  operatorToken: string,
  claimId: string,
  targetNodeId: string,
  reason: string,
): Promise<FederationClaimHandoff> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/claims/${encodeURIComponent(claimId)}/handoffs`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ target_node_id: targetNodeId, reason: reason.trim() || null }),
  });
  return response.json() as Promise<FederationClaimHandoff>;
}

export async function acceptApiaryClaimHandoff(operatorToken: string, handoffId: string): Promise<FederationClaimHandoff> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/handoffs/${encodeURIComponent(handoffId)}/acceptance`, { method: "POST" });
  return response.json() as Promise<FederationClaimHandoff>;
}

export async function declineApiaryClaimHandoff(operatorToken: string, handoffId: string): Promise<FederationClaimHandoff> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/handoffs/${encodeURIComponent(handoffId)}/decline`, { method: "POST" });
  return response.json() as Promise<FederationClaimHandoff>;
}

export async function cancelApiaryClaimHandoff(operatorToken: string, handoffId: string): Promise<FederationClaimHandoff> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/handoffs/${encodeURIComponent(handoffId)}`, { method: "DELETE" });
  return response.json() as Promise<FederationClaimHandoff>;
}

/** Why someone may watch a Hive. Breadth only — it never varies the depth. */
export type WatchAuthority = "keeper" | { steward: string };

export type ApiaryWatch = {
  id: string;
  apiary_id: string;
  /** Who is watching. Shown to the watched operator while it is open. */
  watcher_operator_id: string;
  target_hive_id: string;
  authority: WatchAuthority;
  state: "requested" | "active" | "ended";
  requested_at: number;
  acknowledged_at: number | null;
  expires_at: number;
  ended_at: number | null;
};

/** Who is watching THIS Hive right now, read from its own local mirror. */
export async function fetchWatchedBy(operatorToken: string, signal?: AbortSignal): Promise<ApiaryWatch[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/watched-by", { signal });
  return response.json() as Promise<ApiaryWatch[]>;
}

export type TakeoverLease = TakeoverAuditEntry["lease"];

/** The single-use ticket a browser needs to open a takeover control channel. */
export async function requestTakeoverControlGrant(operatorToken: string, leaseId: string): Promise<{ grant: string; websocket_path: string }> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/takeovers/${encodeURIComponent(leaseId)}/control-grant`, { method: "POST" });
  return response.json() as Promise<{ grant: string; websocket_path: string }>;
}

export type TakeoverStatus = {
  /** Takeovers being done TO this Hive, right now. */
  holding_me: TakeoverLease[];
  /** Takeovers this operator holds over other Hives. */
  held_by_me: TakeoverLease[];
};

export async function fetchTakeoverStatus(operatorToken: string, signal?: AbortSignal): Promise<TakeoverStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/takeovers", { signal });
  return response.json() as Promise<TakeoverStatus>;
}

export async function openApiaryTakeover(operatorToken: string, targetHiveId: string, reason: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/apiary/takeovers", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ target_hive_id: targetHiveId, reason }),
  });
}

/**
 * Ends a takeover this Hive holds.
 *
 * ⚠️ NOT `reclaimApiaryTakeover`, WHICH IS THE OTHER DIRECTION. That one is the
 * person at the target keyboard taking their own machine back, and needs a
 * reason. This is the Keeper letting go of something it holds — until it
 * existed, closing the window left the lease open, the target kept saying
 * someone else was controlling it, and every later takeover of that Hive was
 * refused because a Hive may hold only one open lease.
 */
export async function releaseApiaryTakeover(operatorToken: string, leaseId: string): Promise<void> {
  await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/takeovers/${encodeURIComponent(leaseId)}`,
    { method: "DELETE" },
  );
}

/** The local operator taking their machine back. Takes effect here at once. */
export async function reclaimApiaryTakeover(operatorToken: string, leaseId: string, reason: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/apiary/takeovers/${encodeURIComponent(leaseId)}/reclaim`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ reason }),
  });
}

/** One takeover, as the Apiary shows it. */
export type TakeoverAuditEntry = {
  lease: {
    id: string;
    apiary_id: string;
    source_hive_id: string;
    target_hive_id: string;
    source_operator_id: string;
    /** Null means Keeper's own authority rather than a stewardship. */
    stewardship_id: string | null;
    reason: string;
    state: "requested" | "active" | "released" | "reclaimed" | "expired";
    revision: number;
    requested_at: number;
    acknowledged_at: number | null;
    expires_at: number;
    ended_at: number | null;
  };
  /** The local operator's account of taking their machine back. */
  reclaim_reason: string | null;
};

export async function fetchTakeoverAudit(operatorToken: string, signal?: AbortSignal): Promise<TakeoverAuditEntry[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/takeover-audit", { signal });
  return response.json() as Promise<TakeoverAuditEntry[]>;
}

/** Opens a live window into a member Hive. */
export async function openApiaryWatch(operatorToken: string, targetHiveId: string): Promise<ApiaryWatch> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/watches", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ target_hive_id: targetHiveId }),
  });
  return response.json() as Promise<ApiaryWatch>;
}

/** Ends a watch from the watched Hive's own side. */
/** Keeps a watch open; it lapses on its own unless this keeps arriving. */
export async function renewApiaryWatch(operatorToken: string, watchId: string): Promise<ApiaryWatch> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/watches/${encodeURIComponent(watchId)}/renewal`, { method: "POST" });
  return response.json() as Promise<ApiaryWatch>;
}

export async function endApiaryWatch(operatorToken: string, watchId: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/apiary/watches/${encodeURIComponent(watchId)}`, { method: "DELETE" });
}

/** Where a Hive stands against the release the Apiary expects. */
export type FleetVersionStanding = "current" | "development" | "behind_within_grace" | "behind" | "schema_behind" | "unreadable" | "unknown";

export type FleetHiveVersion = {
  hive_id: string;
  node_id: string;
  swarm_version: string;
  database_schema_version: number;
  observed_at: number;
  standing: FleetVersionStanding;
  /** Whether this Hive is raised rather than merely listed. */
  raises: boolean;
  /** Whether its release says why its shared work is blocked (ADR 0119). */
  reports_task_waits: boolean;
};

export type FleetVersions = {
  /** Null when no release check has ever returned an offer; nothing can be called behind. */
  expected_release: string | null;
  expected_release_first_seen_at: number | null;
  expected_schema_version: number;
  hives: FleetHiveVersion[];
};

/** One setting an Apiary requires of every Hive in it (ADR 0113). */
export type ApiaryPolicySetting = { key: string; value: string };
/** What a Keeper's Apiary requires, and what it could require. */
export type KeeperPolicy = {
  revision: number;
  settings: ApiaryPolicySetting[];
  /** "choice" picks from `values`; "version" takes a release number. */
  supported: { key: string; kind: "choice" | "version" | "hours"; values: string[] }[];
};
export type PolicyGapReason =
  | { reason: "not_reported" }
  | { reason: "not_received" }
  | { reason: "release_cannot_apply" }
  | { reason: "needs_local_choice" }
  | { reason: "engine_update_pending" }
  | { reason: "different"; local: string }
  | { reason: "below_minimum"; running: string };
export type PolicyGap = { key: string; expected: string } & PolicyGapReason;
/** Only Hives with something required not in effect; a compliant Hive is absent. */
export type HivePolicyGaps = { hive_id: string; gaps: PolicyGap[] };

export async function fetchKeeperPolicy(operatorToken: string, signal?: AbortSignal): Promise<KeeperPolicy> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/policy-settings", { signal });
  return response.json() as Promise<KeeperPolicy>;
}

export async function requirePolicySettings(operatorToken: string, settings: ApiaryPolicySetting[]): Promise<KeeperPolicy> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/policy-settings", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ settings }),
  });
  return response.json() as Promise<KeeperPolicy>;
}

export async function fetchPolicyGaps(operatorToken: string, signal?: AbortSignal): Promise<HivePolicyGaps[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/policy-gaps", { signal });
  return response.json() as Promise<HivePolicyGaps[]>;
}

/** One thing wrong with a member Hive (ADR 0114). Each is also its fix. */
export type HiveCondition =
  | { kind: "quiet"; last_contact_at: number | null }
  | { kind: "failing_sync"; step: string | null; last_success_at: number | null; sustained: boolean }
  | { kind: "schema_behind"; running: string }
  | { kind: "behind"; running: string }
  | { kind: "engine_update_failing" }
  | { kind: "low_disk"; lowest_available_bytes: number | null; critical: boolean }
  | { kind: "short_of_memory" }
  | { kind: "workers_stuck"; count: number }
  | { kind: "ci_unreadable"; why: string }
  | { kind: "workers_off_model"; count: number; model: WorkerModel }
  | { kind: "engine_update_pending"; applies_itself: boolean }
  | { kind: "release_held"; hold: AutoInstallHold };

/** Where a member's last automatic install stopped (ADR 0167). */
export type AutoInstallHold =
  | "turned_off"
  | "development_build"
  | "nothing_newer"
  | "in_use"
  | "in_flight"
  | "already_attempted"
  | "protocol_change"
  | "protocol_unknown"
  | "download_failed"
  | "install_refused"
  | "swap_waits_for_rest"
  | "swap_attempted";

/** A member Hive with something wrong, worst first. A healthy Hive is absent. */
export type HiveHealth = { hive_id: string; conditions: HiveCondition[] };

export async function fetchFleetHealth(operatorToken: string, signal?: AbortSignal): Promise<HiveHealth[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/fleet-health", { signal });
  return response.json() as Promise<HiveHealth[]>;
}

/** When a member reached its Keeper over the last day, in fixed slots. */
export type ContactHistory = { slot_seconds: number; from: number; until: number; contacted: number[] };

export async function fetchContactHistory(operatorToken: string, hiveId: string, signal?: AbortSignal): Promise<ContactHistory> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/hives/${encodeURIComponent(hiveId)}/contact-history`, { signal });
  return response.json() as Promise<ContactHistory>;
}

/** Spend in one bucket. `weighted` puts the four kinds of token on one scale; never a price. */
export type UsageTotals = {
  input_tokens: number;
  cache_write_tokens: number;
  cache_read_tokens: number;
  output_tokens: number;
  messages: number;
  weighted: number;
  /** Worker time, summed across a workspace's workers, and approximate. */
  active_seconds: number;
};
export type NamedUsage = UsageTotals & { name: string };
export type HiveUsage = {
  hive_id: string;
  is_local: boolean;
  /** When the Keeper last heard this Hive's figures; null if it never has. */
  received_at: number | null;
  totals: UsageTotals;
  by_model: NamedUsage[];
  by_workspace: NamedUsage[];
};
export type ApiaryUsage = { days: number; hives: HiveUsage[]; totals: UsageTotals; by_model: NamedUsage[] };

export async function fetchApiaryUsage(operatorToken: string, days: number, signal?: AbortSignal): Promise<ApiaryUsage> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/usage?days=${days}`, { signal });
  return response.json() as Promise<ApiaryUsage>;
}

/** What this member Hive's Apiary requires of it, and whether that holds it back. */
export type MemberRequirementsView = {
  settings: ApiaryPolicySetting[];
  /** Why this Hive can't take shared work under the Apiary's minimum release, if it can't. */
  shared_work_refusal: string | null;
};

export async function fetchRequiredSettings(operatorToken: string, signal?: AbortSignal): Promise<MemberRequirementsView> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/required-settings", { signal });
  return response.json() as Promise<MemberRequirementsView>;
}

export type DiagnosticLevel = "error" | "warn" | "info" | "debug";
export type DiagnosticEntry = {
  sequence: number;
  /** Milliseconds since the Unix epoch, on the clock of the Hive that wrote it. */
  at_ms: number;
  level: DiagnosticLevel;
  target: string;
  message: string;
};
/** A Hive's recent log: a member's as shared with its Keeper, or this Hive's own (ADR 0112). */
export type HiveLog = {
  /** Oldest first. */
  entries: DiagnosticEntry[];
  /** Lines the member lost before it could send them. */
  dropped: number;
  /** When the Keeper last received anything from that Hive; null for this Hive's own log or never. */
  received_at: number | null;
};

export async function fetchHiveLog(operatorToken: string, hiveId: string, signal?: AbortSignal): Promise<HiveLog> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/hives/${encodeURIComponent(hiveId)}/diagnostics`, { signal });
  return response.json() as Promise<HiveLog>;
}

export async function fetchLocalLog(operatorToken: string, signal?: AbortSignal): Promise<HiveLog> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/diagnostics/log", { signal });
  return response.json() as Promise<HiveLog>;
}

export async function fetchFleetVersions(operatorToken: string, signal?: AbortSignal): Promise<FleetVersions> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/fleet-versions", { signal });
  return response.json() as Promise<FleetVersions>;
}

export async function fetchFederationSyncHealth(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<FederationSyncHealth> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/sync-health", { signal });
  return response.json() as Promise<FederationSyncHealth>;
}

export async function fetchApiaryTasks(operatorToken: string, signal?: AbortSignal): Promise<ApiaryTask[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/tasks", { signal });
  return response.json() as Promise<ApiaryTask[]>;
}

export async function createApiaryTask(
  operatorToken: string,
  input: { title: string; description: string; priority: TaskPriority; home_hive_id?: string | null },
): Promise<ApiaryTask> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/tasks", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  return response.json() as Promise<ApiaryTask>;
}

export async function fetchLocalApiaryTaskExecutions(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<LocalApiaryTaskExecution[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/tasks/local-executions", { signal });
  return response.json() as Promise<LocalApiaryTaskExecution[]>;
}

export async function materializeLocalApiaryTaskExecution(
  operatorToken: string,
  taskId: string,
  workerId: string,
): Promise<LocalApiaryTaskExecution> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/tasks/${encodeURIComponent(taskId)}/local-execution`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ worker_id: workerId }),
    },
  );
  return response.json() as Promise<LocalApiaryTaskExecution>;
}

export async function fetchFederationTaskSyncStatus(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<FederationTaskSyncStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/task-sync-status", { signal });
  return response.json() as Promise<FederationTaskSyncStatus>;
}

export async function fetchFederationTaskOutbox(operatorToken: string, signal?: AbortSignal): Promise<FederationTaskOutboxEntry[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/task-outbox", { signal });
  return response.json() as Promise<FederationTaskOutboxEntry[]>;
}

export async function fetchFederationTaskOutboxStatus(operatorToken: string, signal?: AbortSignal): Promise<FederationTaskOutboxStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/task-outbox-status", { signal });
  return response.json() as Promise<FederationTaskOutboxStatus>;
}

export async function claimApiaryTask(operatorToken: string, taskId: string): Promise<FederationTaskOutboxEntry> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/tasks/${encodeURIComponent(taskId)}/claim`, { method: "POST" });
  return response.json() as Promise<FederationTaskOutboxEntry>;
}

export async function transitionApiaryTask(operatorToken: string, taskId: string, targetState: TaskState): Promise<FederationTaskOutboxEntry> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/tasks/${encodeURIComponent(taskId)}/transition`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ target_state: targetState }),
  });
  return response.json() as Promise<FederationTaskOutboxEntry>;
}

export async function fetchFederationCatalogReadiness(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<FederationCatalogReadiness> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/catalog-readiness", { signal });
  return response.json() as Promise<FederationCatalogReadiness>;
}

export async function fetchMyFederationStewardship(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<FederationStewardshipSnapshot | null> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/my-stewardship", { signal });
  return response.json() as Promise<FederationStewardshipSnapshot | null>;
}

export async function fetchFederationStewardTaskOutbox(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<FederationStewardTaskOutboxEntry[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/steward/tasks", { signal });
  return response.json() as Promise<FederationStewardTaskOutboxEntry[]>;
}

export async function queueFederationStewardTask(
  operatorToken: string,
  input: { target_hive_id: string; title: string; description: string; priority: TaskPriority },
): Promise<FederationStewardTaskOutboxEntry> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/steward/tasks", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  return response.json() as Promise<FederationStewardTaskOutboxEntry>;
}

export async function fetchFederationStewardAssists(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<FederationStewardAssistLocalState> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/steward/assists", { signal });
  return response.json() as Promise<FederationStewardAssistLocalState>;
}

export async function queueFederationStewardAssist(
  operatorToken: string,
  input: { target_hive_id: string; message: string },
): Promise<FederationStewardAssistOutboxEntry> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/steward/assists", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  return response.json() as Promise<FederationStewardAssistOutboxEntry>;
}

export async function respondFederationStewardAssist(
  operatorToken: string,
  requestId: string,
  decision: "accepted" | "declined",
): Promise<FederationStewardAssistOutboxEntry> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/apiary/steward/assists/${encodeURIComponent(requestId)}/response`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ decision }),
  });
  return response.json() as Promise<FederationStewardAssistOutboxEntry>;
}

export async function fetchHiveConnectionCard(
  operatorToken: string,
): Promise<HiveConnectionCard> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/connection-card");
  return response.json() as Promise<HiveConnectionCard>;
}

export async function fetchFederationTransportReadiness(
  operatorToken: string,
): Promise<FederationTransportReadiness> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/transport-readiness");
  return response.json() as Promise<FederationTransportReadiness>;
}

export async function fetchApiaryHiveCandidates(
  operatorToken: string,
): Promise<ApiaryHiveCandidate[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/hive-candidates");
  return response.json() as Promise<ApiaryHiveCandidate[]>;
}

export async function createApiaryJoinLink(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<ApiaryJoinLinkBundle> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/join-links", {
    method: "POST", signal,
  });
  return response.json() as Promise<ApiaryJoinLinkBundle>;
}

export async function fetchApiaryJoinLinks(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<ApiaryJoinLink[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/join-links", { signal });
  return response.json() as Promise<ApiaryJoinLink[]>;
}

export async function approveApiaryJoinLink(
  operatorToken: string,
  linkId: string,
  signal?: AbortSignal,
): Promise<ApiaryJoinLink> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/join-links/${encodeURIComponent(linkId)}/approval`,
    { method: "POST", signal },
  );
  return response.json() as Promise<ApiaryJoinLink>;
}

export async function revokeApiaryJoinLink(
  operatorToken: string,
  linkId: string,
  signal?: AbortSignal,
): Promise<ApiaryJoinLink> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/join-links/${encodeURIComponent(linkId)}`,
    { method: "DELETE", signal },
  );
  return response.json() as Promise<ApiaryJoinLink>;
}

export async function fetchApiaryKeeperLinks(
  operatorToken: string,
): Promise<ApiaryKeeperLink[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/keeper-links");
  return response.json() as Promise<ApiaryKeeperLink[]>;
}

export async function saveApiaryKeeperLink(
  operatorToken: string,
  capability: ApiaryKeeperJoinCapability,
): Promise<ApiaryKeeperLinkPoll> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/keeper-links", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(capability),
  });
  return response.json() as Promise<ApiaryKeeperLinkPoll>;
}

export async function pollApiaryKeeperLink(
  operatorToken: string,
  linkId: string,
): Promise<ApiaryKeeperLinkPoll> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/keeper-links/${encodeURIComponent(linkId)}/poll`,
    { method: "POST" },
  );
  return response.json() as Promise<ApiaryKeeperLinkPoll>;
}

export async function removeApiaryKeeperLink(
  operatorToken: string,
  linkId: string,
): Promise<void> {
  await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/keeper-links/${encodeURIComponent(linkId)}`,
    { method: "DELETE" },
  );
}

export async function pinApiaryHiveCandidate(
  operatorToken: string,
  card: HiveConnectionCard,
): Promise<ApiaryHiveCandidate> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/hive-candidates", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(card),
  });
  return response.json() as Promise<ApiaryHiveCandidate>;
}

export async function inviteApiaryHiveCandidate(
  operatorToken: string,
  hiveId: string,
): Promise<ApiaryInvitationBundle> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/hive-candidates/${encodeURIComponent(hiveId)}/invitation`,
    { method: "POST" },
  );
  return response.json() as Promise<ApiaryInvitationBundle>;
}

export async function fetchFederationJoinInvitations(
  operatorToken: string,
): Promise<FederationJoinInvitationOverview[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/join-invitations");
  const invitations = await response.json() as FederationJoinInvitationOverview[];
  return invitations.map((invitation) => {
    if (invitation.readiness) return invitation;
    const blockers: ApiaryJoinBlocker[] = ["integration_not_ready"];
    if (invitation.promoted_projects.length > 0) blockers.push("project_access_not_ready");
    if (invitation.state !== "policy_accepted") blockers.push("policy_not_accepted");
    return {
      ...invitation,
      readiness: {
        jira_connection: "not_connected",
        projects: invitation.promoted_projects.map((project) => ({
          project,
          binding_id: null,
          access_verified: false,
          workflow_mapped: false,
        })),
        blockers,
      },
      readiness_compatibility_fallback: true,
    };
  });
}

export async function joinFederationApiary(
  operatorToken: string,
  invitationId: string,
): Promise<LocalApiaryContext> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/join-invitations/${encodeURIComponent(invitationId)}/submission`,
    { method: "POST" },
  );
  return response.json() as Promise<LocalApiaryContext>;
}

export async function acceptFederationJoinPolicy(
  operatorToken: string,
  invitationId: string,
  policyRevision: number,
): Promise<FederationJoinInvitationOverview> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/join-invitations/${encodeURIComponent(invitationId)}/policy-acceptance`,
    {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ policy_revision: policyRevision }),
    },
  );
  return response.json() as Promise<FederationJoinInvitationOverview>;
}

export async function importFederationJoinInvitation(
  operatorToken: string,
  bundle: ApiaryInvitationBundle,
): Promise<FederationJoinInvitation> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/join-invitations", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(bundle),
  });
  return response.json() as Promise<FederationJoinInvitation>;
}

export async function fetchApiaryCollapseReadiness(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<ApiaryCollapseReadiness> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/collapse-readiness", { signal });
  return response.json() as Promise<ApiaryCollapseReadiness>;
}

export async function collapseApiary(operatorToken: string): Promise<LocalApiaryContext> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/collapse", {
    method: "POST",
  });
  return response.json() as Promise<LocalApiaryContext>;
}

export async function fetchApiaryDepartureStatus(
  operatorToken: string,
): Promise<ApiaryDepartureStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/departure-readiness");
  return response.json() as Promise<ApiaryDepartureStatus>;
}

export async function leaveApiary(operatorToken: string): Promise<LocalApiaryContext> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/departure", {
    method: "POST",
  });
  return response.json() as Promise<LocalApiaryContext>;
}

/**
 * What still holds one Hive to this Apiary, asked BEFORE offering to remove it.
 *
 * The counts are the same blockers a member hits when it leaves, so the roster
 * can say what to clear rather than refusing after the operator commits.
 */
/**
 * Returns a parked join request to the queue.
 *
 * ⚠️ NOTHING RETRIES A PARKED JOIN ON ITS OWN, and that is deliberate — the
 * phase exists to stop an automatic loop. It also meant one failure froze the
 * request for good, still showing that failure's code long after the cause was
 * fixed, with cancelling as the only way forward.
 */
export async function retryApiaryEnrollment(operatorToken: string, linkId: string): Promise<void> {
  await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/enrollments/${encodeURIComponent(linkId)}/retry`,
    { method: "POST" },
  );
}

export async function fetchApiaryMemberRemovalReadiness(
  operatorToken: string,
  hiveId: string,
): Promise<FederationDepartureReadiness> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/members/${encodeURIComponent(hiveId)}/removal-readiness`,
  );
  return response.json() as Promise<FederationDepartureReadiness>;
}

/**
 * Removes one Hive from this Keeper's Apiary (ADR 0108).
 *
 * ⚠️ NOT THE SAME AS `leaveApiary`, which is THIS Hive leaving one. A member
 * can only leave using its own federation credential, so a reinstalled or
 * decommissioned Hive — or one whose credential simply lapsed — could never be
 * taken off the roster by anyone. Its private work is untouched; if it ever
 * connects again it applies the signed receipt this produces.
 */
export async function removeApiaryMember(operatorToken: string, hiveId: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/apiary/members/${encodeURIComponent(hiveId)}`, {
    method: "DELETE",
  });
}

export async function fetchApiaryJiraProjects(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<ApiaryJiraProject[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/jira-projects", { signal });
  return response.json() as Promise<ApiaryJiraProject[]>;
}

export async function promoteApiaryJiraProject(
  operatorToken: string,
  bindingId: string,
): Promise<ApiaryJiraProject> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/apiary/jira-projects/${encodeURIComponent(bindingId)}/promotion`,
    { method: "POST" },
  );
  return response.json() as Promise<ApiaryJiraProject>;
}

export async function fetchSessions(operatorToken: string, signal?: AbortSignal): Promise<SessionSummary[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/terminal/sessions", { signal });
  const payload = (await response.json()) as SessionsResponse;
  return payload.sessions;
}

/**
 * The inbox: every pending request, and the newest settled ones up to the
 * server's cap. `historyMatching` keeps only settled requests that contain it,
 * searched across all of history rather than the newest (ADR 0301).
 */
export async function fetchDecisions(operatorToken: string, signal?: AbortSignal, historyMatching?: string): Promise<DecisionRequest[]> {
  const query = historyMatching ? `?${new URLSearchParams({ history_matching: historyMatching })}` : "";
  const response = await authenticatedFetch(operatorToken, `/api/v1/decisions${query}`, { signal });
  return response.json() as Promise<DecisionRequest[]>;
}

/** Which control the operator used, recorded so a disputed answer can be traced. */
export type DecisionSurface = "inbox_action" | "inbox_dismiss" | "inbox_interview";

/** An image the operator sent with an answer or a question (ADR 0174). */
export type DecisionImage = {
  id: string;
  decision_id: string;
  /** Set when it went with a question rather than with the answer. */
  clarification_id: string | null;
  media_type: string;
  byte_len: number;
  attached_at: number;
};

export type DecisionClarification = {
  id: string;
  decision_id: string;
  operator_id: string;
  question: string;
  asked_at: number;
  reply: string | null;
  replied_at: number | null;
  replying_worker_id: string | null;
  replying_session_id: string | null;
  delivery_state: "queued" | "dispatching" | "delivered" | "uncertain" | "cancelled";
  delivery_claim_id?: string | null;
  delivery_session_id?: string | null;
  /** Images the operator sent with this question. Absent from older Hives. */
  image_count?: number;
};

export type ClarificationReconciliation = {
  clarification_id: string;
  decision_id: string;
  claim_id: string;
  session_id: string;
  choice: "confirm_delivered" | "retry";
  acknowledged_duplicate_risk: boolean;
};

/** An explicit operator observation of one exact ambiguous delivery attempt. */
export async function reconcileDecisionClarification(
  operatorToken: string,
  request: ClarificationReconciliation,
): Promise<DecisionClarification> {
  const response = await authenticatedFetch(operatorToken,
    `/api/v1/decisions/${encodeURIComponent(request.decision_id)}/clarifications/reconciliation`, {
      method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(request),
    });
  return response.json() as Promise<DecisionClarification>;
}

export type ApiaryEnrollment = {
  consent: { link_id: string; apiary_id: string; policy_revision: number; expires_at: number };
  phase: "awaiting_approval" | "joining" | "complete" | "cancelled" | "attention";
  consecutive_failures?: number;
  next_attempt_at?: number | null;
  /**
   * `unclassified` means nothing established a cause — see `problem_code`.
   * `approval_changed` is retained only to read records written before that
   * variant was renamed; it never actually detected a changed approval.
   */
  problem?: "keeper_unavailable" | "invitation_unavailable" | "unclassified" | "approval_changed" | "runtime_incompatible" | null;
  /** The transport code and status observed, when the cause is unclassified. */
  problem_code?: string | null;
};

export async function fetchApiaryEnrollments(operatorToken: string, signal?: AbortSignal): Promise<ApiaryEnrollment[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/enrollments", { signal });
  return response.json() as Promise<ApiaryEnrollment[]>;
}

export async function submitApiaryEnrollment(operatorToken: string, offer: ApiaryEnrollmentOffer, secret: string): Promise<ApiaryEnrollment> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/apiary/enrollments", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ offer, secret }),
  });
  return response.json() as Promise<ApiaryEnrollment>;
}

export async function fetchDecisionClarifications(
  operatorToken: string,
  decisionId: string,
  signal?: AbortSignal,
): Promise<DecisionClarification[]> {
  const response = await authenticatedFetch(operatorToken,
    `/api/v1/decisions/${encodeURIComponent(decisionId)}/clarifications`, { signal });
  return response.json() as Promise<DecisionClarification[]>;
}

/** This records a question, never an operator answer or permission. Reuse id on retry. */
export async function askDecisionClarification(
  operatorToken: string,
  decisionId: string,
  id: string,
  question: string,
  images: SentImage[] = [],
): Promise<DecisionClarification> {
  const response = await authenticatedFetch(operatorToken,
    `/api/v1/decisions/${encodeURIComponent(decisionId)}/clarifications`, {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify(images.length ? { id, question, images } : { id, question }),
    });
  return response.json() as Promise<DecisionClarification>;
}

export async function resolveDecision(
  operatorToken: string,
  decisionId: string,
  action: string,
  note = "",
  surface: DecisionSurface | "" = "",
  images: SentImage[] = [],
): Promise<DecisionRequest> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/decisions/${encodeURIComponent(decisionId)}/resolution`,
    { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify(images.length ? { action, note, surface, images } : { action, note, surface }) },
  );
  return response.json() as Promise<DecisionRequest>;
}

/** Answers an interview. Every declared question must carry an answer. */
export async function answerDecision(
  operatorToken: string,
  decisionId: string,
  answers: Record<string, string[]>,
  note = "",
  surface: DecisionSurface | "" = "inbox_interview",
  questions?: DecisionQuestion[],
  images: SentImage[] = [],
): Promise<DecisionRequest> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/decisions/${encodeURIComponent(decisionId)}/resolution`,
    { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify(images.length ? { answers, note, surface, questions, images } : { answers, note, surface, questions }) },
  );
  return response.json() as Promise<DecisionRequest>;
}

/**
 * The script a command card runs, as Swarm kept it when the card was filed
 * (ADR 0187): exactly one of `text` and `withheld` is present.
 */
export interface CommandCardScript {
  path: string;
  sha256: string;
  /** The script as it was hashed: the bytes an Allow lets run. */
  text?: string;
  /** Why no copy was kept, such as a line that looks like a secret. */
  withheld?: string;
}

/** The script a command card runs, read when the operator opens it. */
export async function fetchDecisionScript(
  operatorToken: string,
  decisionId: string,
  signal?: AbortSignal,
): Promise<CommandCardScript | null> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/decisions/${encodeURIComponent(decisionId)}/script`,
    { signal },
  );
  return ((await response.json()) as { script: CommandCardScript | null }).script;
}

/** One image sent with an answer or question, read back to show it. */
export async function fetchDecisionImage(
  operatorToken: string,
  decisionId: string,
  imageId: string,
  signal?: AbortSignal,
): Promise<Blob> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/decisions/${encodeURIComponent(decisionId)}/images/${encodeURIComponent(imageId)}`,
    { signal },
  );
  return response.blob();
}
export async function startClaudeSession(operatorToken: string, workspace: string): Promise<string> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/terminal/sessions", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ workspace, rows: 24, columns: 80 }),
  });
  return ((await response.json()) as SessionStartedResponse).session_id;
}

export async function stopClaudeSession(operatorToken: string, sessionId: string): Promise<void> {
  await authenticatedFetch(
    operatorToken,
    `/api/v1/terminal/sessions/${encodeURIComponent(sessionId)}`,
    { method: "DELETE" },
  );
}

/** Whether this Hive can file a report anywhere, so the UI never offers what it cannot do. */
export async function fetchGithubFeedbackReadiness(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<{ configured: boolean; repository: string | null }> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/feedback/github", { signal });
  return response.json() as Promise<{ configured: boolean; repository: string | null }>;
}

/** Which GitHub account this Hive files as, if a person has connected one. */
export async function fetchGithubConnection(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<{ connected: boolean; lapsed: boolean; login: string | null }> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/github/connection", { signal });
  return response.json() as Promise<{ connected: boolean; lapsed: boolean; login: string | null }>;
}

/**
 * Starts connecting a GitHub account and returns the code to type.
 *
 * The device code itself stays on the server. What comes back is only what a
 * person needs to see.
 */
export async function startGithubConnection(
  operatorToken: string,
): Promise<{ user_code: string; verification_uri: string; expires_in: number; interval: number }> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/github/connect", {
    method: "POST",
  });
  return response.json() as Promise<{
    user_code: string; verification_uri: string; expires_in: number; interval: number;
  }>;
}

/**
 * Asks once whether they have finished authorising.
 *
 * "waiting" is the ordinary answer for as long as somebody is typing, and is
 * not an error — GitHub reports it as one and a caller that believes it gives
 * up on an authorisation that is still live.
 */
export async function claimGithubConnection(
  operatorToken: string,
): Promise<{ state: "waiting" | "connected" | "declined" | "expired"; login?: string; interval?: number }> {
  const response = await authenticatedFetch(
    operatorToken,
    "/api/v1/integrations/github/connect/claim",
    { method: "POST" },
  );
  return response.json() as Promise<{
    state: "waiting" | "connected" | "declined" | "expired"; login?: string; interval?: number;
  }>;
}

/** Disconnects, so reports go back to being filed anonymously. */
export async function disconnectGithub(operatorToken: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/integrations/github/connection", {
    method: "DELETE",
  });
}

/** Files a saved report as a GitHub issue and returns where it went. */
export async function fileDogfoodReportOnGithub(
  operatorToken: string,
  reportId: string,
): Promise<{ issue_url: string; created: boolean }> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/feedback/reports/${encodeURIComponent(reportId)}/github`,
    { method: "POST" },
  );
  return response.json() as Promise<{ issue_url: string; created: boolean }>;
}

export async function saveDogfoodReport(
  operatorToken: string,
  report: Omit<DogfoodReport, "id" | "created_at">,
): Promise<DogfoodReport> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/feedback/reports", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(report),
  });
  return response.json() as Promise<DogfoodReport>;
}

export async function fetchDogfoodReports(
  operatorToken: string,
  limit = 5,
  signal?: AbortSignal,
): Promise<DogfoodReport[]> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/feedback/reports?limit=${encodeURIComponent(String(limit))}`,
    { signal },
  );
  return response.json() as Promise<DogfoodReport[]>;
}

/** buckets: samples per fixed duration bucket (ADR 0207); absent for captures kept before histograms. */
export type EvidenceTiming = { count: number; total_ms: number; max_ms: number; buckets?: number[] };
export type BrowserEvidenceHour = {
  capture_id: string;
  build: string;
  hour: number;
  revision: number;
  long_task: EvidenceTiming;
  interaction: EvidenceTiming;
  route: EvidenceTiming;
  terminal_render: EvidenceTiming;
  terminal_reconnect: EvidenceTiming;
  terminal_grant: EvidenceTiming;
  terminal_socket: EvidenceTiming;
  terminal_restore: EvidenceTiming;
};

export async function fetchBrowserEvidence(operatorToken: string, signal: AbortSignal): Promise<BrowserEvidenceHour[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/diagnostics/browser-evidence?limit=100", { signal });
  return response.json() as Promise<BrowserEvidenceHour[]>;
}

export async function recordBrowserEvidence(
  operatorToken: string, evidence: BrowserEvidenceHour, signal: AbortSignal,
): Promise<{ updated: boolean; pruned: number }> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/diagnostics/browser-evidence", {
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify(evidence), signal,
  });
  return response.json() as Promise<{ updated: boolean; pruned: number }>;
}

export async function downloadDogfoodScreenshot(
  operatorToken: string,
  attachmentName: string,
  signal?: AbortSignal,
): Promise<Blob> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/feedback/attachments/${encodeURIComponent(attachmentName)}`,
    { signal },
  );
  return response.blob();
}

export async function uploadDogfoodScreenshot(operatorToken: string, image: File): Promise<string> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/feedback/attachments", {
    method: "POST",
    headers: { "Content-Type": image.type },
    body: image,
  });
  return ((await response.json()) as { name: string }).name;
}

export async function updateWorkerEngine(operatorToken: string, preparedVersion?: string): Promise<WorkerEngineMaintenanceResult> {
  const response = await authenticatedFetch(
    operatorToken,
    "/api/v1/runtime/terminal-host/maintenance",
    { method: "POST", headers: preparedVersion ? { "X-Swarm-Prepared-Version": preparedVersion } : undefined },
  );
  return response.json() as Promise<WorkerEngineMaintenanceResult>;
}

export async function fetchDevelopmentRuntime(operatorToken: string, signal?: AbortSignal): Promise<DevelopmentRuntime> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/development", { signal });
  return response.json() as Promise<DevelopmentRuntime>;
}

export async function requestDevelopmentReload(operatorToken: string, prepareProtocol = false): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/runtime/development/${prepareProtocol ? "prepare" : "reload"}`, { method: "POST" });
}

/**
 * Restarts EVERY live worker session, whatever provider release it is on.
 *
 * The lever for staleness nothing announces: a worker caches its MCP tool list
 * at connect, so a change to the agent tool surface reaches nobody until the
 * session reconnects — while the engine card correctly reports the engine as
 * current, because it is. restartSupersededWorkers cannot do this; it only
 * touches sessions whose provider release has moved on.
 *
 * This ends every live session. It is never automatic.
 */
/**
 * How many live sessions can call what this build serves.
 *
 * `unknown` is its own number and must never be folded into `current`: a
 * session that has not asked THIS build for its tools is not known to be fine,
 * and the in-memory record is emptied by an API restart while the sessions
 * themselves survive it.
 */
export async function fetchToolSurfaceStatus(operatorToken: string, signal?: AbortSignal): Promise<{
  serving_revision: number;
  live_sessions: number;
  current: number;
  stale: number;
  unknown: number;
}> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/tool-surface", { signal });
  return response.json() as Promise<{
    serving_revision: number; live_sessions: number; current: number; stale: number; unknown: number;
  }>;
}

export async function restartAllWorkers(operatorToken: string): Promise<{ restarted_workers: number }> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/workers/restart", { method: "POST" });
  return response.json() as Promise<{ restarted_workers: number }>;
}

/**
 * Restarts the workers behind an installed provider release. A Claude worker Swarm can move in
 * place is asked again to /restart, which happens once it is at rest, and is not stopped; those
 * still waiting are `waiting_workers` (ADR 0122).
 */
export async function restartSupersededWorkers(operatorToken: string): Promise<{ restarted_workers: number; waiting_workers: number }> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/providers/restart", { method: "POST" });
  return response.json() as Promise<{ restarted_workers: number; waiting_workers: number }>;
}

/** A setting a running worker reads only when it starts (ADR 0132). */
export type RestartBoundSetting = "worker_model" | "remote_control" | "queen_releases" | "task_reads" | "system_access" | "swarm_skills" | "other_mcp";
/** A running worker still on an older value of one or more of those settings. */
export type WorkerBehindSettings = { worker_id: string; name: string; settings: RestartBoundSetting[] };
export type SettingsRestart = { workers: WorkerBehindSettings[] };

export async function fetchSettingsRestart(operatorToken: string, signal?: AbortSignal): Promise<SettingsRestart> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/settings-restart", { signal });
  return response.json() as Promise<SettingsRestart>;
}

/** Restarts the workers still on an older setting, and no others. Swarm reads which ones itself. */
export async function restartWorkersForSettings(operatorToken: string): Promise<{ restarted_workers: number }> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/settings-restart", { method: "POST" });
  return response.json() as Promise<{ restarted_workers: number }>;
}

export async function fetchProviderCapabilities(operatorToken: string, signal?: AbortSignal): Promise<ProviderCapabilities> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/providers", { signal });
  return response.json() as Promise<ProviderCapabilities>;
}

export async function fetchPresentationPreferences(
  operatorToken: string,
  deviceClass: PresentationDeviceClass,
  signal?: AbortSignal,
): Promise<PresentationPreferences> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/preferences/presentation/${deviceClass}`, { signal });
  return response.json() as Promise<PresentationPreferences>;
}

export async function setPresentationPreferences(
  operatorToken: string,
  preferences: Omit<PresentationPreferences, "configured">,
): Promise<PresentationPreferences> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/preferences/presentation/${preferences.device_class}`,
    {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        color_theme: preferences.color_theme,
        terminal_keys_visible: preferences.terminal_keys_visible,
      }),
    },
  );
  return response.json() as Promise<PresentationPreferences>;
}

/** How strictly this Hive holds work to its CI (ADR 0115). */
export type CheckGateLevel = "off" | "warn" | "require";
/** The check gate in effect, and the level this Hive's Apiary sets, if any: that one is locked here. */
export type CheckGate = { level: CheckGateLevel; set_by_apiary: CheckGateLevel | null };
export type CiOutcome =
  | { outcome: "passed" }
  | { outcome: "failed"; failing: string[] }
  | { outcome: "pending"; waiting: string[] }
  | { outcome: "unreadable"; why: string };
export type CiObservation = CiOutcome & { commits: string; judged: string[]; observed_at: number };
export type IndependentCheckVerdict = "pass" | "partial" | "fail";
/**
 * The worker's independent check of a task's recorded commits (ADR 0171): a
 * fresh checker's verdict, bound to the commits it read. Stale names the
 * commits recorded after it. Unreadable is the card's word for a check the
 * Hive could not read. Shown beside the work; it never gates anything.
 */
export type IndependentCheck =
  | { state: "not_checked" }
  | { state: "checked"; head: string; verdict: IndependentCheckVerdict; ran: string; findings: string; recorded_at: number }
  | { state: "stale"; head: string; verdict: IndependentCheckVerdict; recorded_at: number; since: string[] }
  | { state: "unreadable"; why: string };
/**
 * A task's must-not-touch patterns against the paths its recorded commits
 * changed (ADR 0172). Shown, never enforced: Queen decides whether a crossing
 * was needed.
 */
export type MustNotTouchReport = {
  patterns: string[];
  commits_compared: number;
  /** Recorded commits with no paths to compare, never read as within. */
  commits_not_compared: number;
  crossings: { commit: string; paths: { path: string; pattern: string }[]; more_paths: number }[];
  more_commits: number;
};
/**
 * What the check gate knows about one task. No recorded commits means the gate never holds it.
 * `independent_check` is null when the task built no code; `must_not_touch` is
 * null when the task carries no patterns, and says it is unreadable when its
 * patterns cannot be read, never null.
 */
export type TaskCi = {
  level: CheckGateLevel;
  recorded_commits: number;
  observation: CiObservation | null;
  independent_check: IndependentCheck | null;
  must_not_touch: MustNotTouchReport | { state: "unreadable"; why: string } | null;
};

export async function fetchCheckGate(operatorToken: string, signal?: AbortSignal): Promise<CheckGate> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/check-gate", { signal });
  return response.json() as Promise<CheckGate>;
}

export async function setCheckGate(operatorToken: string, level: CheckGateLevel): Promise<CheckGate> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/check-gate", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ level }),
  });
  return response.json() as Promise<CheckGate>;
}

/** The model a Hive's Claude repository workers start with (ADR 0116). "default" names none. */
export type WorkerModel = "default" | "opus" | "sonnet" | "haiku";
/**
 * The worker model in effect, the one this Hive's Apiary sets, if any (that one is locked here),
 * and how many running workers started on another model and keep it until they next start.
 */
export type WorkerModelSetting = { model: WorkerModel; set_by_apiary: WorkerModel | null; workers_short: number };

export async function fetchWorkerModel(operatorToken: string, signal?: AbortSignal): Promise<WorkerModelSetting> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/worker-model", { signal });
  return response.json() as Promise<WorkerModelSetting>;
}

export async function setWorkerModel(operatorToken: string, model: WorkerModel): Promise<WorkerModelSetting> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/worker-model", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ model }),
  });
  return response.json() as Promise<WorkerModelSetting>;
}

/** Whether this Hive's Claude workers connect to Remote Control (ADR 0122). */
export type WorkerRemoteControl = { enabled: boolean };

export async function fetchWorkerRemoteControl(operatorToken: string, signal?: AbortSignal): Promise<WorkerRemoteControl> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/worker-remote-control", { signal });
  return response.json() as Promise<WorkerRemoteControl>;
}

export async function setWorkerRemoteControl(operatorToken: string, enabled: boolean): Promise<WorkerRemoteControl> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/worker-remote-control", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<WorkerRemoteControl>;
}

/** Whether Queen's review is enough to release code on this Hive (ADR 0131). */
export type QueenReleases = { enabled: boolean };

export async function fetchQueenReleases(operatorToken: string, signal?: AbortSignal): Promise<QueenReleases> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/queen-releases", { signal });
  return response.json() as Promise<QueenReleases>;
}

export async function setQueenReleases(operatorToken: string, enabled: boolean): Promise<QueenReleases> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/queen-releases", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<QueenReleases>;
}

/** The operator's limits for spare workers, in whole percent of the plan's weekly usage (ADR 0250). */
export type SpareWorkerLimits = { run_below_percent: number; stand_down_above_percent: number };

export async function fetchSpareWorkerLimits(operatorToken: string, signal?: AbortSignal): Promise<SpareWorkerLimits> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/spare-workers", { signal });
  return response.json() as Promise<SpareWorkerLimits>;
}

export async function setSpareWorkerLimits(operatorToken: string, limits: SpareWorkerLimits): Promise<SpareWorkerLimits> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/spare-workers", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(limits),
  });
  return response.json() as Promise<SpareWorkerLimits>;
}

/** Whether a waiting worker engine update applies by itself (ADR 0156). */
export type WorkerEngineAutoUpdate = { enabled: boolean };

export async function setWorkerEngineAutoUpdate(operatorToken: string, enabled: boolean): Promise<WorkerEngineAutoUpdate> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/worker-engine-auto-update", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<WorkerEngineAutoUpdate>;
}

/** Whether a worker reads production for its own task without asking (ADR 0146). */
export type TaskReads = { enabled: boolean };

export async function fetchTaskReads(operatorToken: string, signal?: AbortSignal): Promise<TaskReads> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/task-reads", { signal });
  return response.json() as Promise<TaskReads>;
}

export async function setTaskReads(operatorToken: string, enabled: boolean): Promise<TaskReads> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/task-reads", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<TaskReads>;
}

/** A kind of permission prompt the operator can let pass without asking them (ADR 0276). */
export type PromptPassKind = "read_only_commands";
export type PromptPasses = Record<PromptPassKind, { enabled: boolean; passed_in_7_days: number }>;

export async function fetchPromptPasses(operatorToken: string, signal?: AbortSignal): Promise<PromptPasses> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/prompt-passes", { signal });
  return response.json() as Promise<PromptPasses>;
}

export async function setPromptPass(operatorToken: string, kind: PromptPassKind, enabled: boolean): Promise<PromptPasses> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/runtime/prompt-passes/${kind}`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<PromptPasses>;
}

/** One of Swarm's own skills, who it serves, and whether the operator left it on (ADR 0191). */
export type WorkerSkill = { name: string; summary: string; roles: ("queen" | "worker")[]; enabled: boolean };
export type WorkerSkills = { skills: WorkerSkill[] };

export async function fetchWorkerSkills(operatorToken: string, signal?: AbortSignal): Promise<WorkerSkills> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/worker-skills", { signal });
  return response.json() as Promise<WorkerSkills>;
}

export async function setWorkerSkill(operatorToken: string, name: string, enabled: boolean): Promise<WorkerSkills> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/runtime/worker-skills/${encodeURIComponent(name)}`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<WorkerSkills>;
}

/** Whether Queen may grant a worker's command card for reviewed work (ADR 0158). */
export type QueenGrants = { enabled: boolean };

export async function fetchQueenGrants(operatorToken: string, signal?: AbortSignal): Promise<QueenGrants> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/queen-grants", { signal });
  return response.json() as Promise<QueenGrants>;
}

export async function setQueenGrants(operatorToken: string, enabled: boolean): Promise<QueenGrants> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/queen-grants", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<QueenGrants>;
}

/** Whether Queen may post a drafted ticket reply that only states a fact (ADR 0258). */
export type QueenTicketUpdates = { enabled: boolean };

export async function fetchQueenTicketUpdates(operatorToken: string, signal?: AbortSignal): Promise<QueenTicketUpdates> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/queen-ticket-updates", { signal });
  return response.json() as Promise<QueenTicketUpdates>;
}

export async function setQueenTicketUpdates(operatorToken: string, enabled: boolean): Promise<QueenTicketUpdates> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/queen-ticket-updates", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<QueenTicketUpdates>;
}

/** Days of terminal history a Hive keeps (ADR 0118). */
export type HistoryRetentionDays = 1 | 3 | 7 | 14 | 30;
/** What the terminal host is doing about it: only "in_effect" means it keeps exactly these days. */
export type HostRetentionState = "in_effect" | "applying" | "awaiting_engine_update" | "unknown";
export type TerminalHistory = {
  days: HistoryRetentionDays;
  set_by_apiary: HistoryRetentionDays | null;
  host: HostRetentionState;
  host_max_age_seconds: number | null;
};

export async function fetchTerminalHistory(operatorToken: string, signal?: AbortSignal): Promise<TerminalHistory> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/terminal-history", { signal });
  return response.json() as Promise<TerminalHistory>;
}

export async function setTerminalHistory(operatorToken: string, days: HistoryRetentionDays): Promise<TerminalHistory> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/terminal-history", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ days }),
  });
  return response.json() as Promise<TerminalHistory>;
}

export async function fetchTaskCi(operatorToken: string, taskId: string, signal?: AbortSignal): Promise<TaskCi> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/ci`, { signal });
  return response.json() as Promise<TaskCi>;
}

export async function fetchQueenAutonomyPolicy(operatorToken: string, signal?: AbortSignal): Promise<QueenAutonomyPolicy> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/orchestration/queen-policy", { signal });
  return response.json() as Promise<QueenAutonomyPolicy>;
}

export async function setQueenAutonomyPolicy(
  operatorToken: string,
  policy: QueenAutonomyPolicy,
): Promise<QueenAutonomyPolicy> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/orchestration/queen-policy", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ at_hive: policy.at_hive, away: policy.away, night_watch: policy.night_watch }),
  });
  return response.json() as Promise<QueenAutonomyPolicy>;
}

export async function fetchQueenAutomationStatus(
  operatorToken: string,
  signal?: AbortSignal,
): Promise<QueenAutomationStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/orchestration/queen-automation", { signal });
  return response.json() as Promise<QueenAutomationStatus>;
}

export async function fetchNotificationSubscriptionStatus(
  operatorToken: string,
  deviceId: string,
): Promise<{ registered: boolean }> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/notifications/subscriptions/${encodeURIComponent(deviceId)}`,
  );
  return response.json() as Promise<{ registered: boolean }>;
}

export async function fetchCoordinatorStatus(operatorToken: string, signal?: AbortSignal, includeReview = true): Promise<CoordinatorStatus> {
  const path = `/api/v1/orchestration/coordinator${includeReview ? "" : "?include_review=false"}`;
  const response = await authenticatedFetch(operatorToken, path, { signal });
  return response.json() as Promise<CoordinatorStatus>;
}

export async function setQueenAutomationEnabled(
  operatorToken: string,
  enabled: boolean,
): Promise<QueenAutomationStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/orchestration/queen-automation", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<QueenAutomationStatus>;
}

export async function runQueenAutomation(operatorToken: string): Promise<QueenAutomationStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/orchestration/queen-automation/run", {
    method: "POST",
  });
  return response.json() as Promise<QueenAutomationStatus>;
}

export async function downloadDatabaseBackup(operatorToken: string): Promise<Blob> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/backups/database");
  return response.blob();
}

export async function releaseWorkerEngagement(
  operatorToken: string,
  sessionId: string,
  deviceId: string,
): Promise<void> {
  await authenticatedFetch(
    operatorToken,
    `/api/v1/terminal/sessions/${encodeURIComponent(sessionId)}/engagements/${encodeURIComponent(deviceId)}`,
    { method: "DELETE" },
  );
}

/**
 * Replaces the operator token everywhere at once.
 *
 * Every browser session dies with it, including the one making the call, so the
 * caller must sign in again with the new value immediately or lock itself out
 * of its own rotation.
 */
export async function rotateOperatorToken(operatorToken: string, token: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/auth/token", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ token }),
  });
}

export async function createBrowserSession(operatorToken: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/auth/session", { method: "POST" });
}

export async function validateBrowserSession(): Promise<void> {
  await authenticatedFetch(BROWSER_SESSION_AUTH, "/api/v1/auth/session");
}

export async function revokeBrowserSession(): Promise<void> {
  await authenticatedFetch(BROWSER_SESSION_AUTH, "/api/v1/auth/session", { method: "DELETE" });
}

export async function fetchHealth(signal?: AbortSignal): Promise<Health> {
  const response = await fetch("/health", { cache: "no-store", signal });
  if (!response.ok) throw new RuntimeRequestError(response.status, `Health returned ${response.status}`);
  return response.json() as Promise<Health>;
}

export type TunnelStatus = {
  /** Whether cloudflared is installed on the Hive's machine. */
  available: boolean;
  running: boolean;
  /** Whether the address has actually answered yet. Until it has, there is no QR. */
  serving: boolean;
  /** Why the last attempt gave up, when it did. */
  error: string | null;
  url: string | null;
  started_at: number | null;
  /** The address as an inline SVG QR code. The address only — never the token. */
  qr_svg: string | null;
};

export async function readTunnel(operatorToken: string, signal?: AbortSignal): Promise<TunnelStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/tunnel", { signal });
  return (await response.json()) as TunnelStatus;
}

export async function startTunnel(operatorToken: string): Promise<TunnelStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/tunnel/start", { method: "POST" });
  return (await response.json()) as TunnelStatus;
}

export async function stopTunnel(operatorToken: string): Promise<TunnelStatus> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/runtime/tunnel/stop", { method: "POST" });
  return (await response.json()) as TunnelStatus;
}

export type BlockedEscalation = {
  task_id: string;
  title: string;
  worker_name: string;
  workspace: string;
  blocked_for_seconds: number;
};
