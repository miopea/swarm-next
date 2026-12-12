import type { Task, TaskImpact, TaskUpdateInput } from "../api";

/** Who a task matters to, in the words the server's own lines use (ADR 0263). */
export const impactLabels: Record<TaskImpact, string> = {
  broken_now: "Broken for people now",
  security: "A security risk",
  dated_launch: "Needed for a launch",
  improvement: "An improvement",
  tidy_up: "Tidying up",
};

/** The two facts as a form holds them, where nothing is an empty string. */
export type ImportanceFields = { due_on: string; impact: TaskImpact | "" };

export function importanceOf(task: Task): ImportanceFields {
  return { due_on: task.importance?.due_on ?? "", impact: task.importance?.impact ?? "" };
}

/**
 * Only what changed. Sending a fact says what it is, which answers any proposal
 * about it, so an edit of the title must not send either.
 */
export function importanceChange(task: Task, fields: ImportanceFields): Pick<TaskUpdateInput, "due_on" | "impact"> {
  const saved = importanceOf(task);
  return {
    ...(fields.due_on === saved.due_on ? {} : { due_on: fields.due_on || null }),
    ...(fields.impact === saved.impact ? {} : { impact: fields.impact || null }),
  };
}

/** The facts after a proposal is used, or turned down and left as they were. */
export function answeredProposal(task: Task, use: boolean): Pick<TaskUpdateInput, "due_on" | "impact"> {
  const proposed = task.importance?.proposed;
  return {
    ...(proposed?.due_on ? { due_on: use ? proposed.due_on : task.importance?.due_on ?? null } : {}),
    ...(proposed?.impact ? { impact: use ? proposed.impact : task.importance?.impact ?? null } : {}),
  };
}

/** "Dec 15", and the year when it is not this one. The day is the operator's own, so no time zone moves it. */
export function dueDay(dueOn: string, now: Date = new Date()): string {
  const [year, month, day] = dueOn.split("-").map(Number);
  return new Date(year, month - 1, day).toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    ...(year === now.getFullYear() ? {} : { year: "numeric" }),
  });
}
