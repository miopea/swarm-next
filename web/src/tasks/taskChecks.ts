import type { TaskCheck } from "../api/tasks";

/**
 * Follow-up checks, in words (ADR 0324). A check is a short read that shows
 * finished work did what it was for. It is kept with that work, Swarm gives it
 * to a free worker when it is due, and only a failed one makes a task, so the
 * board counts checks apart from the open work.
 */

function when(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

/** Where a check stands, for its line. `nameOf` gives a worker's name. */
export function checkStands(check: TaskCheck, nameOf: (workerId: string) => string | undefined, now: number = Date.now()): string {
  const closed = check.closed_at ? ` ${when(check.closed_at)}` : "";
  switch (check.result) {
    case "pass": return `Passed${closed}`;
    case "fail": return `Failed${closed}`;
    case "task": return `Took more than a read, so it became a task${closed}`;
    case "dropped": return `Not read${closed}`;
    default: break;
  }
  if (check.with_worker) return `${nameOf(check.with_worker) ?? "A worker"} is reading it`;
  if (!check.due_at) return `Waits for its ${check.environment} deployment`;
  return check.due_at * 1000 <= now ? "Due now, for the next free worker" : `Due ${when(check.due_at)}`;
}

/** "1 check", "24 checks". */
export function checksCount(count: number): string {
  return `${count} ${count === 1 ? "check" : "checks"}`;
}
