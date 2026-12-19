import type { DecisionRequest, Task, TaskCheck, Worker } from "../api";
import { needsOperatorDecision } from "../decisions/decisionAttention";
import { sharedWith } from "../tasks/taskBoardModel";
import { comesBackByItself, returnsAt } from "../tasks/taskWait";
import { workerAttention } from "./workerAttention";

/**
 * The line under a running worker's name: what it is doing (ADR 0220).
 * `untracked` marks work the board cannot see.
 */
export type WorkerTitleLine = { text: string; untracked?: true };

function when(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

/**
 * What a running worker is doing, from its tasks, its terminal and what it
 * has asked the operator, in this order:
 *
 * 1. its Active task's title;
 * 2. "Asking you: …", naming the permission prompt's tool, its oldest
 *    question, or a question in its terminal;
 * 3. "Reading a check: <title>" while it has a check to read, naming the
 *    finished task it is kept with (ADR 0324);
 * 4. "Finishing: <title>" when it is busy with no Active task but holds work
 *    in Review or Awaiting release whose next move is its own, such as
 *    merging on Queen's GO or answering a returned review; the newest such
 *    task, with how many more there are;
 * 5. "Working with no task Active", flagged, when it is busy with nothing
 *    the board can name, which is work the board cannot see;
 * 6. "Back <time>: <title>" for its soonest task that comes back by itself,
 *    or "Nothing waiting", when it rests. The state word beside its name
 *    already says Resting, and the rail is narrow. While its repository has
 *    shared work Ready, whose number is under this line, it says "Nothing of
 *    its own waiting".
 *
 * Undefined for a sleeping worker, Queen, and a state the line does not
 * describe (with you, blocked), where the caller keeps its own line.
 */
export function workerTitleLine(
  worker: Worker,
  tasks: readonly Task[],
  decisions: readonly DecisionRequest[],
  checks: readonly TaskCheck[] = [],
  now: number = Date.now(),
): WorkerTitleLine | undefined {
  if (!worker.running || worker.role === "queen") return undefined;
  const active = tasks.find((task) => task.assigned_worker_id === worker.id && task.state === "active");
  if (active) return { text: active.title };
  if (worker.permission_prompt) {
    const tool = worker.permission_prompt.tool;
    return { text: `Asking you: ${tool ? `permission to use ${tool}` : "a permission prompt"}` };
  }
  const attention = workerAttention(worker, now);
  const working = attention.state === "buzzing" || worker.provider_activity === "active";
  if (attention.state === "awaiting_operator" && !working) {
    const question = decisions
      .filter((decision) => decision.requesting_worker_id === worker.id && needsOperatorDecision(decision))
      .sort((left, right) => left.created_at - right.created_at)[0];
    return { text: `Asking you: ${question ? question.title : "a question in its terminal"}` };
  }
  const check = checks.find((one) => one.with_worker === worker.id);
  if (check && (working || attention.state === "resting")) return { text: `Reading a check: ${check.checks_task_title}` };
  if (working) {
    // Finished work Queen sent back to it, to merge on her GO or to answer,
    // is work the board can name. Flagging it trained the operator to read
    // the warning as noise (2026-12-13).
    const finishing = tasks
      .filter((task) => task.assigned_worker_id === worker.id
        && (task.state === "review" || task.state === "awaiting_release")
        && task.next_move_owner === "worker")
      .sort((left, right) => right.updated_at - left.updated_at);
    const [newest] = finishing;
    if (newest) {
      const more = finishing.length > 1 ? ` (+${finishing.length - 1} more)` : "";
      return { text: `Finishing: ${newest.title}${more}` };
    }
    return { text: "Working with no task Active", untracked: true };
  }
  if (attention.state !== "resting") return undefined;
  const next = tasks
    .filter((task) => task.assigned_worker_id === worker.id && comesBackByItself(task) && returnsAt(task) !== null)
    .sort((left, right) => (returnsAt(left) ?? 0) - (returnsAt(right) ?? 0) || left.position - right.position)[0];
  if (!next) return { text: tasks.some((task) => task.state === "ready" && sharedWith(task, worker)) ? "Nothing of its own waiting" : "Nothing waiting" };
  return { text: `Back ${when(returnsAt(next) ?? 0)}: ${next.title}` };
}
