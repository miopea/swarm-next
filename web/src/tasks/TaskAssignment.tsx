import { useState, type FormEvent } from "react";

import type { HeldBriefing, Task, TaskState, Worker } from "../api";
import { holdReason } from "../orchestration/HeldBriefingList";
import { prerequisiteOutstanding, prerequisiteSatisfied } from "../api/tasks";
import { workerAttention } from "../workers/workerAttention";

// Both sets describe the delivery of a MESSAGE, not the state of the task.
// "Queen notified" sat on a Blocked row and read as a statement about the
// block; the operator could not tell what it was claiming. Each label now names
// what was sent and which way it travelled.
const dispatchLabels = {
  queued: "Briefing queued · delivery has not started",
  dispatching: "Sending this task's briefing to the worker",
  delivered: "The worker has this task's briefing",
  uncertain: "Briefing delivery unconfirmed — the task record remains authoritative",
} as const;

const outcomeDeliveryLabels = {
  queued: "This task's handoff is queued for Queen",
  dispatching: "This task's handoff is queued for Queen",
  delivered: "Queen has this task's handoff",
  uncertain: "Handoff delivery unconfirmed — the task record remains authoritative",
} as const;

/** The assign menu's value for routing a task to a shared repository. */
export const SHARED_CHOICE_PREFIX = "shared:";

/**
 * The repositories two or more of these workers share, each once, in the
 * order the workers are listed (ADR 0198).
 */
function sharedRepositories(workers: Worker[]): { repository: string; label: string; names: string[] }[] {
  const shared = new Map<string, { repository: string; label: string; names: string[] }>();
  for (const worker of workers) {
    if (!worker.shared_repository) continue;
    const entry = shared.get(worker.shared_repository.repository)
      ?? { ...worker.shared_repository, names: [] };
    entry.names.push(worker.name);
    shared.set(entry.repository, entry);
  }
  return [...shared.values()];
}

export default function TaskAssignment({ task, heldBriefing, workers, busy, onAssign, onOpenWorker, onTransition, onStartWorker }: {
  task: Task;
  heldBriefing?: HeldBriefing;
  workers: Worker[];
  busy: boolean;
  onAssign: (task: Task, workerId: string) => Promise<void>;
  onOpenWorker: (sessionId: string) => void;
  onTransition: (task: Task, state: TaskState, note?: string) => Promise<void>;
  onStartWorker: (task: Task) => Promise<void>;
}) {
  const assignableWorkers = workers.filter((worker) => worker.role !== "queen");
  const targetWorker = assignableWorkers.find((worker) => worker.id === task.assigned_worker_id);
  // Asked of the worker, not of the session this task was assigned to. A worker
  // gets a new session every time it restarts, so judging from the recorded
  // session made every task assigned before a restart offer to wake a worker
  // that was already running.
  const workerRunning = Boolean(targetWorker?.running && targetWorker.active_session_id);
  const repositories = sharedRepositories(assignableWorkers);
  const selected = task.shared
    ? `${SHARED_CHOICE_PREFIX}${task.shared.repository}`
    : targetWorker?.id ?? "";

  return (
    <div className="task-assignment-cell">
      <div className="task-current-worker">
        <span className="task-meta-label">Swarm worker</span>
        {task.shared ? (
          <strong className="task-owner">Shared · {task.shared.label}</strong>
        ) : targetWorker?.active_session_id ? (
          <button type="button" className="task-owner task-owner-link" onClick={() => onOpenWorker(targetWorker.active_session_id!)}>{targetWorker.name}</button>
        ) : <strong className="task-owner">{targetWorker?.name ?? "Unassigned"}</strong>}
      </div>
      {task.shared && (
        <p className="task-dispatch" role="status">
          No worker holds this yet. Swarm hands it to the first of {task.shared.workers.map((worker) => worker.name).join(", ")} to rest with no better-placed work of its own.
        </p>
      )}
      {task.pin && task.pin.worker_id === targetWorker?.id && (
        <p className="task-dispatch">Pinned to {targetWorker.name}: {task.pin.reason}</p>
      )}
      <div className="assignment-row">
        <label className="visually-hidden" htmlFor={`assignment-${task.id}`}>Assign Swarm worker</label>
        <select
          aria-label={`Assign Swarm worker for ${task.title}`}
          id={`assignment-${task.id}`}
          value={selected}
          onChange={(event) => void onAssign(task, event.target.value)}
          disabled={busy || assignableWorkers.length === 0}
        >
          <option value="">Unassigned</option>
          {repositories.map((repository) => (
            <option key={repository.repository} value={`${SHARED_CHOICE_PREFIX}${repository.repository}`}>
              Shared · {repository.label} · {repository.names.length} workers
            </option>
          ))}
          {assignableWorkers.map((worker) => (
            <option key={worker.id} value={worker.id}>{worker.name} · {workerAttention(worker).compactLabel}</option>
          ))}
        </select>
      </div>
      {task.dispatch_state && <p className={`task-dispatch task-dispatch-${task.dispatch_state}`} role="status">{task.dispatch_state === "queued"
        ? task.prerequisites?.some((item) => !prerequisiteSatisfied(item))
          ? "This task's briefing waits for its prerequisites"
          : heldBriefing ? `Briefing held: ${holdReason(heldBriefing)}` : dispatchLabels.queued
        : dispatchLabels[task.dispatch_state]}</p>}
      {task.outcome_delivery_state && <p className={`task-dispatch task-dispatch-${task.outcome_delivery_state}`} role="status">{outcomeDeliveryLabels[task.outcome_delivery_state]}</p>}
      {(targetWorker || task.state !== "ready") && (
        <PrimaryTaskAction task={task} workerRunning={workerRunning} targetWorker={targetWorker} busy={busy} onTransition={onTransition} onStartWorker={onStartWorker} />
      )}
    </div>
  );
}

function PrimaryTaskAction({ task, workerRunning, targetWorker, busy, onTransition, onStartWorker }: {
  task: Task;
  workerRunning: boolean;
  targetWorker: Worker | undefined;
  busy: boolean;
  onTransition: (task: Task, state: TaskState, note?: string) => Promise<void>;
  onStartWorker: (task: Task) => Promise<void>;
}) {
  // A draft is held only by work that can still finish (ADR 0135), the test
  // its status uses. Ready and Blocked work waits until each one is satisfied.
  const waiting = task.state === "draft"
    ? task.prerequisites?.some(prerequisiteOutstanding)
    : ["ready", "blocked"].includes(task.state) && task.prerequisites?.some((item) => !prerequisiteSatisfied(item));
  if (waiting) {
    return <p className="task-dispatch" role="status">Waiting for prerequisites · Queen coordinates the next move</p>;
  }
  if (task.state === "draft") return <button disabled={busy} onClick={() => void onTransition(task, "ready")}>Mark ready</button>;
  if (task.state === "ready" && !workerRunning) return <button disabled={busy || !targetWorker} onClick={() => void onStartWorker(task)}>{targetWorker ? `Wake ${targetWorker.name}` : "Choose worker"}</button>;
  if (task.state === "ready") return <button disabled={busy} onClick={() => void onTransition(task, "active")}>Start work</button>;
  if (task.state === "active") return <button disabled={busy} onClick={() => void onTransition(task, "review")}>Send to review</button>;
  if (task.state === "blocked") return <button disabled={busy} onClick={() => void onTransition(task, "ready")}>Mark ready</button>;
  if (task.state === "review") return <CompletionReview task={task} busy={busy} onTransition={onTransition} />;
  return null;
}

function CompletionReview({ task, busy, onTransition }: {
  task: Task;
  busy: boolean;
  onTransition: (task: Task, state: TaskState, note?: string) => Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [evidence, setEvidence] = useState("");
  const trimmedEvidence = evidence.trim();

  async function complete(event: FormEvent) {
    event.preventDefault();
    if (!trimmedEvidence) return;
    await onTransition(task, "completed", trimmedEvidence);
  }

  if (!open) {
    return <button disabled={busy} onClick={() => setOpen(true)}>Finish review</button>;
  }

  return (
    <form className="task-completion-form" aria-label={`Complete ${task.title}`} onSubmit={(event) => void complete(event)}>
      <label htmlFor={`completion-evidence-${task.id}`}>Completion evidence</label>
      <textarea
        id={`completion-evidence-${task.id}`}
        value={evidence}
        onChange={(event) => setEvidence(event.target.value)}
        placeholder="What did you verify? Include release or handoff evidence when shipping was part of done."
        maxLength={4000}
        rows={3}
        autoFocus
      />
      <p>This becomes part of the durable task history.</p>
      <div>
        <button disabled={busy || !trimmedEvidence}>Complete task</button>
        <button type="button" className="text-button" disabled={busy} onClick={() => setOpen(false)}>Cancel</button>
      </div>
    </form>
  );
}
