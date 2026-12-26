import { useId, useMemo } from "react";
import { comesBackByItself, returnsAt } from "../tasks/taskWait";
import HeldBriefingList, { BlockingTaskLink, holdReason, waitedFor, briefingWait } from "../orchestration/HeldBriefingList";
import type { BlockedEscalation, DecisionRequest, HeldBriefing, HeldDelivery, QueenAutomationStatus, RecoveryQueueItem, RecoveryQueueSnapshot, QueenReviewQueueSnapshot } from "../api";
import { projectReviewQueue } from "./reviewQueueProjection";
import DeliveryWaitList from "./DeliveryWaitList";
import TaskPrerequisiteList from "./TaskPrerequisiteList";
import { prerequisiteOutstanding, prerequisiteSatisfied, type NextMoveOwner, type Task } from "../api/tasks";
import { clarificationOwnsTask, groupQueueByWorker, projectTaskQueues, workerAwaitingAnswer, workerExecutionWait } from "./taskQueueProjection";
import type { Worker } from "../api/workers";

const RECOVERY_LABELS: Record<RecoveryQueueItem["state"], string> = {
  needs_queen_check: "Queen checks unfinished work",
  awaiting_delivery: "Queen's recovery message is waiting for delivery",
  verify_worker_response: "Recovery message delivered · Queen checks the response",
  delivery_needs_recovery: "Queen resolves a failed or uncertain recovery delivery",
  observation_unavailable: "Queen checks unavailable worker evidence",
};

/** A scanning hint, never a replacement for the recorded statement. */
function QueueEvidence({ label, text, summaryText }: { label: string; text: string; summaryText?: string }) {
  // At most two UTF-16 units per code point: enough for 96 characters and
  // one overflow witness, without allocating an array for the full evidence.
  const characters = summaryText === undefined ? Array.from(text.slice(0, 194)) : [];
  if (summaryText === undefined && characters.length <= 96) {
    return <p className="queue-task-meta">{label}: {text}</p>;
  }
  return <details className="decision-argument queue-evidence">
    <summary>{label}: {summaryText ?? `${characters.slice(0, 96).join("")}…`}</summary>
    <p className="decision-prose">{text}</p>
  </details>;
}

/**
 * Every queue on one screen, grouped by WHO OWES THE NEXT MOVE.
 *
 * Not grouped by mechanism — dispatch, delivery, approvals, engine
 * maintenance. That reads like the system's own diagram and answers the wrong
 * question: one stall then appears in several places, and "why is nothing
 * moving" gets no single answer. Grouped by owner, a growing pile is
 * attributable, which is the whole point.
 *
 * It also exists to keep this OUT of Needs You. That surface should hold only
 * what the operator alone can act on; a card there reading "N pieces of
 * finished work are waiting on Queen" is Queen's backlog rendered in the
 * operator's attention area, and it trains them to ignore the screen that
 * matters.
 */

type Group = {
  owner: NextMoveOwner | "unknown" | "scheduled";
  title: string;
  /** What the operator should conclude from this pile growing. */
  meaning: string;
  tasks: Task[];
};

const GROUP_ORDER: readonly Group["owner"][] = ["operator", "queen", "worker", "unknown", "blocked", "release", "scheduled"];

const GROUP_TITLES: Record<Group["owner"], string> = {
  unknown: "Next owner not recorded",
  operator: "Waiting on you",
  queen: "Waiting on Queen",
  worker: "Waiting on a worker",
  blocked: "Blocked on something else",
  release: "Waiting to ship",
  nobody: "Settled",
  scheduled: "Scheduled / deliberately parked",
};

const OWNER_LABELS: Record<Group["owner"], string> = {
  operator: "You", queen: "Queen", worker: "Workers", blocked: "Dependencies / holds",
  release: "Shipping", unknown: "Owner unclear", nobody: "Settled", scheduled: "Scheduled",
};

const GROUP_MEANINGS: Record<Group["owner"], string> = {
  unknown: "Open work without a known next owner. This is missing evidence, not a healthy queue.",
  queen: "Work whose next recorded move belongs to Queen.",
  operator: "Work with a decision open for you. Recovered or obsolete requests can be withdrawn by Queen.",
  worker: "Worker-owned work awaiting delivery or a requested follow-up.",
  blocked: "Blocked work. Queen coordinates dependencies and recovery; task context explains the recorded block.",
  release: "Finished and accepted. These close themselves when the work ships.",
  nobody: "Closed.",
  scheduled: "Waiting on a date or on someone off the board, or an authenticated operator deferral. It comes back by itself when its time arrives; other prerequisites may still apply.",
};

/** Presentation of a recorded hold, never an instruction to resume a task. */
function displayOwner(task: Task, now: number): Group["owner"] {
  // The board's Scheduled and Waiting on lanes (ADR 0210, ADR 0240) where no
  // one on the board owes a move: a date or a party off the board, so an
  // outside wait's Recheck counts as well as a "Blocked until:" line. A hold
  // whose time has passed stays in Blocked, where it is seen to be overdue.
  const back = returnsAt(task);
  if (task.next_move_owner === "blocked" && comesBackByItself(task)
    && (back === null || (Number.isFinite(new Date(back * 1000).getTime()) && back * 1000 > now))) return "scheduled";
  return task.next_move_owner && GROUP_ORDER.includes(task.next_move_owner)
    ? task.next_move_owner : "unknown";
}

/**
 * Age of the oldest item, which is the number that says whether a pile is a
 * queue or a stall. A count alone cannot: fifteen items are fine if they turn
 * over hourly and alarming if the oldest is a day old.
 */
function oldestAgeHours(tasks: Task[], now: number): number | undefined {
  const oldest = tasks.reduce<number | undefined>(
    (earliest, task) => (earliest === undefined || task.updated_at < earliest ? task.updated_at : earliest),
    undefined,
  );
  return oldest === undefined ? undefined : Math.max(0, Math.floor((now / 1000 - oldest) / 3600));
}

function ageLabel(hours: number): string {
  if (hours < 1) return "under an hour";
  if (hours < 48) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

/** Display recorded lifecycle facts, not inferred provider activity. */
function taskProgress(task: Task, now: number): string {
  if (task.next_move_owner === "operator") return "Waiting for your decision";
  if (clarificationOwnsTask(task)) return "Waiting for an explanation · original decision still pending";
  if (task.state === "active" && (task.clarification_waits?.length ?? 0) > 0) {
    return "Task active · explanation pending";
  }
  if (task.state === "ready" || task.state === "active") {
    if (task.dispatch_state === "uncertain") return "Briefing delivery unconfirmed · Queen must reconcile before retrying";
    if (task.dispatch_state === "queued" || task.dispatch_state === "dispatching") return "Briefing awaiting confirmed delivery";
    if (task.state === "ready" && task.dispatch_state === "delivered") return "Briefing delivered · work has not been marked active";
    return task.state === "active" ? "Marked active" : "Ready · briefing delivery not recorded";
  }
  if (task.state === "review") {
    const unresolved = (task.prerequisites ?? []).filter(item => !prerequisiteSatisfied(item)).length;
    if (unresolved > 0) return `Review waiting on ${unresolved} prerequisite${unresolved === 1 ? "" : "s"}`;
    if (task.outcome_delivery_state === "uncertain") return "Handoff delivery unconfirmed · Queen must reconcile before retrying";
    if (task.outcome_delivery_state === "queued" || task.outcome_delivery_state === "dispatching") return "Review handoff awaiting confirmed delivery";
    if (task.next_move_owner === "worker") return task.review_request_id
      ? "Waiting for the worker to answer Queen's review request"
      : "Worker follow-up recorded · request details unavailable";
    return "Waiting for Queen's review";
  }
  if (task.state === "blocked") {
    const unresolved = (task.prerequisites ?? []).filter((item) => !prerequisiteSatisfied(item)).length;
    if (unresolved > 0) return `Waiting on ${unresolved} prerequisite${unresolved === 1 ? "" : "s"}`;
    if (task.blocked_until != null) {
      const deadline = task.blocked_until * 1000;
      if (!Number.isFinite(new Date(deadline).getTime())) return "Blocked · hold deadline unavailable";
      if (deadline > now) return "Scheduled hold";
    }
    // A note is not a live dependency or authorization to restart work.
    // Keep the historical reason below; make the need to verify it explicit.
    return task.blocked_note?.trim() || task.prerequisites?.length || task.blocked_until != null
      ? "Blocked · Queen reassessment needed"
      : "Blocked · reason not recorded";
  }
  if (task.state === "awaiting_release") return "Awaiting release";
  // A draft behind work that can still finish is not Queen's until it does
  // (ADR 0135). The server decides that; this only says how many it waits on.
  // An abandoned or removed prerequisite never finishes, so it is not counted.
  const waitingOn = (task.prerequisites ?? []).filter(prerequisiteOutstanding).length;
  if (task.next_move_owner === "blocked" && waitingOn > 0) return `Draft waiting on ${waitingOn} prerequisite${waitingOn === 1 ? "" : "s"}`;
  return "Draft · awaiting triage";
}

/**
 * Command cards that are Queen's to grant (ADR 0159). Listed with the exact
 * command so the operator can see what waits on her, but never with an Allow:
 * a card she hands on is theirs, and only then does it reach Needs you.
 */
function QueenCommandCards({ cards, workerNames, onOpenTask, id, now }: {
  cards: DecisionRequest[];
  workerNames: Map<string, string>;
  onOpenTask: (taskId: string) => void;
  id: string;
  now: number;
}) {
  return <article id={id} tabIndex={-1} className="queue-group" data-owner="queen">
    <header>
      <h2>Command cards with Queen <span className="queue-count">{cards.length}</span></h2>
      <p className="queue-meaning">Workers asked to run these and said none of your reasons applies. Queen grants each one for work she has reviewed, or hands it to you with her reason, and then it is in Needs you.</p>
    </header>
    <ul>{cards.map((card) => {
      const taskId = card.task_id;
      const label = <>
        <span className="queue-task-title">{card.title}</span>
        <span className="queue-task-meta">{workerNames.get(card.requesting_worker_id) ?? "A worker"} · waiting {waitedFor(Math.max(0, now / 1000 - card.created_at))}</span>
      </>;
      return <li key={card.id}>
        {taskId
          ? <button className="queue-task-open" type="button" onClick={() => onOpenTask(taskId)}>{label}</button>
          : <p className="queue-task-open">{label}</p>}
        <pre className="queue-command"><code>{card.requested_command}</code></pre>
      </li>;
    })}</ul>
  </article>;
}

export default function QueuesView({
  tasks,
  workers,
  onOpenTask,
  onOpenWorker,
  onRetryDetails,
  commandCards = [],
  heldBriefings: sourceBriefings = [],
  blockedWaits: sourceBlockedWaits = [],
  heldDeliveries = [],
  coordinatorUnavailable = false,
  queenAutomation,
  recovery,
  reviewQueue,
  now = Date.now(),
}: {
  tasks: Task[];
  workers: Worker[];
  onOpenTask: (taskId: string) => void;
  /** Inspect an existing exact session; never start a worker from this action. */
  onOpenWorker?: (sessionId: string) => void;
  /** Refresh observations only; never dispatch work or restart a worker. */
  onRetryDetails?: () => void;
  /** Pending command cards that are Queen's to grant (ADR 0159). */
  commandCards?: DecisionRequest[];
  /**
   * Briefings Swarm is holding until their worker is free.
   *
   * HERE RATHER THAN ON NEEDS YOU, which is this file's whole stated purpose.
   * The card's own text is "Nothing is wrong with these — Swarm is holding them
   * until the worker is free", and that sentence was being printed under a
   * heading promising things that need the operator. It is a queue, so it is on
   * the queues page. Not deleted: nothing else under web/src reads this, and
   * losing it would trade one defect for a blind spot.
   */
  heldBriefings?: HeldBriefing[];
  blockedWaits?: BlockedEscalation[];
  heldDeliveries?: HeldDelivery[];
  coordinatorUnavailable?: boolean;
  queenAutomation?: QueenAutomationStatus;
  recovery?: RecoveryQueueSnapshot;
  reviewQueue?: QueenReviewQueueSnapshot;
  now?: number;
}) {
  const queueId = useId();
  const workerNames = useMemo(
    () => new Map(workers.map((worker) => [worker.id, worker.name])),
    [workers],
  );
  const workerById = useMemo(() => new Map(workers.map(worker => [worker.id, worker])), [workers]);
  const projection = useMemo(() => projectTaskQueues(tasks, sourceBriefings, sourceBlockedWaits, workers, recovery?.items), [tasks, sourceBriefings, sourceBlockedWaits, workers, recovery]);
  const { waitingTasks, activeTasks: activeWork, heldBriefings, blockedWaits, extraBlockedWaits: extraWaits, recoveryChecks } = projection;
  const checks = useMemo(() => new Map(recoveryChecks.map(item => [item.task_id, item])), [recoveryChecks]);
  const { checkedWaits, investigations, rechecks } = useMemo(
    () => projectReviewQueue(tasks, coordinatorUnavailable ? undefined : reviewQueue),
    [tasks, reviewQueue, coordinatorUnavailable],
  );

  const groups = useMemo<Group[]>(() => {
    const open = waitingTasks;
    return GROUP_ORDER.map((owner) => ({
      owner,
      title: GROUP_TITLES[owner],
      meaning: GROUP_MEANINGS[owner],
      // Missing ownership remains visible without attributing it to someone.
      tasks: open.filter((task) => (checks.has(task.id) ? "queen"
        : checkedWaits.has(task.id) ? (checkedWaits.get(task.id)!.assessment.kind === "operator_deferral" ? "scheduled" : "blocked")
        : displayOwner(task, now)) === owner),
    })).filter((group) => group.tasks.length > 0);
  }, [waitingTasks, now, checks, checkedWaits]);

  const total = groups.reduce((sum, group) => sum + group.tasks.length, 0);
  const waits = new Map(blockedWaits.map((wait) => [wait.task_id, wait]));
  const briefings = new Map(heldBriefings.map((briefing) => [briefing.task_id, briefing]));
  const visibleTaskIds = new Set(waitingTasks.map((task) => task.id));
  const extraBriefings = heldBriefings.filter((briefing) => !visibleTaskIds.has(briefing.task_id));
  const queenWait = queenAutomation && ["queued", "running"].includes(queenAutomation.state) ? queenAutomation.waiting_reason : null;
  const retryDetails = onRetryDetails && (coordinatorUnavailable || !recovery)
    ? <button className="queue-details-retry" type="button" onClick={onRetryDetails}>Retry queue details</button> : null;

  const queenCards = commandCards.length > 0
    ? <QueenCommandCards cards={commandCards} workerNames={workerNames} onOpenTask={onOpenTask} id={`${queueId}-queen-cards`} now={now} />
    : null;

  if (total === 0 && extraWaits.length === 0 && activeWork.length === 0 && commandCards.length === 0) {
    return (
      <section className="queues" aria-label="Queues">
        {coordinatorUnavailable && <p role="status">Coordination status could not refresh. Showing last known work; it may have changed.</p>}
        {recovery?.truncated && <p role="status">Recovery details are partial; more checks may be waiting for Queen.</p>}
        {!recovery && <p role="status">Worker recovery details are unavailable; this view cannot confirm that every worker is progressing.</p>}
        {retryDetails}
        {queenWait && <p className="queue-meaning">{queenWait}</p>}
        {!queenWait && !coordinatorUnavailable && recovery && !recovery.truncated && heldBriefings.length === 0 && heldDeliveries.length === 0 && <p className="queues-empty">Nothing is waiting on anyone.</p>}
        <DeliveryWaitList held={heldDeliveries} />
        <HeldBriefingList briefings={heldBriefings} onOpenTask={onOpenTask} />
      </section>
    );
  }

  return (
    <section className="queues" aria-label="Queues">
      {coordinatorUnavailable && <p role="status">Coordination status could not refresh. Showing last known work; it may have changed.</p>}
      {recovery?.truncated && <p role="status">Recovery details are partial; more checks may be waiting for Queen.</p>}
      {!recovery && <p role="status">Worker recovery details are unavailable; this view cannot confirm that every worker is progressing.</p>}
      {retryDetails}
      {queenWait && <p className="queue-meaning">{queenWait}</p>}
      {(groups.length > 0 || commandCards.length > 0) && <nav className="queue-owner-index" aria-label="Jump to queue owner">
        {groups.map(group => <a key={group.owner} href={`#${queueId}-${group.owner}`} data-owner={group.owner}>
          <span>{OWNER_LABELS[group.owner]}</span>{" "}<strong>{group.tasks.length}</strong>
        </a>)}
        {commandCards.length > 0 && <a href={`#${queueId}-queen-cards`} data-owner="queen">
          <span>Queen's cards</span>{" "}<strong>{commandCards.length}</strong>
        </a>}
      </nav>}
      {queenCards}
      {groups.map((group) => {
        const hours = oldestAgeHours(group.tasks, now);
        const RowContainer = group.owner === "scheduled" ? "details" : "div";
        return (
          <article key={group.owner} id={`${queueId}-${group.owner}`} tabIndex={-1} className="queue-group" data-owner={group.owner}>
            <header>
              <h2>
                {group.title} <span className="queue-count">{group.tasks.length}</span>
              </h2>
              <p className="queue-meaning">{group.meaning}</p>
              {group.owner === "queen" && checks.size > 0 && <p className="queue-meaning">Recovery checks belong to Queen; execution stays with the assigned worker. Activity is the last supervisor observation.</p>}
              {hours === undefined ? null : (
                <p className="queue-oldest">Longest since task update {ageLabel(hours)}</p>
              )}
            </header>
            <RowContainer className="queue-group-rows">
            {group.owner === "scheduled" && <summary>Show {group.tasks.length} scheduled task{group.tasks.length === 1 ? "" : "s"}</summary>}
            {groupQueueByWorker(group.tasks, workers).map(workerGroup => <section className="queue-worker-group" key={workerGroup.workerId ?? "unassigned"} aria-label={workerGroup.name}>
            <h3>{workerGroup.name} <span className="queue-count">{workerGroup.tasks.length}</span></h3>
            <p className="queue-task-meta">Recorded queue order · earlier items may still have gates</p>
            <ul>
              {workerGroup.tasks.map((task) => {
                const briefing = briefings.get(task.id);
                const assignedWorker = workerById.get(task.assigned_worker_id ?? "");
                // Display an observed lifecycle fact, not a reason for sleeping
                // or permission to wake. Unknown roster data stays unknown.
                const executionWait = workerExecutionWait(task, assignedWorker);
                return (
                <li key={task.id}>
                  <button className="queue-task-open" type="button" onClick={() => onOpenTask(task.id)}>
                    <span className="queue-task-title">{task.title}</span>
                    <span className="queue-task-meta">{checks.has(task.id) ? RECOVERY_LABELS[checks.get(task.id)!.state]
                      : checkedWaits.has(task.id) ? (checkedWaits.get(task.id)!.assessment.kind === "operator_deferral"
                        ? "Operator-deferred · source verified by Queen" : "External condition · checked by Queen")
                      : rechecks.has(task.id) ? "Queen needs to recheck an external condition"
                      : taskProgress(task, now)}</span>
                    <span className="sr-only">
                      {task.assigned_worker_id
                        ? (workerNames.get(task.assigned_worker_id) ?? "assigned")
                        : "unassigned"}
                    </span>
                    {task.state === "blocked" && waits.has(task.id) && <span className="queue-task-meta">Blocked for {ageLabel(Math.max(0, Math.floor(waits.get(task.id)!.blocked_for_seconds / 3600)))}</span>}
                  </button>
                  {executionWait && <p className="queue-task-meta">{executionWait}</p>}
                  {(task.clarification_waits ?? []).map(wait => <p className="queue-task-meta" key={wait.clarification_id}>
                    {workerNames.get(wait.requesting_worker_id) ?? "Worker unavailable"}: {wait.delivery_state === "uncertain"
                      ? "question delivery unconfirmed · needs reconciliation before retry"
                      : wait.delivery_state === "delivered" ? "question delivered · reply pending"
                      : "question awaiting delivery"}
                  </p>)}
                  {checks.has(task.id) && <div className="queue-task-meta">
                    <QueueEvidence label="Recovery observation" text={checks.get(task.id)!.reason} />
                    {checks.get(task.id)!.delivery && <QueueEvidence label="Latest recovery delivery" summaryText={checks.get(task.id)!.delivery!.state} text={`${checks.get(task.id)!.delivery!.state} · message ${checks.get(task.id)!.delivery!.message_id}`} />}
                    {checks.get(task.id)!.last_assessment && <QueueEvidence label="Previous Queen assessment (not rechecked here)" text={`${checks.get(task.id)!.last_assessment!.reason} Source: ${checks.get(task.id)!.last_assessment!.source}`} />}
                  </div>}
                  {briefing && <p className="queue-task-meta">Briefing held: {holdReason(briefing)} · queued {briefingWait([briefing], now / 1000)} <BlockingTaskLink briefing={briefing} onOpenTask={onOpenTask} /></p>}
                  {checkedWaits.has(task.id) && <div className="queue-task-meta">
                    <QueueEvidence label="Waiting for" text={checkedWaits.get(task.id)!.assessment.condition} />
                    <details className="decision-argument"><summary>Last checked by Queen · {new Date(checkedWaits.get(task.id)!.recorded_at * 1000).toLocaleString()}</summary>
                      <p className="decision-prose">{checkedWaits.get(task.id)!.assessment.evidence}</p>
                      <p className="decision-prose">Source: {checkedWaits.get(task.id)!.assessment.source}</p>
                      <p>This records a checked wait, not approval to resume or proof that the task is complete.</p>
                    </details>
                  </div>}
                  {rechecks.has(task.id) && <div className="queue-task-meta">
                    <QueueEvidence label="Previously waiting for (not rechecked)" text={rechecks.get(task.id)!.assessment.condition} />
                    <details className="decision-argument"><summary>Previous external check · {new Date(rechecks.get(task.id)!.recorded_at * 1000).toLocaleString()}</summary>
                      <p className="decision-prose">{rechecks.get(task.id)!.assessment.evidence}</p>
                      <p className="decision-prose">Source: {rechecks.get(task.id)!.assessment.source}</p>
                      <p>Queen must check whether this condition still applies. This is historical evidence, not a confirmed current blocker or a request for you.</p>
                    </details>
                  </div>}
                  {investigations.has(task.id) && <div className="queue-task-meta">
                    <QueueEvidence label="Queen still needs evidence" text={investigations.get(task.id)!.assessment.condition} />
                    <details className="decision-argument"><summary>What Queen checked</summary>
                      <p className="decision-prose">{investigations.get(task.id)!.assessment.evidence}</p>
                      <p className="decision-prose">Source: {investigations.get(task.id)!.assessment.source}</p>
                      <p>This remains Queen's responsibility, not a verified wait or a new request for you.</p>
                    </details>
                  </div>}
                  <TaskPrerequisiteList task={task} workerNames={workerNames} onOpenTask={onOpenTask} compact />
                  {workerAwaitingAnswer(task, workerById.get(task.assigned_worker_id ?? "")) && <div className="queue-task-meta">
                    <p>Worker reports waiting for an answer · check Needs you or its current prompt. This observation does not establish a task blocker.</p>
                    {onOpenWorker && task.assigned_session_id && <button type="button" onClick={() => onOpenWorker(task.assigned_session_id!)}
                      aria-label={`Open worker ${workerNames.get(task.assigned_worker_id ?? "") ?? "terminal"}`}>
                      Open worker
                    </button>}
                  </div>}
                  {task.state === "blocked" && task.blocked_until != null && <p className="queue-task-meta">
                    {Number.isFinite(task.blocked_until) && Number.isFinite(new Date(task.blocked_until * 1000).getTime())
                      ? task.blocked_until * 1000 > now
                        ? `Scheduled hold until ${new Date(task.blocked_until * 1000).toLocaleString()}`
                        : "Recorded hold ended · Queen reassesses remaining blockers"
                      : "Recorded hold deadline unavailable"}
                  </p>}
                  {task.state === "blocked" && task.blocked_note?.trim() && (
                    <QueueEvidence label="Recorded when blocked" text={task.blocked_note} />
                  )}
                  {task.state === "ready" && task.set_aside?.why.trim() && (
                    <QueueEvidence label="Set aside" text={task.set_aside.why} />
                  )}
                  {task.state === "review" && task.next_move_owner === "worker" && task.review_request_id && task.review_request && (
                    <QueueEvidence label="Queen asks" text={task.review_request} />
                  )}
                </li>
                );
              })}
            </ul>
            </section>)}
            </RowContainer>
          </article>
        );
      })}
      <DeliveryWaitList held={heldDeliveries} />
      {reviewQueue?.truncated && <p role="status">Queen review details are partial; unchecked work stays in its recorded queue.</p>}
      {!reviewQueue && <p className="queue-meaning">Queen's checked-wait details are unavailable; showing recorded task ownership.</p>}
      {extraWaits.length > 0 && <article className="queue-group" data-owner="blocked">
        <header><h2>Blocked work awaiting reconciliation <span className="queue-count">{extraWaits.length}</span></h2>
          <p className="queue-meaning">Reported by the coordinator but absent from the current task list. Age alone does not require your approval.</p></header>
        <ul>{extraWaits.map((wait) => <li key={wait.task_id}><button type="button" onClick={() => onOpenTask(wait.task_id)}>
          <span className="queue-task-title">{wait.title}</span>
          <span className="queue-task-meta">{wait.worker_name} · blocked {ageLabel(Math.max(0, Math.floor(wait.blocked_for_seconds / 3600)))}</span>
        </button></li>)}</ul>
      </article>}
      <HeldBriefingList briefings={extraBriefings} onOpenTask={onOpenTask} />
      {activeWork.length > 0 && <details className="queue-group queue-active">
        <summary>Marked active <span className="queue-count">{activeWork.length}</span></summary>
        <p className="queue-meaning">Recorded task state, not proof of current provider activity. Delivery exceptions remain visible above.</p>
        <ul>{activeWork.map((task) => <li key={task.id}><button type="button" onClick={() => onOpenTask(task.id)}>
          <span className="queue-task-title">{task.title}</span>
          <span className="queue-task-meta">{task.assigned_worker_id ? workerNames.get(task.assigned_worker_id) ?? "assigned" : "unassigned"}</span>
        </button></li>)}</ul>
      </details>}
    </section>
  );
}
