import type { Task, TaskWait } from "../api";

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
 * The lane a task sits in on the board (ADR 0210), as the server read it from
 * its wait. A blocked task from a server that sent no lane is in Blocked,
 * where every blocked task was before.
 */
export function laneOf(task: Task): "blocked" | "scheduled" | null {
  if (task.state !== "blocked") return null;
  return task.lane ?? "blocked";
}

/** When a scheduled task comes back by itself, or null when nothing says. */
export function returnsAt(task: Task): number | null {
  return task.wait?.resume_at ?? task.blocked_until ?? null;
}

/** One line for a scheduled card: who or what it waits on, and when it is back. */
export function scheduledLabel(task: Task) {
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
  const wait = task.wait;
  if (!wait) {
    if (task.blocked_until) return `Back ${shortDate(task.blocked_until)}`;
    const upstream = (task.prerequisites ?? []).filter((item) => !item.removed && item.state !== "completed");
    if (upstream.length > 0) return `Waiting on “${upstream[0].title}”${upstream.length > 1 ? ` and ${upstream.length - 1} more` : ""}`;
    return null;
  }
  switch (wait.kind) {
    case "operator_action":
      return wait.done_at ? "You: done" : "Waiting on you";
    case "queen":
      return wait.done_at ? "Queen answered" : "Waiting on Queen";
    case "decision":
      return "Waiting on a decision";
    case "task": {
      const upstream = (task.prerequisites ?? []).find((item) => !item.removed && item.state !== "completed");
      return upstream ? `Waiting on “${upstream.title}”` : "Waiting on another task";
    }
    case "outside":
      return `Waiting on ${wait.party ?? "an outside party"}${wait.resume_at ? `, rechecks ${shortDate(wait.resume_at)}` : ""}`;
    case "date":
      return wait.resume_at ? `Back ${shortDate(wait.resume_at)}` : "Waiting on a date";
  }
}
