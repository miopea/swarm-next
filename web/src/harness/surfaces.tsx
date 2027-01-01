import { isValidElement, useState, type ReactNode } from "react";
import TerminalQuestionsFixture from "./TerminalQuestionsFixture";
import TerminalBurstFixture from "./TerminalBurstFixture";
import TerminalView from "../terminal/TerminalView";
import { MobileTerminalComposer } from "../terminal/MobileTerminalComposer";
import DeveloperDogfoodWorkspace from "../settings/DeveloperDogfoodWorkspace";
import DatabaseRecoveryCard from "../runtime/DatabaseRecoveryCard";
import WorkerReturnAttentionCard from "../workers/WorkerReturnAttentionCard";
import WorkerCannotRunCard from "../workers/WorkerCannotRunCard";
import NightWatchSettings from "../settings/NightWatchSettings";
import QueenAutonomyLockFixture from "./QueenAutonomyLockFixture";
import CheckGateSettings from "../settings/CheckGateSettings";
import WorkerModelSettings from "../settings/WorkerModelSettings";
import EngineAutoUpdateFixture from "./EngineAutoUpdateFixture";
import ProviderUpdatesFixture from "./ProviderUpdatesFixture";
import SettingsRestartFixture from "./SettingsRestartFixture";
import QueenReleasesSettings from "../settings/QueenReleasesSettings";
import SpareWorkersSettings from "../settings/SpareWorkersSettings";
import PromptPassSettings from "../settings/PromptPassSettings";
import TaskReadsSettings from "../settings/TaskReadsSettings";
import WorkerSkillsSettings from "../settings/WorkerSkillsSettings";
import QueenGrantsSettings from "../settings/QueenGrantsSettings";
import QueenTicketUpdatesSettings from "../settings/QueenTicketUpdatesSettings";
import WorkerRemoteControlSettings from "../settings/WorkerRemoteControlSettings";
import TerminalHistorySettings from "../settings/TerminalHistorySettings";
import TerminalPoolFixture from "./TerminalPoolFixture";
import PerformanceEvidenceFixture from "./PerformanceEvidenceFixture";
import DecisionAnswerFixture from "./DecisionAnswerFixture";
import SupportFeedbackFixture from "./SupportFeedbackFixture";
import TaskPreviewFixture from "./TaskPreviewFixture";
import RuntimeDialogsFixture from "./RuntimeDialogsFixture";
import TerminalComposerFixture from "./TerminalComposerFixture";
import DecisionInterviewFixture from "./DecisionInterviewFixture";
import DecisionClarificationFixture from "./DecisionClarificationFixture";
import SessionRecoveryFixture from "./SessionRecoveryFixture";
import RenderRecoveryFixture from "./RenderRecoveryFixture";
import InvitationRecoveryFixture from "./InvitationRecoveryFixture";
import JoinApiaryFixture from "./JoinApiaryFixture";
import ApiarySetupStatusFixture from "./ApiarySetupStatusFixture";
import KeeperObservationFixture from "./KeeperObservationFixture";
import SharedWaitsFixture from "./SharedWaitsFixture";
import MemberSyncSettingsFixture from "./MemberSyncSettingsFixture";
import ApiaryWatchFixture from "./ApiaryWatchFixture";
import HandoffRecoveryFixture from "./HandoffRecoveryFixture";

import type { BlockedEscalation, Connection, DecisionRequest, HeldBriefing, HiveIdentity, OperatorWait, Task, UnansweredEmailTask, WaitMover, Worker } from "../api";
import { App } from "../App";
import { SURFACE_STORAGE_KEY } from "../navigation/startSurface";
import QueuesView from "../queues/QueuesView";
import TaskBoard from "../tasks/TaskBoard";
import { DEFAULT_TASK_VIEW, type TaskView } from "../tasks/taskView";
import TaskMetadata from "../tasks/TaskMetadata";
import TaskPrerequisiteDialog from "../tasks/TaskPrerequisiteDialog";
import WorkerRosterItem from "../workers/WorkerRosterItem";
import WorkerSettings from "../settings/WorkerSettings";
import ExperimentalHandoffDialog from "../workers/ExperimentalHandoffDialog";
import { demoBlocked, demoBriefings, demoDecision, demoTasks, demoWorkers } from "./productFixtures";
import DecisionInbox from "../decisions/DecisionInbox";
import UnansweredEmailAttentionCard from "../tasks/UnansweredEmailAttentionCard";
import JiraResolutionAttentionCard from "../tasks/JiraResolutionAttentionCard";
import OutgoingDraftCards from "../tasks/OutgoingDraftCard";
import JiraReplyAttentionCard from "../tasks/JiraReplyAttentionCard";
import JiraDiscussion from "../tasks/JiraDiscussion";
import type { ReadAudience } from "../tasks/JiraAudience";
import GithubReviewAttentionCard from "../tasks/GithubReviewAttentionCard";
import ConnectionsSettings from "../settings/ConnectionsSettings";
import SwitchboardSettings from "../settings/SwitchboardSettings";
import type { SwitchboardConnection } from "../api/switchboard";
import MachinePressureBadge from "../runtime/MachinePressureBadge";
import StaleBundleNotice from "../StaleBundleNotice";
import HeaderMenu from "../navigation/HeaderMenu";
import WorkerHeader from "../workers/WorkerHeader";
import WorkerContextBar from "../workers/WorkerContextBar";
import WhatsNewModal from "../runtime/WhatsNewModal";
import UnsettledReviewCard from "../decisions/UnsettledReviewCard";
import OperatorWaitCard, { OperatorWaitItem } from "../decisions/OperatorWaitCard";
import NoticesPage from "../notices/NoticesPage";
import { machinePressureNotice, type MachineResourceState } from "../runtime/machinePressure";

/**
 * The fixtures are the operator's ACTUAL screenshot, transcribed.
 *
 * Inventing plausible data would render a surface nobody has ever seen. The
 * point of looking is to look at what they looked at, so the counts, the
 * repeated worker names and the waiting times come from 01a04943's screenshot.
 */
/** HELP is a service desk, and every other project is not. */
const harnessAudience: ReadAudience = async (issueKey) => (issueKey.startsWith("HELP") ? "requester" : "project");

const now = Math.floor(Date.now() / 1000);

const waitingEmail: UnansweredEmailTask = {
  task_id: "01a0492a-5966-72f3-8b60-68a5b395d494",
  title: "It does not seem like worker's state is being updated in mobile on the picker (+2 related)",
  sender_name: "Bradford Schleifer",
  sender_address: "bschleifer@rcg.org",
  received_at: now - 340_000,
  drafted: true,
  sending: false,
  draft_id: "draft-1",
  draft_body: [
    "Both are sorted, though the picker one wasn't quite what it looked like.",
    "",
    "The mobile picker was drawing every worker with the same default bee, and the Queen as an ordinary worker — so it looked frozen even when the state underneath was current. It now uses the same component as the desktop roster, so the two can't drift apart again.",
    "",
    "The \"busy but showing as resting\" one was fixed the same evening you wrote in. A worker that had finished and one that still had something running both said \"Resting\". It now says \"Resting · task running\" when something is still going.",
    "",
    "Both are live on the Hive your phone uses, and in 0.9.1 and 0.9.2.",
    "",
    "One thing I haven't done: I couldn't find any case where the state genuinely stopped updating, so if it still looks stale on your phone, tell me and I'll dig again.",
  ].join("\n"),
  worker_name: "Swarm Next",
  thread_count: 3,
  delivery_failure: null,
};

/** The rows that lost their names on a real Hive (2026-12-30), and the longest state beside a long name. */
const workerNameRows: Worker[] = ([
  ["Queen", { attention_state: "with_operator", last_output_at: now - 60 }],
  ["Architecture", { attention_state: "resting", last_output_at: now - 1_260 }],
  ["Platform", { attention_state: "awaiting_operator", held_for_answer_since: now - 240, provider_activity: "active" }],
  ["RCG Development Installer", { attention_state: "awaiting_operator", held_for_answer_since: now - 240, provider_activity: "active" }],
  ["Orchestrator", { attention_state: "buzzing", reply_model: "claude-fable-5-2" }],
  ["Scout", { attention_state: "sleeping", running: false }],
] satisfies [string, Partial<Worker>][]).map(([name, patch], index) => ({
  ...demoWorkers[0], running: true, turn_failure: undefined, permission_prompt: undefined, ...patch, id: `worker-name-${index}`, name,
}));

const briefings: HeldBriefing[] = [
  ["Watch face generator: procedural texture engines", "BFG Watchfaces", 2_460],
  ["Watch face app: detect and select the target watch; scope My Faces to the device", "BFG Watchfaces", 2_460],
  ["Watch face app: complication spacing should control both axes", "BFG Watchfaces", 2_460],
  ["Watch face app: the localhost demo is the spec for the shipped APK", "BFG Watchfaces", 2_460],
  ["MCP: let the coach correct a logged set's load, the way the History correction form already can", "Sculpt Studio", 1_260],
  ["Watch face app: rewrite all UI copy for end users, not developers", "BFG Watchfaces", 1_020],
  ["Plates show on the rest card but not the active card; RPE grid overflows the correction form", "Sculpt Studio", 900],
].map(([title, worker, age], index) => ({
  task_id: `briefing-${index}`,
  title: title as string,
  worker_id: `worker-${worker as string}`,
  worker_name: worker as string,
  queued_at: now - (age as number),
  reason: "worker_already_working",
  blocked_by: null,
}));

const queenInput: DecisionRequest = {
  id: "decision-1",
  hive_id: "hive-1",
  requesting_worker_id: "queen",
  task_id: "task-plates",
  kind: "input",
  urgency: "normal",
  title: "Plate breakdown and the RPE grid — the interview you asked for",
  summary: "You said to interview you on the three workout screenshots. I read all three first: plates render on the rest card and not on the active card, which explains both plate emails at once. The RPE overflow is separate. Four questions, none of which I can answer for you.",
  reason: "",
  risk: "",
  evidence: "Screenshot_20260828-084330.png — Rest card, Barbell hip thrust, 0:40.",
  suggested_action: "Answer the four questions",
  allowed_actions: ["Answer the four questions"],
  deadline: null,
  state: "pending",
  resolution_action: null,
  resolution_note: "",
  resolved_by_operator_id: null,
  created_at: now - 600,
  updated_at: now - 600,
  resolved_at: null,
  delivery_state: "delivered",
};


/**
 * The four machine states, side by side.
 *
 * Waiting for a real box to run out of memory is not a way to check what the
 * warning looks like, and the Normal case is the ONLY one an operator ever
 * sees by accident — so the three that matter had never been looked at. The
 * numbers are a plausible 32 GiB developer machine at each threshold from
 * crates/swarm-api/src/runtime.rs: advisory at 85% used or PSI 2, critical at
 * 95% or PSI 10.
 */
const machineFixture = (
  pressure: "normal" | "advisory" | "critical" | "unavailable",
  used: number | null,
  psi: number | null,
  load: number,
) => ({
  kind: "ready" as const,
  resources: {
    sampled_at: Math.floor(Date.now() / 1000),
    policy: { mode: "observe_only", advisory_percent: 85, critical_percent: 95 },
    api: { resident_memory_bytes: 92 * 1024 * 1024, pressure: "normal" },
    terminal_host: { resident_memory_bytes: 48 * 1024 * 1024, pressure: "normal" },
    machine: {
      memory_total_bytes: 32 * 1024 ** 3,
      memory_available_bytes: 3 * 1024 ** 3,
      memory_used_percent: used,
      swap_total_bytes: 8 * 1024 ** 3,
      swap_used_bytes: 3 * 1024 ** 3,
      swap_used_percent: 37.5,
      load_average: [load, load - 0.4, load - 0.9] as [number, number, number],
      logical_cpus: 4,
      memory_pressure_avg10: psi,
      cpu_pressure_avg10: 1.1,
      io_pressure_avg10: 0.4,
      pressure,
    },
  },
}) as MachineResourceState;

const MACHINE_STATES: { name: string; state: MachineResourceState }[] = [
  { name: "Normal — 41% used, no stall. The header must stay silent.", state: machineFixture("normal", 41, 0.1, 1.2) },
  { name: "Advisory — 88% used, stall 3.2%. Warns BEFORE the crash.", state: machineFixture("advisory", 88, 3.2, 7.3) },
  { name: "Critical — 96% used, stall 14.8%. The box is about to go.", state: machineFixture("critical", 96, 14.8, 22.6) },
  { name: "Unavailable — the machine block came back with nothing readable.", state: machineFixture("unavailable", null, null, 0) },
  { name: "Failed — the resource request itself did not come back.", state: { kind: "failed" } },
  { name: "Loading — silent on purpose, so it does not flash on every page load.", state: { kind: "loading" } },
];

/**
 * The Connections card, against fixtures rather than a Hive.
 *
 * It is given its loader, because it reads for itself. The failed-read state is
 * the one most worth looking at — an empty list is the reassuring answer and
 * would be a lie — and no real API response can produce it.
 */
const switchboardStates: [string, () => Promise<SwitchboardConnection>][] = [
  ["No key yet.", async () => ({ state: "no_key", address: "https://switchboard.example/mcp", client_id: null, public_key: null, thumbprint: null, looked_at: null, problem: null })],
  ["The key is made; the client id comes back from the agent's card.", async () => ({
    state: "waiting_for_client_id",
    address: "https://switchboard.example/mcp",
    client_id: null,
    public_key: '{"crv":"P-256","kty":"EC","x":"f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU","y":"x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0"}',
    thumbprint: "oKIywvGUpTVTyxMQ3bwIIeQUudfr_CkLMjCE19ECD-U",
    looked_at: null,
    problem: null,
  })],
  ["Connected.", async () => ({ state: "connected", address: "https://switchboard.example/mcp", client_id: "sbb_example", public_key: "{}", thumbprint: "x", looked_at: 1798216000, problem: null })],
  ["Connected, and the last look for tasks failed.", async () => ({ state: "connected", address: "https://switchboard.example/mcp", client_id: "sbb_example", public_key: "{}", thumbprint: "x", looked_at: 1798216000, problem: "The switchboard no longer accepts this Hive. The operator can check the agent's card there, and connect again in Settings, Integrations, Agent switchboard." })],
  ["The read failed.", async () => { throw new Error("offline"); }],
];

const connectedTools: Connection[] = [
  {
    id: "01a04a00-0000-7000-8000-000000000001",
    name: "Claude Desktop",
    connected_at: now - 86_400 * 3,
    last_seen_at: now - 900,
  },
  {
    id: "01a04a00-0000-7000-8000-000000000002",
    name: "VS Code",
    connected_at: now - 86_400 * 11,
    last_seen_at: now - 86_400 * 6,
  },
];




/**
 * The card that escaped the measure.
 *
 * It is in the fixture BECAUSE it escaped: the earlier fix capped four card
 * classes by name and this one was not among them, so it rendered full width
 * beside content capped at 880 and the operator saw three widths on one screen.
 * A surface that renders only the cards someone remembered cannot catch that.
 */
const agedBlock: BlockedEscalation[] = [
  {
    task_id: "01a04a00-0000-7000-8000-0000000000aa",
    title: "Add FLEET_PR_TOKEN so sync-propagate can open its PR — and run the success path for the first time",
    worker_name: "Codex Shared Config",
    workspace: "/workspace/codex-shared-config",
    blocked_for_seconds: 13 * 3600,
  },
];

/**
 * Invented content for the picture that goes in the README.
 *
 * The `needs-you` fixture above is transcribed from the operator's real screen
 * on purpose — that is what makes it useful for DEBUGGING, and exactly what
 * makes it unpublishable. It carries their name, a real reply, real project
 * names and a real credential name. Two surfaces, two jobs.
 */
/** Every callback a surface needs and a picture never uses. */
const noop = () => undefined;
const asyncNoop = async () => undefined;


/** Invented waits for the typed-waits surface: two to do, one silent, two of Queen's past her limit. */
function typedWaits(): OperatorWait[] {
  const now = Math.floor(Date.now() / 1000);
  return [
    {
      task_id: "typed-wait-1",
      task_title: "Phase E: build the sync configuration",
      worker_name: "Network",
      asked_by: { worker_id: "worker-network", name: "Network" },
      needs: "Sign in to the identity portal and approve the second step",
      // What the worker wrote beyond the wait's own lines (ADR 0255).
      details: "The sync agent is installed and its first step is approved.\nIn the identity portal, open Hybrid sync, choose the pending configuration, and press Approve. It asks for your second factor.",
      waiting_since: now - 2 * 86_400,
    },
    {
      task_id: "typed-wait-joined",
      task_title: "Remote-desktop rollout",
      worker_name: "Network",
      needs: "Regenerate the five clients in the console",
      details: "In the console, open Clients, choose each of the five, and press Regenerate. Then say Done here.",
      waiting_since: now - 4 * 3_600,
      asked_on: demoDecision.id,
    },
    { task_id: "typed-wait-2", task_title: "Publish the privacy policy", worker_name: "Watch faces", asked_by: { worker_id: "worker-queen", name: "Queen" }, needs: "Test the build on a second person's watch and say whether it binds", waiting_since: now - 3_600 },
    // Three Rechecks found no answer (ADR 0221).
    { task_id: "typed-wait-3", task_title: "Ship the store build", worker_name: null, asked_by: { worker_id: "worker-field", name: "Field Notes" }, needs: "the build approved for release", waiting_since: now - 9 * 86_400, silence: { party: "App Review", rechecks: 3 } },
    // Queen's own work, past her limit (ADR 0249): nothing to press.
    { task_id: "typed-wait-4", task_title: "Afrikaans choir page spells sheet music the Dutch way", worker_name: "Orchard Web", needs: "Queen has left this review untouched past her limit, 2026-12-11 16:05 America/New_York (ADR 0249). Ask her at her prompt, or move it yourself.", waiting_since: now - 3 * 3_600, queen_late: { state: "review", due_at: now - 3_600 } },
    { task_id: "typed-wait-5", task_title: "Route the donate page ticket", worker_name: null, needs: "Queen has left this draft untouched past her limit, 2026-12-12 08:00 America/New_York (ADR 0249). Ask her at her prompt, or move it yourself.", waiting_since: now - 11 * 3_600, queen_late: { state: "draft", due_at: now - 3_600 } },
  ];
}

export type Surface = { id: string; title: string; why: string; render: () => ReactNode };

/** Filed times for the unsettled fixture, spread the way the real rows are. */
const FILED = Math.floor(Date.now() / 1000) - 7 * 24 * 60 * 60;

/** An invented release script for the command card fixture (ADR 0187). */
const demoReleaseScript = [
  "#!/bin/sh",
  "# Deploys one Orchard service to a slot and waits for it to answer.",
  "set -eu",
  "service=\"$2\"",
  "slot=\"$4\"",
  "wait_seconds=\"${6:-300}\"",
  "token=\"$(op read 'op://Orchard/release-bot/credential')\"",
  "./bin/orchard-deploy --service \"$service\" --slot \"$slot\" --token-stdin <<EOF",
  "$token",
  "EOF",
  "./bin/orchard-wait --service \"$service\" --slot \"$slot\" --timeout \"$wait_seconds\"",
  "",
].join("\n");

export const SURFACES: Surface[] = [
  { id: "apiary-watch", title: "Watching a Hive", why: "Fictional live window; no stream and no Hive. The frame, the tools, and how much room the terminal gets.", render: () => <ApiaryWatchFixture /> },
  {
    id: "shared-waits",
    title: "Shared work waits (ADR 0119)",
    why: "The Tasks board as an Apiary member, with invented shared work waiting on an outside party and on two Hives' operators",
    render: () => {
      const board = SURFACES.find((surface) => surface.id === "tasks")?.render();
      return isValidElement<{ hiveIdentity?: HiveIdentity }>(board) ? <SharedWaitsFixture board={board} /> : null;
    },
  },
  {
    id: "reviews-behind-tasks",
    title: "Reviews behind another task (ADR 0248)",
    why: "Invented reviews held behind shared work, held work and work past its limit: each row says what it waits on and who moves that",
    render: () => <ReviewsBehindBoard />,
  },
  {
    id: "held-releases",
    title: "Merged work whose release waits (ADR 0280)",
    why: "Invented parked work: two tasks ship after another repository's task, and one waits for nothing. Each row says what it ships after and who moves that",
    render: () => <ReviewsBehindBoard tab="awaiting_release" open="held-swap" />,
  },
  { id: "keeper-observations", title: "Keeper observation recovery", why: "Fictional unavailable, retained and recovered Apiary information.", render: () => <KeeperObservationFixture /> },
  { id: "member-observations", title: "Member observation recovery", why: "Fictional missing status and recovery without reconnecting membership.", render: () => <KeeperObservationFixture member /> },
  { id: "member-sync-settings", title: "Member synchronization stopped", why: "Fictional refused credential: the step it stopped at and when it tries again.", render: () => <MemberSyncSettingsFixture /> },
  { id: "handoff-recovery", title: "Handoff failure and recovery", why: "Fictional lost command replies, retained drafts and explicit status checks.", render: () => <HandoffRecoveryFixture /> },
  { id: "apiary-setup-status", title: "Shared setup without mandatory Jira", why: "Fictional optional integration, policy failure and recovery states.", render: () => <ApiarySetupStatusFixture /> },
  { id: "invitation-recovery", title: "Invitation status recovery", why: "Read-only fictional status failure and explicit recovery.", render: () => <InvitationRecoveryFixture /> },
  { id: "join-apiary", title: "Accept policy and join", why: "Fictional approved invitation and confirmed membership recovery.", render: () => <JoinApiaryFixture /> },
  { id: "render-recovery", title: "Display failure recovery", why: "Fictional rendering failure without a Hive, update or worker restart.", render: () => <RenderRecoveryFixture /> },
  {
    id: "task-previews",
    title: "Task image previews",
    why: "fictional linked images remain readable while one download is held",
    render: () => <TaskPreviewFixture />,
  },
  { id: "support-feedback", title: "Private support feedback", why: "Review, delivery, retry and local retention with fictional data only.", render: () => <SupportFeedbackFixture /> },
  { id: "session-recovery", title: "Saved-session connection recovery", why: "Unavailable check and explicit retry, without a Hive or a new credential.", render: () => <SessionRecoveryFixture /> },
  { id: "session-recovery-phone", title: "Phone saved-session recovery", why: "Connection recovery at 390px with fictional transport only.", render: () => <iframe title="Phone session recovery" src="/harness.html?surface=session-recovery" style={{ display: "block", width: 390, height: 844, border: 0 }} /> },
  {
    id: "composer-source", title: "Composer source recording failure", why: "Synthetic narrow layout; no terminal or API writes.",
    render: () => <main className="composer-source-fixture" style={{ maxWidth: 390, padding: 16 }}>
      <style>{".composer-source-fixture .mobile-terminal-composer { display: block; }"}</style>
      <h1>Composer source fixture</h1>
      <p>Isolated narrow layout. Send simulates accepted input and failed source recording; no worker receives text.</p>
      <MobileTerminalComposer connectionState="connected" onInput={() => true} onRecordSubmission={async () => { throw new Error("fixture unavailable"); }} />
    </main>,
  },
  {
    id: "terminal-recovery", title: "Terminal recovery outcome", why: "Synthetic saved recovery result; no provider or Hive.",
    render: () => <main style={{ padding: 16, height: "100dvh", display: "flex", flexDirection: "column" }}>
      <h1>Recovery result fixture</h1>
      <p>Synthetic recovery evidence. Not a live provider test.</p>
      <div style={{ flex: 1, minHeight: 0 }}><TerminalView busy={false} operatorToken="fixture-only" session={{
        session_id: "fixture-terminal-recovery", running: true,
        confirmed_selection: new URLSearchParams(location.search).get("confirmed") === "1"
          ? { revision: 2, conversation: "fixture-later-selected-conversation" } : undefined,
        recovery_outcome: new URLSearchParams(location.search).get("outcome") === "restored"
          ? { state: "restored", conversation: "fixture-restored-conversation", via_continue: true }
          : { state: "manual", reason: "unexpected_conversation" },
      }} /></div>
    </main>,
  },
  { id: "performance-evidence", title: "Browser and server performance evidence", why: "Synthetic simultaneous, stale and unavailable evidence; no live profiling", render: () => <PerformanceEvidenceFixture /> },
  { id: "terminal-burst", title: "Terminal burst application", why: "Bounded synthetic packets through the real parser; no live workers", render: () => <TerminalBurstFixture /> },
  { id: "check-gate", title: "Check gate", why: "Fictional level; add ?checkGate=locked for a member whose Apiary sets it. Nothing is saved.", render: () => <CheckGateSettings operatorToken="fixture" /> },
  { id: "terminal-history", title: "Terminal history retention", why: "Fictional 14 days in effect; add ?terminalHistory=locked for a member whose Apiary sets 3 days its host has not taken yet. Nothing is saved.", render: () => <TerminalHistorySettings operatorToken="fixture" /> },
  { id: "worker-model", title: "Worker model", why: "Fictional model with three workers still on another; add ?workerModel=locked for a member whose Apiary sets it. Nothing is saved.", render: () => <WorkerModelSettings operatorToken="fixture" /> },
  { id: "worker-remote-control", title: "Remote Control", why: "Off, as a Hive starts; add ?remoteControl=on for one whose workers connect to it. Nothing is saved.", render: () => <WorkerRemoteControlSettings operatorToken="fixture" /> },
  { id: "spare-workers", title: "Spare workers", why: "The defaults, 70 and 85. Nothing is saved.", render: () => <SpareWorkersSettings operatorToken="fixture" /> },
  { id: "queen-releases", title: "Queen releases", why: "Off, as a Hive starts; add ?queenReleases=on for one where Queen's review releases code. Nothing is saved.", render: () => <QueenReleasesSettings operatorToken="fixture" /> },
  { id: "queen-grants", title: "Queen grants", why: "Off, as a Hive starts; add ?queenGrants=on for one whose Queen grants command cards for reviewed work. Nothing is saved.", render: () => <QueenGrantsSettings operatorToken="fixture" /> },
  { id: "queen-ticket-updates", title: "Ticket updates", why: "Off, as a Hive starts; add ?ticketUpdates=on for one whose Queen posts replies that only state a fact. Nothing is saved.", render: () => <QueenTicketUpdatesSettings operatorToken="fixture" /> },
  { id: "worker-skills", title: "Swarm skills", why: "Both of Swarm's skills on, as a Hive starts; add ?swarmSkills=off for one whose checkpoint is off. Nothing is saved.", render: () => <WorkerSkillsSettings operatorToken="fixture" /> },
  { id: "task-reads", title: "Task reads", why: "Off, as a Hive starts; add ?taskReads=on for one whose workers read production for their task unasked. Nothing is saved.", render: () => <TaskReadsSettings operatorToken="fixture" /> },
  { id: "prompt-passes", title: "Permission prompts", why: "Read-only commands asking, as a Hive starts; add ?promptPasses=on for one where they pass. Nothing is saved.", render: () => <PromptPassSettings operatorToken="fixture" /> },
  { id: "settings-restart", title: "Settings need a restart", why: "One worker started before Queen releases was turned on; ?settings=several for three workers behind five settings. Nothing is restarted.", render: () => <SettingsRestartFixture /> },
  { id: "engine-auto-update", title: "Worker engine updates itself", why: "A waiting engine update held up by a worker mid-turn; ?state=off, ?state=updated, ?state=partway, ?state=day or ?state=restart (the engine named four workers: Swarm vouches for one, says why three hold it, and brought back one it stopped) for the other states and the Needs you item. Nothing is stopped.", render: () => <EngineAutoUpdateFixture /> },
  { id: "provider-updates", title: "Claude update", why: "Two workers behind Claude 2.1.310 that Swarm moves itself; ?state=refused for one Claude refused, ?state=mixed for a Codex worker beside them; ?state=mixed-refused for both; ?state=many for five Codex workers. Nothing is restarted.", render: () => <ProviderUpdatesFixture /> },
  { id: "queen-autonomy-locked", title: "Queen autonomy set by the Apiary", why: "Fictional member whose Keeper sets the Night Watch level; nothing is saved.", render: () => <QueenAutonomyLockFixture /> },
  { id: "night-watch", title: "Night Watch schedule", why: "isolated schedule editor; saves are fixture responses only", render: () => <section className="settings-card"><NightWatchSettings operatorToken="fixture" /></section> },
  {
    id: "terminal-pool",
    title: "Terminal renderer pool lifecycle",
    why: "Eight synthetic workers for cold-return evidence wiring; not a production performance benchmark.",
    render: () => <TerminalPoolFixture />,
  },
  {
    id: "developer-dogfood",
    title: "Developer Dogfood",
    why: "Isolated diagnostics and opt-in warm-pool controls; no live workers or Hive requests.",
    render: () => <DeveloperDogfoodWorkspace operatorToken="fixture-only" runtime={{ enabled: true, version: "fixture-dev", state: "idle", reload_available: false, source_revision: "fixture-revision", source_dirty: false, deployed_source_published: false }} version="fixture-dev" reachable />,
  },
  {
    id: "terminal-handoff",
    title: "Terminal Resume Here",
    why: "real terminal UI over synthetic v4 messages; add &terminalControl=elsewhere for a passive view. No engine or provider is exercised",
    render: () => <main style={{ padding: 16, height: "100dvh", display: "flex", flexDirection: "column" }}>
      <h1>Terminal handoff fixture</h1>
      <p>Invented terminal. No Hive, worker, or provider. This tests browser wiring, not engine ownership.</p>
      <div style={{ display: "flex", flexDirection: "column", flex: 1, minHeight: 0 }}><TerminalView session={{ session_id: "fixture-terminal-handoff", running: true }} operatorToken="fixture-only" busy={false} /></div>
    </main>,
  },
  {
    id: "terminal-handoff-phone",
    title: "Phone terminal handoff",
    why: "Real terminal and composer in a 390px viewport; fictional transport only, not native device acceptance.",
    render: () => <iframe title="Phone terminal handoff preview" src={`/harness.html?surface=terminal-handoff&terminalControl=${new URLSearchParams(location.search).get("terminalControl") === "elsewhere" ? "elsewhere" : "owned"}`}
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "terminal-composer",
    title: "Terminal composer recovery",
    why: "Fictional input refusals, reconnect and source-record failures; no provider or upload.",
    render: () => <TerminalComposerFixture />,
  },
  {
    id: "terminal-composer-phone",
    title: "Phone composer recovery",
    why: "390px recovery layout with actual controls and fictional callbacks, not native keyboard acceptance.",
    render: () => <iframe title="Phone composer recovery preview" src="/harness.html?surface=terminal-composer"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "terminal-questions",
    title: "Terminal question transitions",
    why: "synthetic narrow/wide ANSI repaint and snapshot recovery; not a captured Claude AskUser trace",
    render: () => <TerminalQuestionsFixture />,
  },
  {
    id: "unsettled-review",
    title: "Finished work nothing has settled",
    why: "eleven real rows, the count and title lengths the operator was actually looking at when they said 'no clear which worker ... I cannot scan it to know what i needed'. The three-row fixture this replaces had short titles and could not have produced any of the three faults",
    render: () => (
      <UnsettledReviewCard
        onOpenTask={() => {}}
        /*
         * THE SHAPE IS TRANSCRIBED FROM THE FAILING CASE; THE WORDS ARE NOT.
         *
         * Everything that produces the symptom is copied from the eleven rows
         * on the operator's Hive: eleven rows, six workers distributed 3/2/2/2/1/1,
         * reasons repeating 7/2/2, and title lengths that dominate the real ones
         * rank for rank — the longest is the real 172 characters. So this cannot
         * be a fixture chosen to pass: every dimension that made the card fail is
         * present at full strength.
         *
         * The TEXT is invented, and that is not squeamishness. This repository is
         * public. The real titles name client projects, an unreleased migration,
         * and one unfixed auth-redirect defect in a named production app — docs/38
         * lists "client and project names" among the things a published capture
         * must not carry, and a harness capture is meant to be safe by
         * construction rather than by inspection. Git makes that permanent.
         */
        waiting={[
          { task_id: "u1", title: "C2: app shell — no basePath, assetPrefix, app/[area] with the area validated as bud|leaf", workspace: "/workspace/orchard", worker_name: "Field Notes", kind: "code_no_deployment", reason: "it recorded commits that touch code, and no deployment", created_at: FILED + 0 },
          { task_id: "u2", title: "C3: middleware normalization — a status mismatch redirects, never 404s", workspace: "/workspace/orchard", worker_name: "Field Notes", kind: "code_no_deployment", reason: "it recorded commits that touch code, and no deployment", created_at: FILED + 14 },
          { task_id: "u3", title: "A2b: orchard-web — one mobile menu control, not two (split from A2, which fixed Meadow only)", workspace: "/workspace/orchard", worker_name: "Hedgerow", kind: "claim_unapproved", reason: "a claim that nothing was deployed, which nobody has approved", created_at: FILED + 1679 },
          { task_id: "u4", title: "A10c: orchard-web — five bare redirect('/login') calls; the client path is already correct", workspace: "/workspace/orchard", worker_name: "Hedgerow", kind: "claim_unapproved", reason: "a claim that nothing was deployed, which nobody has approved", created_at: FILED + 2231 },
          { task_id: "u5", title: "A10d: Meadow — save controls send ?next= but the sign-in screen only reads ?redirect=, so the return path is silently discarded", workspace: "/workspace/orchard", worker_name: "Meadow", kind: "nothing_reported", reason: "nobody reported what this work produced", created_at: FILED + 2250 },
          { task_id: "u6", title: "A13: retire the legacy tblNavigation sync — 83 dead rows that actively mislead", workspace: "/workspace/orchard", worker_name: "Orchard API", kind: "claim_unapproved", reason: "a claim that nothing was deployed, which nobody has approved", created_at: FILED - 56 },
          { task_id: "u7", title: "B6: nav catalog rows for the target IA, with role security entries", workspace: "/workspace/orchard", worker_name: "Orchard API", kind: "claim_unapproved", reason: "a claim that nothing was deployed, which nobody has approved", created_at: FILED + 0 },
          { task_id: "u8", title: "Reserve a native user id range so POST /api/users stops drawing from the mirrored legacy sequence — migration, orchard-data owns it", workspace: "/workspace/orchard", worker_name: "Orchard API", kind: "claim_unapproved", reason: "a claim that nothing was deployed, which nobody has approved", created_at: FILED + 5300 },
          { task_id: "u9", title: "C4: gateway route prefixes for /bud and /leaf", workspace: "/workspace/orchard", worker_name: "Orchard Web", kind: "claim_unapproved", reason: "a claim that nothing was deployed, which nobody has approved", created_at: FILED + 28 },
          { task_id: "u10", title: "A5c: orchard-web — a media-progress producer the original A5 brief missed entirely", workspace: "/workspace/orchard", worker_name: "Orchard Web", kind: "claim_unapproved", reason: "a claim that nothing was deployed, which nobody has approved", created_at: FILED + 2340 },
          { task_id: "u11", title: "A transition note reaches task history but not the worker's briefing — two workers confirmed it independently, and an undelivered instruction is indistinguishable from none", workspace: "/workspace/orchard", worker_name: "Windfall", kind: "nothing_reported", reason: "nobody reported what this work produced", created_at: FILED + 7521 },
        ]}
      />
    ),
  },
  {
    id: "runtime-dialogs",
    title: "Runtime confirmations and broadcast drafts",
    why: "Fictional local callbacks only: keyboard containment, cancellation and draft recovery; no worker messages or updates.",
    render: () => <RuntimeDialogsFixture />,
  },
  {
    id: "whats-new",
    title: "What's New, at the width it actually renders",
    why: "1.0.0 printed its bullets' `**bold**` as literal asterisks, and the 760px width rule had been dead since it was written -- .dialog is defined later in the stylesheet and won on order",
    render: () => (
      <WhatsNewModal
        onDismiss={() => {}}
        releases={[{
          version: "1.0.0",
          notes: [
            // Bold at the START of a bullet: this is the shape 1.0.0 shipped,
            // and the shape that also has to survive the sentence capital.
            { summary: "**Feedback goes to GitHub.** The feedback dialog now files a real issue on the repository, and tells you where it went — including when it could not get there, instead of silently keeping it local", kind: "feat", needs_worker_engine_update: false },
            { summary: "**From 0.8.x — every worker session ends.** You are on the older terminal protocol, and the app and the worker engine have to be swapped together. The command is the same; there is nothing extra to run", kind: "feat", needs_worker_engine_update: false },
            // Code, and an identifier an italic rule would have eaten.
            { summary: "Check which you are on with `cat ~/.local/lib/swarm/current/VERSION` before installing", kind: "feat", needs_worker_engine_update: true },
            { summary: "A store failure is reported as what it was — the blanket \"temporarily unavailable\" that swallowed every underlying error in email_reply_deliveries now records the actual cause", kind: "fix", needs_worker_engine_update: false },
            { summary: "**A page load stops replaying the whole event history.** Opening the control room on a phone read thousands of entries to show the newest sixteen", kind: "fix", needs_worker_engine_update: false },
          ],
        }]}
        earlier={[
          { version: "1.0.0", notes: [{ summary: "**Feedback goes to GitHub.** The dialog files a real issue", kind: "feat", needs_worker_engine_update: false }] },
          { version: "0.9.2", notes: [{ summary: "An update confirms Swarm has actually stopped before replacing it", kind: "fix", needs_worker_engine_update: false }] },
        ]}
      />
    ),
  },
  {
    id: "worker-row",
    title: "The worker row at phone width",
    why: "the operator ruled it down to the name and Work here; everything else competed with them across a 390px screen",
    render: () => (
      // The real header trigger and the real context bar, in the classes the
      // product puts them in, so the mobile rules under test actually apply.
      <div className="workspace-header">
        <div><p className="eyebrow">Persistent terminal</p><div className="workspace-heading"><h2>BFG Watchfaces</h2></div></div>
        {/* BOTH CASES, because the line has two SOURCES even though it is now
            one element: the task a worker is carrying, and the repository it
            works in when it is carrying nothing. Measuring one of them is a
            check that cannot fail for the other, which is how the last
            regression shipped — the fixture only ever rendered the task. */}
        <button className="mobile-worker-switcher-trigger" type="button" aria-haspopup="dialog" aria-label="Switch worker, current BFG Watchfaces">
          <span className="worker-avatar" />
          <span>
            <span className="mobile-worker-task">Build the catalog service: anonymous submit, moderation queue</span>
            <strong>BFG Watchfaces</strong>
          </span>
          <span aria-hidden="true">⌄</span>
        </button>

        <WorkerContextBar
          worker={demoWorkers[0]}
          engagement={{ deviceClass: "desktop", detail: "another desktop is driving this worker" }}
          onClaim={() => {}}
        />
      </div>
    ),
  },
  {
    id: "worker-header",
    title: "The desktop header above a worker's terminal",
    why: "Three sections with one job each (ADR 0356). Its height never changes with what it says, or the terminal under it would be resized on every switch.",
    render: () => <WorkerHeaderStates />,
  },
  {
    id: "worker-names",
    title: "Worker names beside every length of state",
    why: "Each rail width, less the 15px a desktop scroll bar takes: a name is never cut or broken inside a word, and the list never scrolls sideways.",
    render: () => (
      <div style={{ display: "flex", flexWrap: "wrap", gap: 24 }}>
        {[220, 286, 400].map((width) => (
          <aside key={width} className="control-rail" style={{ width, height: "auto" }}>
            <div className="rail-context">
              <div className="worker-list" style={{ marginRight: 15 }}>
                {workerNameRows.map((worker) => (
                  <WorkerRosterItem key={worker.id} worker={worker} selected={worker.name === "Queen"} detail="Scope and build video as a shared service" workSummary="1 active · 3 review · 14 waiting" busy={false} onOpen={() => {}} onStart={() => {}} onStop={() => {}} />
                ))}
              </div>
            </div>
          </aside>
        ))}
      </div>
    ),
  },
  {
    id: "worker-row-no-task",
    title: "The worker row with no task in flight",
    why: "the second line falls back to the repository name; measuring only the task case is how the last regression shipped",
    render: () => (
      <div className="workspace-header">
        <div><p className="eyebrow">Persistent terminal</p><div className="workspace-heading"><h2>BudgetBug</h2></div></div>
        <button className="mobile-worker-switcher-trigger" type="button" aria-haspopup="dialog" aria-label="Switch worker, current BudgetBug">
          <span className="worker-avatar" />
          <span>
            <span className="mobile-worker-task">budgetbug</span>
            <strong>BudgetBug</strong>
          </span>
          <span aria-hidden="true">⌄</span>
        </button>
      </div>
    ),
  },
  {
    id: "nav-panels",
    title: "Rail panels in the mobile nav",
    why: "below 680px the nav is a 5-column grid and these panels are grid children, so each was laid out in one column — a fifth of the screen",
    render: () => (
      // The real nav container. Buttons stand in for its five tabs so the grid
      // has the columns it really has.
      <nav className="surface-nav" aria-label="Harness nav">
        <button type="button"><span>Needs you</span></button>
        <button type="button" className="selected"><span>Workers</span></button>
        <button type="button"><span>Tasks</span></button>
        <button type="button"><span>Settings</span></button>
        <button type="button"><span>System</span></button>
        <StaleBundleNotice
          stale
          serverVersion="0.9.2-dev-df05c92f7378-20260829191026-560886"
          dismissed={null}
          onDismiss={() => {}}
        />
      </nav>
    ),
  },
  {
    id: "decision-interview",
    title: "Fictional decision interview",
    why: "Selected, unselected and custom answers in both themes; no Hive mutations",
    render: () => <DecisionInterviewFixture />,
  },
  {
    id: "decision-clarification",
    title: "Fictional decision clarification",
    why: "Ask without deciding; failed-send draft recovery and an attributed explanation, without Hive access",
    render: () => <DecisionClarificationFixture />,
  },
  {
    id: "decision-clarification-phone",
    title: "Phone clarification",
    why: "Question and reply controls at a real 390px frame width",
    render: () => <iframe title="Phone decision clarification" src="/harness.html?surface=decision-clarification" style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "order-card",
    title: "A card that records an order",
    why: "What the operator said and what a press saves, both on the card's face; the second card saves the words as they were said.",
    render: () => {
      const card = (id: string, order: NonNullable<DecisionRequest["order"]>): DecisionRequest => ({
        ...demoDecision, id, kind: "approval", order, title: `Record an order: ${order.saved}`,
        summary: "Record this order makes it binding until you lift it on the board. Queen then follows it and the board lists it.",
        suggested_action: "Record this order", allowed_actions: ["Record this order"], questions: [],
        risk: "An order binds Queen until it ends or you lift it. Lifting it is one press on the board, and nothing else changes when it is recorded.",
      });
      return (
        <DecisionInbox
          decisions={[
            card("order-both", { said: "if I approve a release you can automatically approve teh undo, I dont need to approve that too", saved: "After I approve a production release, Queen may approve going back to what was live just before it, without asking me again. A new fix or a database restore is not covered." }),
            card("order-same", { said: "Only main workers tonight", saved: "Only main workers tonight" }),
          ]}
          tasks={[]} workers={demoWorkers} busy={false} onResolve={async () => undefined}
        />
      );
    },
  },
  {
    id: "jira-discussion",
    title: "A ticket's Jira discussion",
    why: "a service desk ticket, where the person who raised it sees every comment that is not staff only, and a project ticket, where there are no such notes",
    render: () => (
      <div className="attention-workspace">
        {["HELP-204", "WEB-12"].map((issueKey) => (
          <JiraDiscussion
            key={issueKey} taskId={issueKey} issueKey={issueKey} onReadAudience={harnessAudience}
            onAdd={async () => ({ state: "delivered" })}
            onFetch={async () => [
              { id: "1", author_name: "Robin Vale", body: "The map is blank on my phone.", created_at: "2026-10-22T12:00:00Z", updated_at: "2026-10-22T12:00:00Z" },
              { id: "2", author_name: "Wren Hollis", body: "The font is missing from the shared folder.", created_at: "2026-10-22T12:09:00Z", updated_at: "2026-10-22T12:09:00Z", staff_only: issueKey === "HELP-204" },
            ]}
          />
        ))}
      </div>
    ),
  },
  {
    id: "needs-you",
    title: "Needs you",
    why: "an email draft, Jira replies, a Jira resolution and a GitHub review waiting for the operator, and an actionable request; waiting work is on the separate Queues fixture",
    render: () => (
      <div className="attention-workspace">
        <DecisionInbox
          decisions={[queenInput]}
          tasks={[]}
          workers={[]}
          busy={false}
          additionalPendingCount={3}
          attentionCards={<>
            <UnansweredEmailAttentionCard awaiting={[waitingEmail, { ...waitingEmail, task_id: "fictional-uncertain-email", sender_name: "A Member", thread_count: 1, draft_id: null, uncertain_reply_id: "fictional-uncertain-reply" }]} busy={false} onOpenTask={() => undefined} onSendReply={() => undefined} onSaveReply={() => undefined} onRetryReply={() => undefined} onDontSend={() => undefined} onSaveAsDraft={async () => "reconnect"} onReconnectForDrafts={() => undefined} />
            <OutgoingDraftCards
              drafts={[
                { id: "fictional-email", worker_name: "Garden", thread: null, state: "waiting", error: null, revision: 1, drafted_at: 1_792_700_000, content: { kind: "email", to: ["robin.vale@example.test"], cc: ["wren@example.test"], subject: "Watering while you are away", body: "Hi Robin,\n\nThe beds are set to water at six each morning until the fourth. Nothing is needed from you.\n\nIf the tank light turns red, please call me." } },
                { id: "fictional-reply", worker_name: "Garden", thread: { sender_name: "Wren Hollis", sender_address: "wren@example.test", received_at: 1_792_690_000, task_title: "The garden map is blank" }, state: "refused", error: "draft_permission_missing", revision: 3, drafted_at: 1_792_700_010, content: { kind: "email_reply", task_id: "fictional-task", body: "Which phone are you using?" } },
                { id: "fictional-comment", worker_name: "Ledger", thread: null, state: "uncertain", error: "Jira did not confirm it, so it may have been posted", revision: 3, drafted_at: 1_792_700_020, content: { kind: "jira_comment", issue_key: "HELP-204", body: "The map loads again on phones." } },
                { id: "fictional-note", worker_name: "Ledger", thread: null, state: "waiting", error: null, revision: 1, drafted_at: 1_792_700_025, content: { kind: "jira_comment", issue_key: "HELP-204", body: "The font is missing from the shared folder; Wren can restore it.", staff_only: true } },
                { id: "fictional-project-comment", worker_name: "Ledger", thread: null, state: "waiting", error: null, revision: 1, drafted_at: 1_792_700_026, content: { kind: "jira_comment", issue_key: "WEB-12", body: "Ready for another look." } },
                { id: "fictional-ticket", worker_name: "Ledger", thread: null, state: "refused", error: "components: Component is required.", revision: 3, drafted_at: 1_792_700_030, content: { kind: "jira_issue", project_key: "HELP", issue_type: "Task", summary: "The garden map is blank on older phones", body: "It loads on newer phones only.", assignee: { account_id: "r1", name: "Robin Vale" } } },
                { id: "fictional-switchboard-task", worker_name: "Queen", thread: null, for_task: "Plan the spring garden", state: "waiting", error: null, revision: 1, drafted_at: 1_792_700_040, content: { kind: "switchboard_task", to: "openai", body: "Please draw a plan of a garden with four raised beds and a water tank.\n\nSend it back as an SVG, with the beds labelled." } },
              ]}
              mailboxes={[{ id: "a", address: "operator@example.test" }, { id: "b", address: "garden@example.test" }]}
              onReadAudience={harnessAudience}
              results={[{ id: "fictional-sent", state: "sent", error: null, key: "HELP-203", link: "https://jira.example.test/browse/HELP-203", content: { kind: "jira_comment", issue_key: "HELP-203", body: "Done." } }]}
              busy={false}
              onPress={() => undefined}
              onDrop={() => undefined}
              onReconnect={() => undefined}
              onDismissResult={() => undefined}
            />
            <JiraReplyAttentionCard
              onReadAudience={harnessAudience}
              issueUrls={new Map([["fictional-help-ticket", "https://jira.example.test/browse/HELP-204"], ["fictional-help-done", "https://jira.example.test/browse/HELP-201"]])}
              replies={[
                {
                  task_id: "fictional-help-ticket",
                  issue_key: "HELP-204",
                  project_name: "Help Desk",
                  title: "The garden map will not load on a phone",
                  worker_name: "Garden",
                  requester_name: "Robin Vale",
                  body: "The map loads again on phones. It was waiting for a font that never arrived on slow connections; it now shows without it. Reload the page and it should appear within a couple of seconds.",
                  drafted_at: 1_792_700_000,
                  resolution_held: true,
                  resolution_waiting: false, open_work: [],
                  posted: null,
                  queen_may_post_as: ["done", "deployed"],
                },
                {
                  task_id: "fictional-help-diagnosed",
                  issue_key: "HELP-206",
                  project_name: "Help Desk",
                  title: "A request arrived without a name",
                  worker_name: "Garden",
                  requester_name: "Robin Vale",
                  body: "We found the cause and have written up a fix. It is not in place yet.",
                  drafted_at: 1_792_700_020,
                  resolution_held: false,
                  resolution_waiting: false,
                  open_work: [
                    { task_id: "fictional-fix-1", title: "Send the member's name with the contact form", state: "blocked" },
                    { task_id: "fictional-fix-2", title: "Show the time a request was sent in Eastern Time", state: "awaiting_release" },
                  ],
                  posted: null,
                  queen_may_post_as: [],
                },
                {
                  task_id: "fictional-help-refused",
                  issue_key: "HELP-205",
                  project_name: "Help Desk",
                  title: "Watering report shows last week",
                  worker_name: "Garden",
                  requester_name: null,
                  body: "The report now shows this week. It was reading the cached copy from Sunday.",
                  drafted_at: 1_792_700_050,
                  resolution_held: false,
                  resolution_waiting: true, open_work: [],
                  posted: { state: "conflict", error: "permission_denied", posted_at: 1_792_700_100, resolve: false },
                  queen_may_post_as: [],
                },
              ]}
              results={[{ task_id: "fictional-help-done", issue_key: "HELP-201", state: "delivered", error: null, resolution: "delivered" }]}
              busy={false}
              onPost={() => undefined}
              onRevise={() => Promise.resolve("The map loads again. Please reload the page.")}
              onDiscard={() => undefined}
              onDismissResult={() => undefined}
              onOpenTask={() => undefined}
            />
            <JiraResolutionAttentionCard
              issueUrls={new Map([["fictional-is-ticket", "https://jira.example.test/browse/IS-10736"]])}
              held={[{
                task_id: "fictional-is-ticket",
                issue_key: "IS-10736",
                project_name: "IT: Support Requests",
                title: "Photo downloads are slow on the member site",
                held_since: 1_792_700_000,
                last_reply_at: 1_792_700_100,
                last_reply: "Photo downloads are quick again. Please try yours once more.",
                handoff: "Downloads above twenty photos are throttled by the gallery service. Batching them in groups of ten brings a 300-photo download from four minutes to forty seconds; the setting is already changed.",
              }]}
              busy={false}
              onConfirm={() => undefined}
              onWriteReply={() => undefined}
              onLeaveOpen={() => undefined}
              onOpenTask={() => undefined}
            />
            <GithubReviewAttentionCard
              owed={[{
                task_id: "fictional-review",
                url: "https://github.com/example-org/garden-app/pull/42",
                reference: "example-org/garden-app#42",
                title: "Review example-org/garden-app#42: Water the beds on a schedule",
                requested_by: "a-teammate",
                worker_name: "Garden",
                notes: "It adds a nightly job that waters each bed and records how much it used. What could go wrong: the job reads the schedule once at start, so a change made during a run waits a day. Ask whether a missed run should water twice the next night, since nothing says so.",
                owed_since: 1_792_700_000,
                // ADR 0176: what the worker suggests, which the operator edits and posts.
                proposal: {
                  verdict: "approve",
                  comment: "Looks good. One question before it runs every night: if a run is missed, should the next one water twice? Nothing in the change says, and a missed night is likely the first time the host restarts.",
                  head_sha: "0123456789abcdef0123456789abcdef01234567",
                  proposed_at: 1_792_700_100,
                },
                submission: null,
              }]}
              results={[{
                task_id: "fictional-review-done",
                reference: "example-org/garden-app#41",
                state: "done",
                outcome: "Approved. Not merged: it is still a draft. Merge it on GitHub once its author marks it ready.",
              }]}
              busy={false}
              onSubmit={() => undefined}
              onDismissResult={() => undefined}
              onOpenTask={() => undefined}
            />
          </>}
          onResolve={async () => undefined}
        />
      </div>
    ),
  },
  {
    id: "queues",
    title: "Queues",
    why: "waiting work from the operator screenshot, separate from actionable Needs You requests; not publishable",
    render: () => <QueuesView tasks={[]} workers={[]} blockedWaits={agedBlock} heldBriefings={briefings} heldDeliveries={[
      { kind: "delivery_held_unsent_text", subject: "queen-review", worker_name: null, reason: "The last observed prompt contained unsent text.", first_observed_at: 1_787_402_241, observations: 172 },
      // A message held at a worker's prompt, one hold per terminal (ADR 0173).
      { kind: "delivery_held_unsent_text", subject: "message-delivery:fixture-session", worker_name: "Sculpt Studio", reason: "A message is waiting because this terminal's prompt holds unsent text that Swarm cannot match to one of its deliveries — send it or clear it to release it", first_observed_at: 1_787_402_841, observations: 3 },
    ]} onOpenTask={() => undefined} />,
  },
  {
    id: "browser-update",
    title: "Browser update in the runtime area",
    why: "an existing tab can differ from the server without restarting workers or discarding a form",
    render: () => <div style={{ maxWidth: 360 }} role="region" aria-label="Runtime and system status">
      <StaleBundleNotice stale serverVersion="fixture-new-build" dismissed={null} onDismiss={() => {}} onReload={() => {}} />
    </div>,
  },
  {
    id: "machine-pressure",
    title: "Machine pressure",
    why: "the header badge in every state — the five an operator would only otherwise see by actually running their box out of memory",
    render: () => (
      <div className="harness-machine-states">
        {MACHINE_STATES.map(({ name, state }) => {
          const notice = machinePressureNotice(state);
          return (
            <div key={name} className="harness-machine-state">
              <p className="harness-machine-caption">{name}</p>
              {/* The real rail footer, so the badge is measured beside the
                  runtime line it actually sits next to rather than floating
                  alone on a blank page. */}
              <div className="rail-footer">
                <span className="runtime-status"><span className="presence online" /> Runtime 0.9.2</span>
                <MachinePressureBadge notice={notice} />
                {notice ? null : <em className="harness-machine-silent">(nothing rendered)</em>}
              </div>
            </div>
          );
        })}
      </div>
    ),
  },
  {
    id: "connections",
    title: "Integrations",
    why: "the outside-tools card in all three states — connected, empty, and the read that failed",
    render: () => (
      <div className="harness-machine-states">
        <div className="harness-machine-state">
          <p className="harness-machine-caption">Two tools connected.</p>
          <ConnectionsSettings operatorToken="harness" load={async () => connectedTools} />
        </div>
        <div className="harness-machine-state">
          <p className="harness-machine-caption">Nothing connected — says how to connect one.</p>
          <ConnectionsSettings operatorToken="harness" load={async () => []} />
        </div>
        <div className="harness-machine-state">
          <p className="harness-machine-caption">
            The read failed. Must NOT read as &ldquo;nothing is connected&rdquo;.
          </p>
          <ConnectionsSettings operatorToken="harness" load={async () => { throw new Error("offline"); }} />
        </div>
      </div>
    ),
  },
  {
    id: "switchboard-connection",
    title: "Agent switchboard connection",
    why: "each step of connecting, with a key and a thumbprint at their real lengths",
    render: () => (
      <div className="harness-machine-states">
        {switchboardStates.map(([caption, load]) => (
          <div key={caption} className="harness-machine-state">
            <p className="harness-machine-caption">{caption}</p>
            <SwitchboardSettings operatorToken="harness" load={load} />
          </div>
        ))}
      </div>
    ),
  },
  {
    id: "needs-you-answer-recovery",
    title: "Custom answer failure and retry",
    why: "Invented in-memory decision tests draft preservation and exact answer submission without Hive writes",
    render: () => <DecisionAnswerFixture />,
  },
  {
    id: "needs-you-demo",
    title: "Needs you (publishable)",
    why: "the same surface against INVENTED data — the needs-you fixture is transcribed from the operator's real screen and must never be published",
    render: () => (
      <div className="attention-workspace">
        <DecisionInbox
          decisions={[demoDecision]}
          tasks={demoTasks}
          workers={demoWorkers}
          busy={false}
          onResolve={async () => undefined}
        />
      </div>
    ),
  },
  {
    id: "needs-you-tabs",
    title: "Needs you: Parked, History and Activity (ADR 0358)",
    why: "Invented parked work of every kind, with an answered and a withdrawn request, to check that Parked scans, that its filters fit a phone, and that each tab says what it is",
    render: () => (
      <div className="attention-workspace">
        <DecisionInbox
          decisions={[demoDecision,
            { ...demoDecision, id: "answered", title: "Use the shorter form", state: "resolved", resolution_action: "approve" },
            { ...demoDecision, id: "withdrawn", title: "Rename the orchard page", state: "withdrawn", withdrawal_reason: "The page was removed." }]}
          tasks={parkedTasks()}
          workers={demoWorkers}
          busy={false}
          onOpenTask={() => undefined}
          onFetchActivity={async () => ({ events: [], truncated: false })}
          onResolve={async () => undefined}
        />
      </div>
    ),
  },
  {
    id: "typed-waits",
    title: "Typed waits (ADR 0119)",
    why: "Invented operator actions as items among the cards, one joined to a card, Queen's work past her limit, and an outside wait in Parked, to check the one list, the joined wait, the late list and the comes-back line",
    render: () => (
      <div className="attention-workspace">
        <DecisionInbox
          // A card filed on a task already waiting on the operator: the wait
          // joins it and shows on it (ADR 0255).
          decisions={[{ ...demoDecision, kind: "help", title: "Regenerate the five remote-desktop clients", summary: "The rollout needs new client builds before the old ones expire on Friday." }]}
          tasks={[
            ...demoTasks,
            {
              ...demoTasks[0],
              id: "typed-wait-outside",
              title: "Carrier outage on the backup circuit",
              state: "blocked",
              wait: { kind: "outside", needs: "The carrier restores the backup circuit to Available", party: "the carrier", resume_at: Math.floor(Date.now() / 1000) + 2 * 86_400, done_at: null, cleared: false },
            },
          ]}
          workers={demoWorkers}
          busy={false}
          additionalPendingCount={5}
          waits={typedWaits()}
          renderWait={(wait) => (
            <OperatorWaitItem
              wait={wait}
              onDone={() => undefined}
              // The second wait's answer fails, so a failed send can be seen too.
              onAnswer={async (taskId) => {
                if (taskId === "typed-wait-2") throw new Error("Runtime request returned 503");
              }}
              onOpenTask={() => undefined}
              onOpenWorker={() => undefined}
              askerSleeps={wait.task_id === "typed-wait-3"}
            />
          )}
          attentionCards={<OperatorWaitCard waits={typedWaits()} onOpenTask={() => undefined} />}
          onResolve={async () => undefined}
        />
      </div>
    ),
  },
  {
    id: "needs-you-long-risk",
    title: "Long risk and interview choices",
    why: "Invented long-form decision to check readable risk previews and complete answer choices",
    render: () => <DecisionInbox decisions={[{
      ...demoDecision,
      title: "Choose how to preserve existing contact details",
      summary: "Some records already contain manually maintained values. Choose a route before any update.",
      suggested_action: "Use a separate field and preserve existing values",
      risk: "Updating the existing field could replace manually maintained values.\n\n" +
        "A separate field preserves those values, but readers must choose which field to use. ".repeat(8),
      questions: [{ header: "Update strategy", question: "Which route should this task take?", multi_select: false,
        options: ["Use a separate field. Preserve existing values and document which field each reader should use.",
          "Update only empty records. Existing values stay untouched, but the result will not be a continuously synchronized mirror.",
          "Pause the update while the data owner reviews conflicting values and chooses the authoritative source."] }],
    }]} tasks={demoTasks} workers={demoWorkers} busy={false} onResolve={async () => undefined} onAnswer={async () => undefined} />,
  },
  {
    id: "needs-you-long-risk-phone",
    title: "Long decision at phone width",
    why: "A 390px frame tests layout only, not native PWA or provider terminal behavior",
    render: () => <iframe title="Long decision phone preview" src="/harness.html?surface=needs-you-long-risk"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "needs-you-command-grant",
    title: "Command grant with its script",
    why: "Invented command and script hash: the operator reads exactly what one press allows (ADR 0129)",
    render: () => <DecisionInbox decisions={[{
      ...demoDecision,
      title: "Allow the staging release command for the export task",
      summary: "The auto-mode classifier denied the release script. It deploys the export service to staging only.",
      questions: [],
      suggested_action: "",
      allowed_actions: ["Allow the command shown in this request"],
      requested_command: "cd /srv/orchard && ./scripts/release.sh --service export --slot staging --wait 300 && echo released",
      requested_script: { path: "/srv/orchard/scripts/release.sh", sha256: "4f1c9a7be2d03865c1f0e9a4b7d26c58e13a90f4d2b6c7e8a5f3019d4c2b7e61" },
    }]} tasks={demoTasks} workers={demoWorkers} busy={false} onResolve={async () => undefined}
      onFetchScript={async () => ({
        path: "/srv/orchard/scripts/release.sh",
        sha256: "4f1c9a7be2d03865c1f0e9a4b7d26c58e13a90f4d2b6c7e8a5f3019d4c2b7e61",
        text: demoReleaseScript,
      })} />,
  },
  {
    id: "needs-you-queen-card",
    title: "Command card Queen handed on",
    why: "Invented commands: a card Queen may grant is given but not listed here (ADR 0159); the one she handed on says why (ADR 0158)",
    render: () => <DecisionInbox decisions={[{
      ...demoDecision,
      id: "decision-queen-card",
      title: "Merge the reviewed export pull request",
      summary: "The auto-mode classifier denied the merge. Queen reviewed the change; checks are green.",
      questions: [],
      suggested_action: "",
      allowed_actions: ["Allow the command shown in this request"],
      requested_command: "gh pr merge 482 --squash --delete-branch",
      operator_reasons: [],
      awaiting_queen: true,
    }, {
      ...demoDecision,
      id: "decision-queen-handed-on",
      title: "Re-run the export migration on staging",
      summary: "The classifier denied the migration command.",
      questions: [],
      suggested_action: "",
      allowed_actions: ["Allow the command shown in this request"],
      requested_command: "cd /srv/orchard && ./scripts/migrate.sh --slot staging",
      operator_reasons: [],
      awaiting_queen: false,
      queen_handoff_reason: "A migration is yours under the release rules, and this one drops a column that cannot be restored.",
    }]} tasks={demoTasks} workers={demoWorkers} busy={false} onResolve={async () => undefined} />,
  },
  {
    id: "needs-you-queen-card-phone",
    title: "Queen command cards at phone width",
    why: "A 390px frame tests that the hand-off reason wraps",
    render: () => <iframe title="Queen command card phone preview" src="/harness.html?surface=needs-you-queen-card"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "queues-queen-cards",
    title: "Command cards with Queen in her queue",
    why: "Invented commands: Queen's cards are listed on the Queues page with their exact command and wait, with no Allow (ADR 0159)",
    render: () => <QueuesView tasks={[]} workers={demoWorkers} onOpenTask={() => undefined}
      recovery={{ items: [], truncated: false }} now={Date.now()} commandCards={[{
        ...demoDecision,
        id: "decision-queen-card",
        task_id: demoTasks[0]?.id ?? null,
        requesting_worker_id: demoWorkers.find((worker) => worker.role !== "queen")?.id ?? demoDecision.requesting_worker_id,
        title: "Merge the reviewed export pull request",
        questions: [],
        allowed_actions: ["Allow the command shown in this request"],
        requested_command: "gh pr merge 482 --squash --delete-branch --body \"Reviewed by Queen: export schema change, checks green on the head commit\"",
        operator_reasons: [],
        awaiting_queen: true,
        created_at: Math.floor(Date.now() / 1000) - 7 * 60,
      }]} />,
  },
  {
    id: "queues-queen-cards-phone",
    title: "Command cards with Queen at phone width",
    why: "A 390px frame tests that a long command wraps instead of overflowing",
    render: () => <iframe title="Queen command cards phone preview" src="/harness.html?surface=queues-queen-cards"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "needs-you-command-grant-phone",
    title: "Command grant at phone width",
    why: "A 390px frame tests that a long command and hash wrap instead of overflowing",
    render: () => <iframe title="Command grant phone preview" src="/harness.html?surface=needs-you-command-grant"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "needs-you-refused-command",
    title: "Command Swarm asked about after a refusal",
    why: "Invented command and approval: Swarm, not the worker, filed this after auto mode refused it (ADR 0130)",
    render: () => <DecisionInbox decisions={[{
      ...demoDecision,
      kind: "approval",
      title: "Allow the command Claude refused after your approval?",
      summary: "Claude's auto mode refused this exact command [Production Deploy] after you approved \"Swap the export slot\" on this task. Allowing it lets this worker run it once, in this session.",
      reason: "Swarm filed this when the worker's Claude reported the refusal. The worker wrote none of this request.",
      risk: "Allowing it runs exactly the command shown, once. Whether it is what you approved is yours to judge.",
      evidence: "Claude's reason: [Production Deploy]. The approval it followed: \"Swap the export slot\".",
      questions: [],
      suggested_action: "",
      allowed_actions: ["Allow the command shown in this request"],
      requested_command: "cd /srv/orchard && az webapp deployment slot swap --resource-group orchard --name orchard-export --slot staging --target-slot production",
      command_refusal: { reason: "[Production Deploy]", follows_decision_id: "fixture-approval" },
    }]} tasks={demoTasks} workers={demoWorkers} busy={false} onResolve={async () => undefined} />,
  },
  {
    id: "needs-you-refused-command-phone",
    title: "Refused command at phone width",
    why: "A 390px frame tests that the refusal line and a long command wrap instead of overflowing",
    render: () => <iframe title="Refused command phone preview" src="/harness.html?surface=needs-you-refused-command"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "needs-you-withdrawn",
    title: "Withdrawn request history",
    why: "An obsolete request is quiet and never represented as operator approval",
    render: () => <DecisionInbox decisions={[{
      ...demoDecision, state: "withdrawn", title: "Export recovery needed a decision",
      withdrawal_reason: "The source recovered and the verified export completed. No operator judgment is needed.",
      withdrawn_by_worker_id: demoWorkers[0].id, withdrawn_at: demoDecision.updated_at,
    }]} tasks={demoTasks} workers={demoWorkers} busy={false} onResolve={async () => undefined} />,
  },
  {
    id: "queues-demo",
    title: "Queues (publishable)",
    why: "invented task, blocked-age and briefing evidence; no operator data",
    render: () => <QueuesView tasks={[...demoTasks, { ...demoTasks[2], id: "fixture-active-export", title: "Verify the export schema", state: "active", dispatch_state: "delivered", next_move_owner: "worker" }]} workers={demoWorkers} blockedWaits={demoBlocked} heldBriefings={[
      ...demoBriefings,
      { task_id: demoTasks[2].id, title: demoTasks[2].title, worker_id: demoTasks[2].assigned_worker_id!,
        worker_name: "Orchard API", queued_at: now - 120, reason: "worker_already_working", blocked_by: "Verify the export schema", blocking_task_id: "fixture-active-export" },
    ]} onOpenTask={() => undefined} />,
  },
  {
    id: "prerequisite-editor",
    title: "Prerequisite editor",
    why: "synthetic operator form; no live task mutations",
    render: () => <TaskPrerequisiteDialog task={demoTasks[3]} candidates={demoTasks} operatorToken="harness" onChanged={noop} onClose={noop} />,
  },
  {
    id: "prerequisite-editor-phone",
    title: "Phone prerequisite editor",
    why: "390px layout only, not native mobile acceptance",
    render: () => <iframe title="Phone prerequisite editor" src="/harness.html?surface=prerequisite-editor" style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "queues-clarification",
    title: "Clarification queue ownership",
    why: "Fictional shared-requester and active-task explanation waits; no live Hive",
    render: () => <QueuesView workers={demoWorkers} onOpenTask={() => undefined}
      recovery={{ items: [], truncated: false }} tasks={[
        { ...demoTasks[0], id: "explain-shared", title: "Explain the rollout choices", state: "blocked", next_move_owner: "worker", clarification_waits: [
          { decision_id: "question-a", clarification_id: "round-a", requesting_worker_id: demoWorkers[0].id, requester_is_queen: true, delivery_state: "delivered" },
          { decision_id: "question-b", clarification_id: "round-b", requesting_worker_id: demoWorkers[1].id, requester_is_queen: false, delivery_state: "uncertain" },
        ] },
        { ...demoTasks[1], id: "explain-active", title: "Continue the export while clarifying its scope", state: "active", next_move_owner: "worker", dispatch_state: "delivered", clarification_waits: [
          { decision_id: "question-c", clarification_id: "round-c", requesting_worker_id: demoWorkers[0].id, requester_is_queen: true, delivery_state: "queued" },
        ] },
      ]} />,
  },
  {
    id: "queues-worker-answer",
    title: "Worker answer wait",
    why: "Invented exact-session attention signal, not a fabricated task blocker or operator decision",
    render: () => <QueuesView onOpenWorker={() => undefined} workers={[{ ...demoWorkers[0], running: true, active_session_id: "answer-session", attention_state: "awaiting_operator" }]}
      tasks={[{ ...demoTasks[0], title: "Verify the fixture response", state: "active", next_move_owner: "worker", dispatch_state: "delivered", assigned_worker_id: demoWorkers[0].id, assigned_session_id: "answer-session", prerequisites: [] }]}
      onOpenTask={() => undefined} />,
  },
  {
    id: "queues-session-mismatch",
    title: "Active work without matching execution",
    why: "Fictional stopped and replaced sessions stay visible; no wake or task mutation",
    render: () => <div style={{ maxWidth: 390 }}><QueuesView onOpenTask={() => undefined}
      workers={[{ ...demoWorkers[0], running: false, active_session_id: null },
        { ...demoWorkers[1], running: true, active_session_id: "replacement" }]}
      tasks={demoWorkers.slice(0, 2).map((worker, index) => ({ ...demoTasks[0],
        id: `fixture-mismatch-${index}`, title: index === 0 ? "Finish the fictional export" : "Verify the fictional response",
        state: "active", next_move_owner: "worker", dispatch_state: "delivered",
        assigned_worker_id: worker.id, assigned_session_id: "previous", prerequisites: [],
      }))} /></div>,
  },
  {
    id: "queues-checked-wait",
    title: "Waits Queen has checked",
    why: "fictional holds between her runs: each sits under what it waits for, with when she last checked it (ADR 0267)",
    render: () => {
      const parked: Task[] = [
        { ...demoTasks[3], id: "vendor-reply", title: "Turn on the new payment provider", next_move_owner: "queen", blocked_note: null, prerequisites: [] },
        { ...demoTasks[3], id: "after-launch", title: "Remove the old sign-up page", next_move_owner: "queen", blocked_note: null, prerequisites: [] },
      ];
      return <QueuesView workers={demoWorkers} onOpenTask={() => undefined} recovery={{ items: [], truncated: false }} tasks={parked}
        reviewQueue={{ checked_at: now, truncated: false, items: parked.map((task, index) => ({ task, previous_assessment: {
          status: "no_active_review", recorded_at: now - 5_400,
          assessment: index === 0
            ? { kind: "external_condition", condition: "The provider's approval of the fictional account", evidence: "Their status page still says the account is under review.", source: "The provider's status page" }
            : { kind: "operator_deferral", condition: "The launch the operator named", evidence: "They asked for this after the launch.", source: "Their saved decision" },
        } })) }} />;
    },
  },
  {
    id: "notices",
    title: "Notices, with a problem first",
    why: "invented notices: a problem that is not over leads a newer morning notice, and one that is over does not (ADR 0345)",
    render: () => {
      const base = { task_id: null, task_title: null, posted_by: "w1", posted_by_name: "Queen", read_at: null, problem: null };
      return <NoticesPage unavailable={false} onMarkRead={asyncNoop} onOpenTask={noop} onRefresh={noop} list={{
        retention_days: 90, max_retained: 1000, retained_count: 4, unread_count: 2,
        notices: [
          { ...base, id: "n1", title: "Not undone: [shop][checkout] Move the checkout to the new payment provider, with its receipts and refunds", problem: "open",
            task_id: "t1", task_title: "[shop][checkout] Move the checkout to the new payment provider, with its receipts and refunds", posted_by_name: "Shop",
            posted_at: now - 90_000, read_at: now - 80_000,
            body: "What broke, in the worker's words: 2 of 8 receipts do not open.\n\nWhy it was not undone, in the worker's words: putting the whole step back would undo 269 to fix two." },
          { ...base, id: "n2", title: "2 things have waited on you a day or more, and 6 releases are held", posted_at: now - 7_200,
            body: "## Waiting on you\n\nOldest first. Answer each in Needs you.\n\n- Which payment provider?: waiting 2 days, from Shop. Holds up: Checkout rework.\n- Sign the vendor contract: waiting 1 day, for Shop's task \"Vendor contract\".\n\n## Releases held\n\nEach goes out when what it waits for happens. If one should not wait any longer, tell Queen.\n\n- 5 wait for the card \"Shop production swap: ten pull requests from the autumn staff proof\" to run, held up to 1 day: \"[shop] A customer's quote stored in a block gets its own box, with its source line\"; \"[shop] Cover letter page wording\"; \"[shop] Send a repeat key with every contact message\"; and 2 more\n- \"[shop] Say on a product which languages hold a stored translation\" waits for the task \"[shop] Remove the old temporary admin passwords\", held 1 day. Its migration must be released first.\n\n## What Queen did since yesterday morning\n\nQueen routed 12 tasks, completed 9 tasks, granted 31 command cards, released 8 merges, released 1 deploy.\n\n## Asked for through a worker you named\n\n- Lookout: 9 requests done, with no doubts.\n- Lookout: \"Sale page\" and 1 more. What she doubts: The banner was due tomorrow.\n\n…and 2 more in task history." },
          { ...base, id: "n3", title: "Proofing digest", posted_by_name: "Shop", posted_at: now - 20_000, body: "Two values need a second look before they ship.\n\nWHAT CHANGED\n1. German: \"Problem\" where an issue is meant\n2. Spanish: the help title is in English\n\nNOT TESTED\n- Safari, or a real phone" },
          { ...base, id: "n4", title: "Not undone: Ship the sale page", posted_by_name: "Shop", problem: "over", posted_at: now - 200_000, read_at: now - 190_000,
            body: "What broke, in the worker's words: checkout answers 500.\n\nWhy it was not undone, in the worker's words: the swap back was refused." },
        ],
      }} />;
    },
  },
  {
    id: "queues-prerequisites",
    title: "Explicit task prerequisites",
    why: "fictional blocked, completed and reopened prerequisite states, and a draft behind unfinished work; layout only",
    render: () => <QueuesView workers={demoWorkers} onOpenTask={() => undefined} queenAutomation={{ enabled: true, state: "queued", run_id: "demo", trigger: "actionable_work", actionable_count: 1, attempts: 0, requested_at: now, delivered_at: null, finished_at: null, outcome: null, waiting_reason: "Pacing Queen's next review after a recent delivery" }} tasks={[
      { ...demoTasks[3], id: "scheduled-window", title: "Apply the change in the approved morning window", blocked_until: now + 28_800, blocked_note: "The operator chose tomorrow morning. Other prerequisites must still be rechecked when the window opens." },
      { ...demoTasks[3], id: "mixed-dependencies", title: "Connect the verified contract after access is ready", prerequisites: [
        { task_id: "mixed-dependencies", prerequisite_id: "finished-schema", title: "Verified response schema", state: "completed", assigned_worker_id: null, removed: false, reason: "Response schema is established", created_at: now - 300 },
        { task_id: "mixed-dependencies", prerequisite_id: "pending-access", title: "Provision fixture access", state: "ready", assigned_worker_id: null, removed: false, reason: "Access is still required", created_at: now - 300 },
      ] },
      { ...demoTasks[3], id: "long-blocker-evidence", title: "Recheck the shared contract before resuming", next_move_owner: "queen", blocked_note: "The last check found an incomplete response contract. Queen must verify the current prerequisite and worker evidence before resuming. This historical note is not proof that the dependency remains blocked today." },
      { ...demoTasks[3], prerequisites: [{ task_id: demoTasks[3].id, prerequisite_id: demoTasks[2].id, title: "Publish the shared API response contract before the mobile stale-state indicator can choose its fallback behavior", state: "active", assigned_worker_id: demoWorkers[2].id, removed: false, reason: "The API worker needs to settle the response shape before this worker implements its view.", created_at: now - 300 }] },
      { ...demoTasks[3], id: "draft-behind-contract", title: "Draft the search view's empty state", state: "draft", next_move_owner: "blocked", dispatch_state: null, assigned_worker_id: null, blocked_note: null, blocked_until: null, prerequisites: [{ task_id: "draft-behind-contract", prerequisite_id: demoTasks[2].id, title: "Publish the shared API response contract", state: "active", assigned_worker_id: demoWorkers[2].id, removed: false, reason: "The empty state reads the contract's fallback field", created_at: now - 300 }] },
      { ...demoTasks[3], id: "ready-for-queen", title: "Use the completed API contract in the search view", next_move_owner: "queen", prerequisites: [{ task_id: "ready-for-queen", prerequisite_id: demoTasks[2].id, title: "Publish the shared API response contract", state: "completed", assigned_worker_id: demoWorkers[2].id, removed: false, reason: "Contract first", created_at: now - 300 }] },
      { ...demoTasks[3], id: "waiting-for-operator", title: "Choose how the search view handles stale results", next_move_owner: "operator", blocked_note: "The contract is ready; the operator needs to choose the fallback behavior.", prerequisites: [{ task_id: "waiting-for-operator", prerequisite_id: demoTasks[2].id, title: "Publish the shared API response contract", state: "completed", assigned_worker_id: demoWorkers[2].id, removed: false, reason: "Contract first", created_at: now - 300 }] },
      { ...demoTasks[1], prerequisites: [{ task_id: demoTasks[1].id, prerequisite_id: demoTasks[2].id, title: "Confirm the signed-out request contract", state: "completed", assigned_worker_id: demoWorkers[2].id, removed: true, reason: "The previous contract task was removed and needs reconciliation.", created_at: now - 300 }] },
    ]} />,
  },
  {
    id: "queues-prerequisites-phone",
    title: "Phone prerequisite layout",
    why: "the prerequisite surface in a real 390px frame, not native mobile acceptance",
    render: () => <iframe title="Phone prerequisite preview" src="/harness.html?surface=queues-prerequisites" style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "app",
    title: "The whole control room",
    why: "the REAL App against fixtures — rail, header and content in one frame. Add &screen=decisions|tasks|workers to pick the screen",
    render: () => {
      // The app reads ?surface= too, and the harness has already claimed it.
      // A second parameter picks the screen, seeded through the storage the
      // app itself reads so nothing in production has to know.
      const screen = new URLSearchParams(window.location.search).get("screen");
      if (screen) {
        try {
          window.sessionStorage.setItem(SURFACE_STORAGE_KEY, screen);
        } catch {
          // Private windows refuse storage; the app opens on its default.
        }
      }
      return <App />;
    },
  },
  {
    id: "queues-phone",
    title: "Phone Queues layout",
    why: "the full fictional App in a real 390px frame viewport; not a native PWA/device test",
    render: () => <iframe title="Phone Queues preview" src="/harness.html?surface=app&screen=queues"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "needs-you-phone",
    title: "Phone Needs you layout",
    why: "the full fictional App in a real 390px frame viewport; not a native PWA/device test",
    render: () => <iframe title="Phone Needs you preview" src="/harness.html?surface=app&screen=decisions"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "database-recovery",
    title: "Database recovery attention",
    why: "synthetic failure notice rendered without reading or changing a database",
    render: () => <div style={{ maxWidth: 390 }}><DatabaseRecoveryCard /></div>,
  },
  {
    id: "worker-return-recovery",
    title: "Worker return recovery",
    why: "Fictional failed and unconfirmed starts; no provider or Hive is contacted",
    render: () => <WorkerReturnAttentionCard workers={[
      { id: "poppy", name: "Poppy", return_attention: "failed" },
      { id: "clover", name: "Clover", return_attention: "unconfirmed" },
    ]} onReview={() => {}} />,
  },
  {
    id: "worker-cannot-run",
    title: "Worker that cannot run",
    why: "Fictional workers with removed checkouts: the one whose work waits on it is listed, the one stood down with nothing assigned is left out.",
    render: () => <WorkerCannotRunCard workers={[
      { id: "orchard-2", name: "Orchard 2", idle_workspace_fault: true,
        runtime_error: "Workspace /projects/fictional-orchard-2 does not exist, so this worker cannot start. Fix the path in its settings, or create the directory." },
      { id: "orchard-3", name: "Orchard 3",
        runtime_error: "Workspace /projects/fictional-orchard-3 does not exist, so this worker cannot start. Fix the path in its settings, or create the directory." },
    ]} onOpen={() => {}} />,
  },
  {
    id: "worker-return-recovery-phone",
    title: "Worker return at phone width",
    why: "390px iframe of the fictional recovery notice; not a physical-device acceptance test",
    render: () => <iframe title="Phone worker recovery preview" src="/harness.html?surface=worker-return-recovery"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "settings-phone",
    title: "Phone Settings",
    why: "Real Settings navigation and search in a 390px viewport; fictional Hive responses only.",
    render: () => <iframe title="Phone Settings preview" src="/harness.html?surface=app&screen=settings"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "runtime-start-hold-phone",
    title: "Phone runtime start safeguard",
    why: "Fictional automatic start pause stays in runtime status, not in the operator decision count.",
    render: () => <iframe title="Phone runtime safeguard preview" src="/harness.html?surface=app&screen=decisions&startHold=1"
      style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "tasks",
    title: "Tasks",
    why: "the board, against invented work — the source for the README screenshot",
    render: () => (
      <TaskBoard
        tasks={demoTasks}
        heldBriefings={[...demoBriefings, {
          task_id: "0199bbbb-0000-7000-8000-000000000002",
          title: "Nightly export finishes but writes an empty file when the source is slow",
          worker_id: "0199aaaa-0000-7000-8000-000000000003", worker_name: "Orchard API",
          queued_at: now - 120, reason: "waiting_its_turn", blocked_by: "Verify the export schema",
        }]}
        jiraTaskLinks={[]}
        operatorToken="harness"
        sessions={[]}
        workers={demoWorkers}
        busy={false}
        onCreate={asyncNoop}
        onUpdate={asyncNoop}
        onRemove={asyncNoop}
        onRestore={asyncNoop}
        onTransition={asyncNoop}
        onAssign={asyncNoop}
        onStartWorker={asyncNoop}
        onOpenWorker={noop}
        onFetchActivity={async () => ({ events: [], truncated: false })}
        onFetchJiraComments={async () => []}
        onAddJiraComment={async () => ({ state: "queued" })}
        onRetryJira={asyncNoop}
        onJiraImported={asyncNoop}
        onReorder={asyncNoop}
      />
    ),
  },
  {
    id: "tasks-in-place",
    title: "Tasks, edited in place",
    why: "an opened row edits its fields, status and date without the full view (ADR 0239 amendment); open the Scheduled tab and a row",
    render: () => <InPlaceBoard />,
  },
  {
    id: "tasks-routed-drafts",
    title: "Drafts Queen routed behind unfinished work",
    why: "fictional drafts: one routed and waiting on two tasks, one filed behind one, one nobody has touched (ADR 0135)",
    render: () => {
      const upstream = (id: string, title: string, state: Task["state"]) => ({
        task_id: id, prerequisite_id: `${id}-${state}`, title, state, assigned_worker_id: demoWorkers[2].id, removed: false, reason: "Builds on it", created_at: now - 600,
      });
      const drafts: Task[] = [
        { ...demoTasks[3], id: "routed-draft", title: "Show the export's new columns in the report view", state: "draft", next_move_owner: "blocked", dispatch_state: null,
          assigned_worker_id: demoWorkers[1].id, blocked_note: null, blocked_until: null,
          prerequisites: [upstream("routed-draft", "Add the columns to the export schema", "active"), upstream("routed-draft", "Publish the export contract", "awaiting_release")] },
        { ...demoTasks[3], id: "filed-draft", title: "Retire the old export endpoint", state: "draft", next_move_owner: "blocked", dispatch_state: null,
          assigned_worker_id: null, blocked_note: null, blocked_until: null, prerequisites: [upstream("filed-draft", "Move every caller to the new export", "blocked")] },
        { ...demoTasks[3], id: "untouched-draft", title: "Label the export's empty state", state: "draft", next_move_owner: "queen", dispatch_state: null,
          assigned_worker_id: null, blocked_note: null, blocked_until: null, prerequisites: [] },
      ];
      return <TaskBoard tasks={drafts} jiraTaskLinks={[]} operatorToken="harness" sessions={[]} workers={demoWorkers} busy={false}
        onCreate={asyncNoop} onUpdate={asyncNoop} onRemove={asyncNoop} onRestore={asyncNoop} onTransition={asyncNoop} onAssign={asyncNoop}
        onStartWorker={asyncNoop} onOpenWorker={noop} onFetchActivity={async () => ({ events: [], truncated: false })}
        onFetchJiraComments={async () => []} onAddJiraComment={async () => ({ state: "queued" })} onRetryJira={asyncNoop} onJiraImported={asyncNoop} onReorder={asyncNoop} />;
    },
  },
  {
    id: "tasks-shared-repository",
    title: "Work shared by two workers in one repository",
    why: "fictional workers sharing one repository: a Shared task nobody holds yet, and one pinned to a worker with its reason (ADR 0198)",
    render: () => {
      const repository = { repository: "/workspace/orchard/.git", label: "orchard" };
      const sharers = demoWorkers.filter((worker) => worker.role !== "queen").slice(0, 2).map((worker) => worker.id);
      const workers = demoWorkers.map((worker) => sharers.includes(worker.id) ? { ...worker, shared_repository: repository } : worker);
      const [first, second] = workers.filter((worker) => worker.shared_repository);
      const tasks: Task[] = [
        { ...demoTasks[3], id: "shared-task", title: "Add paging to the export view", state: "ready", next_move_owner: "worker", dispatch_state: null,
          assigned_worker_id: null, assigned_session_id: null, blocked_note: null, blocked_until: null, prerequisites: [],
          shared: { ...repository, workers: [first, second].map((worker) => ({ id: worker.id, name: worker.name })) } },
        { ...demoTasks[3], id: "pinned-task", title: "Check the export view in a browser", state: "ready", next_move_owner: "worker", dispatch_state: "queued",
          assigned_worker_id: second.id, blocked_note: null, blocked_until: null, prerequisites: [],
          pin: { worker_id: second.id, reason: "needs a browser only this worker has" } },
        // Started, then made way for something that goes first (ADR 0270).
        { ...demoTasks[3], id: "set-aside-task", title: "Move the export's totals into one query", state: "ready", next_move_owner: "worker", dispatch_state: "queued",
          assigned_worker_id: first.id, blocked_note: null, blocked_until: null, prerequisites: [],
          ready_order: { place: 1, queue_place: 1, tier: "normal", frees: 0, placed_by: null, reason: "normal priority" },
          set_aside: { why: "Paused to run the granted import on the orchard data, which must finish before the evening report. The branch is pushed.", at: Math.floor(Date.now() / 1000) - 600 } },
      ];
      return <TaskBoard tasks={tasks} jiraTaskLinks={[]} operatorToken="harness" sessions={[]} workers={workers} busy={false}
        onCreate={asyncNoop} onUpdate={asyncNoop} onRemove={asyncNoop} onRestore={asyncNoop} onTransition={asyncNoop} onAssign={asyncNoop}
        onStartWorker={asyncNoop} onOpenWorker={noop} onFetchActivity={async () => ({ events: [], truncated: false })}
        onFetchJiraComments={async () => []} onAddJiraComment={async () => ({ state: "queued" })} onRetryJira={asyncNoop} onJiraImported={asyncNoop} onReorder={asyncNoop} />;
    },
  },
  {
    id: "tasks-shared-repository-phone",
    title: "Phone shared repository work",
    why: "the Shared and pinned cards in a real 390px frame, not native mobile acceptance",
    render: () => <iframe title="Phone shared repository preview" src="/harness.html?surface=tasks-shared-repository" style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "tasks-routed-drafts-phone",
    title: "Phone routed drafts",
    why: "the routed-draft status in a real 390px frame, not native mobile acceptance",
    render: () => <iframe title="Phone routed drafts preview" src="/harness.html?surface=tasks-routed-drafts" style={{ display: "block", width: 390, height: 844, border: 0 }} />,
  },
  {
    id: "task-delivery-status",
    title: "Task execution and briefing status",
    why: "Real metadata at narrow width, using synthetic returned-work states",
    render: () => <main style={{ maxWidth: 390 }}>
      <h2>Returned work</h2>
      {(["queued", "dispatching", "uncertain", "delivered"] as const).map((dispatch_state) => <article key={dispatch_state}>
        <h3>{dispatch_state}</h3>
        <TaskMetadata task={{ ...demoTasks[2], state: "active", dispatch_state }} busy={false} onRetryJira={asyncNoop} />
      </article>)}
    </main>,
  },
  {
    id: "worker-order",
    title: "Worker order",
    why: "the reorder list, which NOBODY BUT THE OPERATOR could see. Two of the three UI defects reported on 2026-09-01 were invisible to tests because the screen carrying them had no surface here; this is the third, and it is the screen where a 409 that refuses EVERY submission looks identical to a drag that did not register.",
    render: () => (
      <WorkerSettings
        workers={[...demoWorkers, {
          ...demoWorkers[3],
          id: "0199aaaa-0000-7000-8000-000000000007",
          name: "Scout",
          system_role: "scout",
          provider: "claude_code",
          workspace: "/home/you/projects",
          description: "Looks across every repository and answers questions about the board. Route work here that belongs to no single repository.",
          running: true,
          active_session_id: "session-scout",
          attention_state: "resting",
          system_access: "services",
        }]}
        workspaces={[]}
        busy={false}
        providers={{ claude_code: true, codex: true }}
        onCreate={asyncNoop}
        onUpdate={asyncNoop}
        onChooseMark={asyncNoop}
        onRemove={asyncNoop}
        onDraftDescription={async () => "A drafted description."}
        onImproveDescription={async () => "An improved description."}
        onReorder={asyncNoop}
      />
    ),
  },
  {
    id: "worker-experimental",
    title: "Existing experimental worker",
    why: "Preserve the actual provider while editing an existing worker; never display it as Claude.",
    render: () => <WorkerSettings workers={[{ ...demoWorkers[1], provider: "gemini", running: false }]}
      workspaces={[]} busy={false} providers={{ claude_code: true, codex: true }}
      onCreate={asyncNoop} onUpdate={asyncNoop} onChooseMark={asyncNoop} onRemove={asyncNoop}
      onDraftDescription={async () => "Fixture description"} onReorder={asyncNoop} />,
  },
  {
    id: "worker-start-blocker",
    title: "Worker setup blocker",
    why: "A real runtime reason stays readable without obscuring Edit or the worker identity.",
    render: () => <WorkerSettings workers={[{ ...demoWorkers[1], running: false,
      attention_state: "blocked", runtime_error: "Workspace /projects/fictional-orchard cannot be written: permission denied. Check this repository's permissions before waking the worker." }]}
      workspaces={[]} busy={false} providers={{ claude_code: true, codex: false }}
      onCreate={asyncNoop} onUpdate={asyncNoop} onChooseMark={asyncNoop} onRemove={asyncNoop}
      onDraftDescription={async () => "Fixture description"} onReorder={asyncNoop} />,
  },
  {
    id: "experimental-admission",
    title: "Experimental provider admission",
    why: "Explicit opt-in with available and unavailable engine choices; failed saves retain the operator's selection.",
    render: () => <WorkerSettings workers={[]} workspaces={[]} busy={false}
      providers={{ claude_code: true, codex: true, experimental: { gemini: true, grok: false, opencode: false } }}
      onCreate={async () => { throw new Error("Fixture: provider availability changed; no worker was created."); }}
      onUpdate={asyncNoop} onChooseMark={asyncNoop} onRemove={asyncNoop}
      onDraftDescription={async () => "Fixture description"} onReorder={asyncNoop} />,
  },
  {
    id: "experimental-handoff",
    title: "Experimental temporary handoff",
    why: "Consent and truthful limitations before an alternate-provider worker is created; this fixture cannot create a real worker.",
    render: () => <ExperimentalHandoffDialog worker={demoWorkers[1]} provider="gemini"
      providers={{ claude_code: true, codex: true, experimental: { gemini: true, grok: false, opencode: false } }}
      capabilitiesUnavailable={false} onClose={noop}
      onConfirm={async () => { throw new Error("Fixture: engine unavailable. No worker was created."); }} />,
  },
  {
    id: "workers",
    title: "Workers",
    why: "the roster, in every attention state it has — the terminal itself is a canvas and is never captured",
    render: () => (
      <div className="harness-roster">
        {[
          ...demoWorkers,
          { ...demoWorkers[2], id: "orchard-docs", name: "Orchard Docs", background_work: true, background_shells: 1 },
          // Held by the operator, with a CI watch it left running.
          { ...demoWorkers[2], id: "orchard-ci", name: "Orchard CI", running: true, attention_state: "with_operator" as const, engagement_expires_at: 4_000_000_000, background_work: true, background_monitors: 1 },
          // ADR 0123: what Claude reports about its own turn.
          { ...demoWorkers[2], id: "orchard-api", name: "Orchard API", running: true, turn_failure: "rate_limit" as const },
          { ...demoWorkers[2], id: "orchard-web", name: "Orchard Web", running: true, attention_state: "buzzing" as const, auto_mode_denial: { tool: "Bash", reason: "[Irreversible Local Destruction]" } },
          { ...demoWorkers[2], id: "orchard-ops", name: "Orchard Ops", running: true, tools_disconnected: true },
          // ADR 0330: kept out of its repository's shared work by the operator,
          // and on a costly model for its one job (ADR 0334).
          { ...demoWorkers[2], id: "orchard-review", name: "Orchard Review", running: true, no_shared_work: true, reply_model: "claude-fable-5-2" },
        ].map((worker, index) => (
          <WorkerRosterItem
            key={worker.id}
            worker={worker}
            selected={index === 0}
            // A long title fills its line; a short one shares it with the counts.
            detail={worker.id === "orchard-docs" ? "Before the switch, one release: cookie notice, footer links and the new contact page" : worker.id === "orchard-ci" ? "Nothing waiting" : worker.workspace.split("/").pop() ?? ""}
            workSummary={index === 1 ? "1 active · 1 review · 28 waiting · 2 ready" : worker.id === "orchard-docs" ? "1 active · 3 waiting" : undefined}
            workDetail={index === 1 ? "Open work: 1 active · 1 review · 28 waiting · 2 ready. 28 waiting: 9 on another task · 10 on a date · 9 on a person." : undefined}
            // Two workers of one repository, one at work and one asleep.
            sharedWork={index === 1 || index === 3 || worker.id === "orchard-docs" || worker.id === "orchard-ci" || worker.no_shared_work ? { ready: worker.id === "orchard-docs" ? 0 : 70, waiting: worker.id === "orchard-docs" ? 3 : 7, waitingDetail: worker.id === "orchard-docs" ? "3 on another task" : "5 on another task · 2 not yet routed", repository: "orchard-web" } : undefined}
            busy={false}
            onOpen={noop}
            onStart={noop}
            onStop={noop}
          />
        ))}
      </div>
    ),
  },
];

/**
 * The Review tab with three reviews held behind other tasks, opened on the
 * first: shared Ready work, work a worker holds, and work past its own limit,
 * which reads Queen (ADR 0248). Awaiting release holds two tasks whose release
 * waits for one task, and one that waits for nothing (ADR 0280).
 */
function ReviewsBehindBoard({ tab = "review", open = "behind-shared" }: { tab?: TaskView["tab"]; open?: string }) {
  const behind = (id: string, title: string, upstream: string, moved_by: WaitMover): Task => ({
    ...demoTasks[1], id, title, state: "review", next_move_owner: "blocked", dispatch_state: null,
    lane_through: { task_id: `${id}-upstream`, title: upstream, moved_by },
    prerequisites: [{ task_id: id, prerequisite_id: `${id}-upstream`, title: upstream, state: "ready", assigned_worker_id: moved_by.worker_id ?? null, removed: false, reason: "Queen handed this review back waiting on it (ADR 0248).", created_at: now - 600 }],
  });
  const strings = { task_id: "strings", title: "Write the donate page's strings in six languages", moved_by: { owner: "worker", worker_id: demoWorkers[2].id, workspace: "/home/you/projects/orchard-api" } } satisfies Task["lane_through"];
  const parked = (id: string, title: string, lane_through: Task["lane_through"]): Task => ({
    ...demoTasks[1], id, title, state: "awaiting_release", next_move_owner: "release", dispatch_state: null, prerequisites: [], lane_through,
  });
  const tasks: Task[] = [...demoTasks,
    behind("behind-shared", "Afrikaans choir page spells sheet music the Dutch way", "Write the Afrikaans seed for the choir page", { owner: "worker", workspace: "/home/you/projects/orchard-api" }),
    behind("behind-held", "Download label ends in three full stops in four languages", "One guarded seed for the download labels", { owner: "worker", worker_id: demoWorkers[2].id, workspace: "/home/you/projects/orchard-api" }),
    behind("behind-late", "Donate page statement for signed-in visitors", "Ingest six new strings for the donate page", { owner: "queen", workspace: "/home/you/projects/orchard-api" }),
    parked("held-swap", "Move the donate page to the new checkout", strings),
    parked("held-fix", "Keep a visitor's amount when they change the currency", strings),
    parked("held-none", "Sort the choir pages by name", null),
  ];
  const [view, setView] = useState<TaskView>({ ...DEFAULT_TASK_VIEW, tab, open });
  return <TaskBoard tasks={tasks} jiraTaskLinks={[]} operatorToken="harness" sessions={[]} workers={demoWorkers} busy={false}
    view={view} onViewChange={(change) => setView((current) => ({ ...current, ...change }))}
    onCreate={asyncNoop} onUpdate={asyncNoop} onRemove={asyncNoop} onRestore={asyncNoop} onTransition={asyncNoop}
    onMove={asyncNoop} onChangeWait={asyncNoop} onAssign={asyncNoop} onStartWorker={asyncNoop} onOpenWorker={noop}
    onFetchActivity={async () => ({ events: [], truncated: false })} onFetchJiraComments={async () => []}
    onAddJiraComment={async () => ({ state: "queued" })} onRetryJira={asyncNoop} onJiraImported={asyncNoop} onReorder={asyncNoop} />;
}

/**
 * The board with a dated Scheduled task, opened on it, holding its view the
 * way App does so its tabs and rows respond (ADR 0211, ADR 0239 amendment).
 */
function InPlaceBoard() {
  const back = now + 2 * 86_400;
  const tasks: Task[] = [...demoTasks, {
    ...demoTasks[0], id: "scheduled-date", title: "Re-run the import once the supplier's new feed is live", state: "blocked",
    description: "The supplier said the feed changes over this week. Re-run the import against it and compare the row counts.",
    next_move_owner: "blocked", lane: "scheduled", dispatch_state: null, blocked_note: null, blocked_until: back, prerequisites: [],
    wait: { kind: "date", needs: "", party: null, resume_at: back, done_at: null, cleared: false },
  }];
  const [view, setView] = useState<TaskView>({ ...DEFAULT_TASK_VIEW, tab: "scheduled", open: "scheduled-date" });
  return <TaskBoard tasks={tasks} jiraTaskLinks={[]} operatorToken="harness" sessions={[]} workers={demoWorkers} busy={false}
    view={view} onViewChange={(change) => setView((current) => ({ ...current, ...change }))}
    onCreate={asyncNoop} onUpdate={asyncNoop} onRemove={asyncNoop} onRestore={asyncNoop} onTransition={asyncNoop}
    onMove={asyncNoop} onChangeWait={asyncNoop} onAssign={asyncNoop} onStartWorker={asyncNoop} onOpenWorker={noop}
    onFetchActivity={async () => ({ events: [], truncated: false })} onFetchJiraComments={async () => []}
    onAddJiraComment={async () => ({ state: "queued" })} onRetryJira={asyncNoop} onJiraImported={asyncNoop} onReorder={asyncNoop} />;
}

/** The header's moments, at a wide and a narrow workspace. */
function WorkerHeaderStates() {
  const worker: Worker = { ...demoWorkers[0], name: "Garden", running: true, attention_state: "buzzing", reply_model: "claude-opus-5-6" };
  const at = Math.floor(Date.now() / 1000);
  const active: Task = { ...demoTasks[0], state: "active", title: "The planting calendar shows the wrong week for beds that were moved, and its reminder still goes to whoever looked after the old bed" };
  const next: Task = { ...demoTasks[0], id: "next", state: "ready", title: "Seed list prints the old supplier" };
  const work = { current: active, next, openCount: 6, waiting: 3, unreleased: 2, summary: "1 active · 2 awaiting release · 3 waiting · 1 ready" };
  const latest = { active_since: at - 42 * 60, finished: 5, update: { at: at - 6 * 60, task_id: active.id, task_title: active.title, note: "Tests pass. Opening the pull request now, and the reminder text is checked against the old bed's owner in both languages before it merges." } };
  const repository = { branch: "fix/moved-beds", detached: false, changed_paths: 26 };
  const base = { worker, work, latest, repository, connection: "connected", onClaim: () => {}, onOpenQueue: () => {}, onOpenUnreleased: () => {}, onAnswer: () => {} };
  const blocked: Task = { ...active, state: "blocked", wait: { kind: "outside", party: "the supplier", needs: "their price list", cleared: false } as Task["wait"] };
  const states: { name: string; props: React.ComponentProps<typeof WorkerHeader> }[] = [
    { name: "Working", props: base },
    { name: "It asks you something", props: { ...base, question: { ...demoDecision, title: "Should moved beds keep their old reminder dates, or start again from the day they moved?" } } },
    { name: "Connection lost, briefing unconfirmed", props: { ...base, connection: "disconnected", worker: { ...worker, unconfirmed_delivery: true } } },
    { name: "Night Watch, on your phone", props: { ...base, nightWatch: true, engagement: { deviceClass: "mobile", detail: "a phone is driving this worker" } } },
    { name: "Only waiting work", props: { ...base, worker: { ...worker, attention_state: "resting" }, work: { ...work, current: blocked, next: undefined }, latest: { ...latest, active_since: null } } },
    { name: "Busy with a check", props: { ...base, work: { ...work, current: next, next: undefined }, busyWith: "Reading a check: The water log rounds to the wrong day" } },
    { name: "Nothing at all", props: { ...base, worker: { ...worker, attention_state: "resting", reply_model: undefined }, work: undefined, latest: { update: null, active_since: null, finished: 0 }, repository: null } },
  ];
  return (
    <div style={{ display: "grid", gap: 16 }}>
      {[1100, 640].map((width) => states.map((state) => (
        <div key={`${width}-${state.name}`} style={{ width }}>
          <small>{state.name}</small>
          <header className="workspace-header"><WorkerHeader {...state.props} /><div className="header-actions"><HeaderMenu entries={[{ label: "Report a problem", run: () => {} }]} /></div></header>
        </div>
      )))}
    </div>
  );
}

/** Parked work as a busy Hive has it: long titles, long parties, dates near and far. */
function parkedTasks(): Task[] {
  const now = Math.floor(Date.now() / 1000);
  const rows: [string, string | null, string, number, Task["priority"]][] = [
    ["[orchard] Read the first night's payout run", "the first night run", "The 8:05 run to have finished, so it can be read", 0.4, "normal"],
    ["Turn on the stream reminder before Friday's stream", null, "Nothing can happen until this date.", 0.9, "high"],
    ["[orchard][web] Correct the three addresses the office reported, then read each one back in the directory", "the office", "The three addresses corrected, or word to leave them, once the operator has sent the email", 2, "normal"],
    ["Copy the staging storage figure into the report", "the hosting company", "A storage figure dated after the copy; it can lag 72 hours", 3, "low"],
    ["Bring the reviewer's fixes to the live listing; done when the store shows a published update with the new package", "the store's review team (ticket 1042)", "Their OK on the captioned pictures and the 1.0.1 package, or a request for changes", 5, "high"],
    ["Recheck the two package overrides", null, "Nothing can happen until this date.", 12, "low"],
    ["Popular topics from 30 days of searches", "the first month of live searches", "30 days of searches to build from, then ask the operator which topics to pin", 28, "low"],
    ["Renew the calendar key", "the calendar", "The key lasts until December", 340, "low"],
  ];
  return rows.map(([title, party, needs, days, priority], index) => ({
    ...demoTasks[0]!, id: `parked-${index}`, title, priority, state: "blocked",
    blocked_note: party ? null : "Read the page once the date arrives and record what it says.",
    assigned_worker_id: demoWorkers[index % demoWorkers.length]!.id,
    wait: { kind: party ? "outside" : "date", needs, party, resume_at: now + Math.round(days * 86_400), done_at: null, cleared: false },
  }));
}
