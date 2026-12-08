import type { Task, TaskLane, TaskWait } from "../api";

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
 * The lane a task sits in on the board (ADR 0210, ADR 0219), as the server
 * read it. A blocked task from a server that sent no lane is in Blocked,
 * where every blocked task was before.
 */
export function laneOf(task: Task): TaskLane | null {
  if (task.state !== "blocked") return null;
  return task.lane ?? "blocked";
}

/** Whether a task waits only for a time or a party off the board, and comes back by itself. */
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
function holdingCheck(task: Task) {
  const check = task.check;
  if (!check?.holding) return null;
  return !task.wait || task.wait.kind === "date" ? check : null;
}

/** One line for a scheduled card: who or what it waits on, and when it is back. */
export function scheduledLabel(task: Task) {
  const check = holdingCheck(task);
  if (check) {
    return check.due_at
      ? `Check due ${when(check.due_at)}`
      : `Starts after the ${check.environment} deployment of “${check.checks_task_title}”`;
  }
  const through = task.lane_through;
  if (through) {
    const back = through.returns_at ? `, back ${when(through.returns_at)}` : "";
    return task.lane === "waiting_on_others" ? `Through “${through.title}”, waiting on others${back}` : `After “${through.title}”${back}`;
  }
  if (task.wait) return waitLabel(task.wait);
  const back = returnsAt(task);
  return back ? `A date, back ${when(back)}` : "A date";
}

function shortDate(seconds: number) {
  return new Date(seconds * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/**
 * What a blocked task waits on, in a few words for its row: "waiting on
 * Google Play, rechecks Dec 9" (ADR 0211). The full wait is on its card.
 */
export function waitLine(task: Task): string | null {
  if (task.state !== "blocked") return null;
  const check = holdingCheck(task);
  if (check) return check.due_at ? `Check due ${shortDate(check.due_at)}` : `Starts after the ${check.environment} deployment`;
  const through = task.lane_through;
  if (through) {
    if (task.lane === "waiting_on_others") return `Waiting on others through “${through.title}”${through.returns_at ? `, rechecks ${shortDate(through.returns_at)}` : ""}`;
    return `Back after “${through.title}”${through.returns_at ? ` (${shortDate(through.returns_at)})` : ""}`;
  }
  const wait = task.wait;
  if (!wait) {
    if (task.blocked_until) return `Back ${shortDate(task.blocked_until)}`;
    const upstream = (task.prerequisites ?? []).filter((item) => !item.removed && item.state !== "completed");
    if (upstream.length > 0) return `Waiting on “${upstream[0].title}”${upstream.length > 1 ? ` and ${upstream.length - 1} more` : ""}`;
    return null;
  }
  const holder = (task.prerequisites ?? []).find((item) => !item.removed && item.state !== "completed");
  // Answered and still blocked, it waits on the task that holds it.
  const heldBy = holder ? `Waiting on “${holder.title}”` : null;
  switch (wait.kind) {
    case "operator_action":
      return wait.done_at ? (heldBy ?? "You: done") : "Waiting on you";
    case "queen":
      return wait.done_at ? (heldBy ?? "Queen answered") : "Waiting on Queen";
    case "decision":
      return "Waiting on a decision";
    case "task":
      return heldBy ?? "Waiting on another task";
    case "outside":
      return `Waiting on ${wait.party ?? "an outside party"}${wait.resume_at ? `, rechecks ${shortDate(wait.resume_at)}` : ""}`;
    case "date":
      return wait.resume_at ? `Back ${shortDate(wait.resume_at)}` : "Waiting on a date";
  }
}
