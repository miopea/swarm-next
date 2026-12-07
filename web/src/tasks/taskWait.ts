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
