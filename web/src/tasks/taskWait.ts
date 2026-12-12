import type { Task, TaskLane, TaskWait, WaitMover, Worker } from "../api";

function when(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** What a blocked task waits for, in one line (ADR 0119). */
export function waitLabel(wait: TaskWait) {
  const back = wait.resume_at ? `, back ${when(wait.resume_at)}` : "";
  switch (wait.kind) {
    case "operator_action":
      return wait.done_at ? "You: done" : `You: ${wait.needs}`;
    case "queen":
      return wait.done_at ? "Queen: answered" : `Queen: ${wait.needs}`;
    case "outside":
      // A needs line is a sentence; its full stop would sit before ", back".
      return `${wait.party ?? "An outside party"}: ${back ? wait.needs.replace(/\.+\s*$/, "") : wait.needs}${back}`;
    case "date":
      return `A date${back}`;
    case "task":
    case "decision":
      return wait.needs;
  }
}

/**
 * The lane a task sits in on the board (ADR 0210, ADR 0240), as the server
 * read it. A blocked task from a server that sent no lane is in Blocked,
 * where every blocked task was before.
 */
export function laneOf(task: Task): TaskLane | null {
  if (task.state !== "blocked") return null;
  return task.lane ?? "blocked";
}

/**
 * Whether a blocked task sits in Scheduled or Waiting on: it waits on its own
 * date or on a person, not on another task (ADR 0240).
 */
export function comesBackByItself(task: Task): boolean {
  const lane = laneOf(task);
  return lane === "scheduled" || lane === "waiting_on_others";
}

/** When a scheduled task comes back by itself, or null when nothing says. */
export function returnsAt(task: Task): number | null {
  return task.lane_through?.returns_at ?? task.wait?.resume_at ?? task.blocked_until ?? null;
}

/**
 * A Check task's check while it is the task's own wait: it still holds, and
 * nobody's wait was set on top of it (ADR 0222).
 */
export function holdingCheck(task: Task) {
  const check = task.check;
  if (!check?.holding) return null;
  return !task.wait || task.wait.kind === "date" ? check : null;
}

/**
 * One line for a blocked task's card: the task or who it waits on, and when
 * it is back (ADR 0240). A task that waits on another task and a person names
 * both. Null when nothing is recorded.
 */
export function cardWaitLabel(task: Task): string | null {
  const check = holdingCheck(task);
  if (check) {
    return check.due_at
      ? `Check due ${when(check.due_at)}`
      : `Blocked by “${check.checks_task_title}” until its ${check.environment} deployment`;
  }
  const through = task.lane_through;
  if (through) {
    const blockedBy = `Blocked by “${through.title}”${through.returns_at ? `, back ${when(through.returns_at)}` : ""}`;
    return task.wait && personLine(task.wait) ? `${blockedBy}; ${waitLabel(task.wait)}` : blockedBy;
  }
  if (task.wait) return waitLabel(task.wait);
  if (laneOf(task) !== "scheduled") return null;
  const back = returnsAt(task);
  return back ? `A date, back ${when(back)}` : "A date";
}

function shortDate(seconds: number) {
  return new Date(seconds * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** Who a wait on a person waits on, until they act, or null for any other wait. */
function personLine(wait: TaskWait): string | null {
  switch (wait.kind) {
    case "operator_action":
      return wait.done_at ? null : "Waiting on you";
    case "queen":
      return wait.done_at ? null : "Waiting on Queen";
    case "decision":
      return "Waiting on a decision";
    case "outside":
      return `Waiting on ${wait.party ?? "an outside party"}${wait.resume_at ? `, rechecks ${shortDate(wait.resume_at)}` : ""}`;
    case "task":
    case "date":
      return null;
  }
}

/**
 * What a blocked task waits on, in a few words for its row: "Blocked by
 * “Schema change” (Dec 9)", "Waiting on Google Play, rechecks Dec 9" (ADR
 * 0211, ADR 0240). A task that waits on another task and a person names both.
 * The full wait is on its card.
 */
export function waitLine(task: Task): string | null {
  if (task.state !== "blocked") return null;
  const check = holdingCheck(task);
  if (check) return check.due_at ? `Check due ${shortDate(check.due_at)}` : `Blocked by “${check.checks_task_title}” until its ${check.environment} deployment`;
  const wait = task.wait;
  const person = wait ? personLine(wait) : null;
  // A server without lane_through still sends the prerequisites. Abandoned or
  // removed work will never finish, so it holds nothing.
  const holder = task.lane_through?.title
    ?? (task.prerequisites ?? []).find((item) => !item.removed && item.state !== "completed" && item.state !== "abandoned")?.title;
  if (holder) {
    const back = task.lane_through?.returns_at;
    const blockedBy = `Blocked by “${holder}”${back ? ` (${shortDate(back)})` : ""}`;
    return person ? `${blockedBy}; ${person.charAt(0).toLowerCase()}${person.slice(1)}` : blockedBy;
  }
  if (person) return person;
  if (!wait) return task.blocked_until ? `Back ${shortDate(task.blocked_until)}` : null;
  switch (wait.kind) {
    case "operator_action":
      return "You: done";
    case "queen":
      return "Queen answered";
    case "task":
      return "Blocked by another task";
    case "date":
      return wait.resume_at ? `Back ${shortDate(wait.resume_at)}` : "Waiting on a date";
    default:
      return null;
  }
}

/**
 * Who moves the task another task waits on, in a word or two (ADR 0248): that
 * task's own next move. Shared work nobody holds is its repository's
 * workers'; past its own limit it reads Queen, as its own row does.
 */
export function moverName(mover: WaitMover, workers: readonly Worker[]): string {
  switch (mover.owner) {
    case "operator":
      return "You";
    case "queen":
      return "Queen";
    case "release":
      return "Shipping";
    case "blocked":
      return "Another wait";
    case "nobody":
      return "Nobody";
    case "worker": {
      if (mover.worker_id) return workers.find((worker) => worker.id === mover.worker_id)?.name ?? "Its worker";
      const repository = mover.workspace.split(/[\\/]/).filter(Boolean).at(-1) ?? mover.workspace;
      return `${repository} workers`;
    }
  }
}

const behindVerbs: Partial<Record<Task["state"], string>> = {
  review: "Waits on", draft: "Waits on", awaiting_release: "Ships after",
};

/**
 * A Review or a Draft behind another task, or merged work whose release waits
 * for one, in a few words for its row: what it waits on and who moves that
 * (ADR 0248, ADR 0280). Null for any other task.
 */
export function waitingBehindLine(task: Task, workers: readonly Worker[]): string | null {
  const verb = behindVerbs[task.state];
  const through = task.lane_through;
  if (!verb || !through) return null;
  const line = `${verb} “${through.title}”`;
  return through.moved_by ? `${line} · ${moverName(through.moved_by, workers)}` : line;
}
