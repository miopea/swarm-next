import type { Task } from "../api";
import { isOpenTaskState, prerequisiteOutstanding } from "../api/tasks";
import { holdingCheck } from "./taskWait";

/**
 * What the open work is, in the words of somebody asking how much there is to
 * do. The tabs say which state a task is in; a state is not an answer to that.
 * "323 open" read as 323 things to do, and 103 of them were.
 */
export type OpenPart = "can_start" | "in_progress" | "waiting" | "check_later" | "built" | "draft";

/** Every part, in the order the line reads. */
export const OPEN_PARTS: readonly { id: OpenPart; label: string; one?: string; help: string }[] = [
  { id: "can_start", label: "can start", help: "Ready, and waiting for nothing but a free worker" },
  { id: "in_progress", label: "being worked on", help: "A worker is on it now" },
  { id: "waiting", label: "waiting", help: "Waits on another task, a person or a date" },
  { id: "check_later", label: "checks for later", one: "check for later", help: "Looks at finished work again once it has run for a while" },
  { id: "built", label: "built, not closed", help: "Finished, and in review or waiting for its release" },
  { id: "draft", label: "drafts", one: "draft", help: "Written down, and not accepted yet" },
];

/**
 * The one part an open task is in, or null for finished work.
 *
 * Every open state has an answer, and one this build has not heard of waits:
 * a task left out would make the parts add up to less than the total, which is
 * the question this line exists to settle.
 */
export function partOf(task: Task): OpenPart | null {
  if (!isOpenTaskState(task.state)) return null;
  switch (task.state) {
    case "active":
      return "in_progress";
    case "review":
    case "awaiting_release":
      return "built";
    case "draft":
      return "draft";
    case "ready":
      return (task.prerequisites ?? []).some(prerequisiteOutstanding) ? "waiting" : "can_start";
    case "blocked":
      return holdingCheck(task) ? "check_later" : "waiting";
    default:
      return "waiting";
  }
}

export function emptyParts(): Record<OpenPart, number> {
  return { can_start: 0, in_progress: 0, waiting: 0, check_later: 0, built: 0, draft: 0 };
}

/** How many of `tasks` each part holds. The parts add up to the open total. */
export function countParts(tasks: readonly Task[]): Record<OpenPart, number> {
  const counts = emptyParts();
  for (const task of tasks) {
    const part = partOf(task);
    if (part) counts[part] += 1;
  }
  return counts;
}

/** A part's words after its number: "1 draft", "3 drafts". */
export function partLabel(part: (typeof OPEN_PARTS)[number], count: number): string {
  return count === 1 && part.one ? part.one : part.label;
}

/** The parts that hold anything, in one line: "103 can start · 5 being worked on". */
export function partsLine(counts: Record<OpenPart, number>): string {
  return OPEN_PARTS.filter((part) => counts[part.id]).map((part) => `${counts[part.id]} ${partLabel(part, counts[part.id])}`).join(" · ");
}
