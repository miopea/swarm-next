import type { Task, Worker } from "../api";
import { isOpenTaskState } from "../api/tasks";
import { compareInQueue, repositoryOf } from "../tasks/taskBoardModel";
import { laneOf } from "../tasks/taskWait";

/**
 * How a worker's open work is summarised: the natural progression, so a chip
 * reads "1 active · 2 blocked · 6 ready".
 *
 * ⚠️ EVERY OPEN STATE MUST BE HERE. A state missing from this list is silently
 * dropped from the summary, so the chip and the "+N" badge beside it disagree
 * by exactly that state's count. `awaiting_release` was missing until
 * 2026-09-02: a worker with 25 finished-and-unshipped tasks read "1 review · 6
 * blocked" next to a badge saying +31, and the operator asked which was the
 * error. Neither was — they were counting different things, and only one said so.
 */
const WORK_ORDER: Task["state"][] = [
  "active",
  "review",
  "awaiting_release",
  "blocked",
  "ready",
  "draft",
];

/**
 * Which single task answers "what is this worker on".
 *
 * Not the same question as the summary above, and ordering it the same way was
 * wrong: `blocked` and `review` are both states where the worker is waiting on
 * somebody else, so neither should outrank work it can actually pick up.
 *
 * The operator hit exactly that — one blocked task and fifteen ready ones, with
 * the blocked one shown as the worker's current task: "why is that one showing
 * as the active task?" It outranked every task the worker could have started.
 */
const CURRENT_ORDER: Task["state"][] = [
  "active",
  "ready",
  "review",
  "blocked",
  "draft",
  // Finished and waiting on a release. The worker is not "on" it in any sense,
  // so it ranks below work that is merely stuck.
  "awaiting_release",
];

/**
 * Where a state sorts, with UNKNOWN STATES LAST.
 *
 * ⚠️ THIS EXISTS BECAUSE `indexOf` RETURNS -1, AND -1 SORTS BEFORE 0. A state
 * missing from an order array did not fall to the end — it jumped to the FRONT
 * and outranked `active`. That is how `awaiting_release` came to be displayed
 * as what a worker was currently on, while its actual review and blocked work
 * sat behind a "+31".
 *
 * Adding the missing state fixes today. This fixes the next one: a state added
 * to the lifecycle and forgotten here now sorts harmlessly last instead of
 * taking over the display.
 */
function rank(order: Task["state"][], state: Task["state"]): number {
  const index = order.indexOf(state);
  return index === -1 ? Number.MAX_SAFE_INTEGER : index;
}

export type WorkerWork = {
  current?: Task;
  /** The Ready task it takes up after `current`, in queue order. */
  next?: Task;
  /** How many wait on something, and how many are finished but not released. */
  waiting: number;
  unreleased: number;
  summary?: string;
  /**
   * The summary with what it folds, for its hover: why each waiting task
   * waits, and, where the worker shares its repository, why its Ready work
   * is its own.
   */
  detail?: string;
  /** Every open task this worker owns, including `current`. */
  openCount: number;
};

/**
 * Why a task that cannot start yet waits, in the words the card's hover uses.
 * Blocked work says what its lane says (ADR 0240); work nobody has routed says
 * so; anything else that cannot start names its state.
 */
function waitReason(task: Task): string {
  switch (laneOf(task)) {
    case "blocked": return "on another task";
    case "scheduled": return "on a date";
    case "waiting_on_others": return "on a person";
    default: break;
  }
  if (task.state === "draft" || task.state === "ready") return "not yet routed";
  return task.state === "awaiting_release" ? "awaiting release" : task.state === "review" ? "in review" : task.state;
}

const WAIT_ORDER = ["on another task", "on a date", "on a person", "not yet routed", "in review", "awaiting release"];

/** "8 on another task · 8 on a date · 7 on a person": every task counted once. */
function waitBreakdown(tasks: readonly Task[]): string {
  const counts = new Map<string, number>();
  tasks.forEach((task) => {
    const reason = waitReason(task);
    counts.set(reason, (counts.get(reason) ?? 0) + 1);
  });
  // A reason not in the order (a state added later) sorts last, never first.
  const place = (reason: string) => {
    const index = WAIT_ORDER.indexOf(reason);
    return index === -1 ? WAIT_ORDER.length : index;
  };
  return [...counts]
    .sort(([left], [right]) => place(left) - place(right))
    .map(([reason, count]) => `${count} ${reason}`)
    .join(" · ");
}

/**
 * `sharesRepository`: the worker's Ready work is then only what stays with
 * it (a task it started and set aside, or one the operator gave it), and its
 * hover says so.
 */
export function workerWork(tasks: Task[], sharesRepository = false): WorkerWork {
  const open = tasks
    // Abandoned work is closed, exactly as completed work is. Counting it as
    // open inflates the badge with work nobody will ever do again.
    .filter((task) => task.state !== "completed" && task.state !== "abandoned")
    .sort((left, right) => {
      const stateOrder = rank(WORK_ORDER, left.state) - rank(WORK_ORDER, right.state);
      return stateOrder || compareInQueue(left, right) || left.created_at - right.created_at;
    });

  if (open.length === 0) return { openCount: 0, waiting: 0, unreleased: 0 };

  const current = [...open].sort((left, right) => {
    const stateOrder = rank(CURRENT_ORDER, left.state) - rank(CURRENT_ORDER, right.state);
    return stateOrder || compareInQueue(left, right) || left.created_at - right.created_at;
  })[0];

  // Every blocked task is one "waiting" count, whatever its lane; its hover
  // says what each waits on (ADR 0240, amended 2026-12-13). Three lane words
  // side by side read as three kinds of work, and "waiting on" beside the
  // repository's "waiting" read as a fourth.
  const counts = new Map<Task["state"], number>();
  open.forEach((task) => counts.set(task.state, (counts.get(task.state) ?? 0) + 1));
  const label = (state: Task["state"]) =>
    state === "awaiting_release" ? "awaiting release" : state === "blocked" ? "waiting" : state;
  const summary = WORK_ORDER
    .map((state) => {
      const count = counts.get(state) ?? 0;
      return count ? `${count} ${label(state)}` : undefined;
    })
    .filter(Boolean)
    .join(" · ");

  const blocked = open.filter((task) => task.state === "blocked");
  const ready = counts.get("ready") ?? 0;
  const detail = [
    `Open work: ${summary}.`,
    blocked.length ? `${blocked.length} waiting: ${waitBreakdown(blocked)}.` : undefined,
    sharesRepository && ready
      ? `${ready} ready kept for this worker: started and set aside, or given to it by you. The rest of its repository's Ready work is on the Shared line.`
      : undefined,
  ].filter(Boolean).join(" ");

  const next = open.find((task) => task.state === "ready" && task.id !== current.id);
  return { current, next, waiting: blocked.length, unreleased: counts.get("awaiting_release") ?? 0, summary, detail, openCount: open.length };
}

/** The work of a worker's repository that no worker holds. */
export type SharedWork = {
  /** Ready work the repository's workers share. */
  ready: number;
  /** Everything else with no worker: shared work that waits, and work Queen has not routed. */
  waiting: number;
  /** What `waiting` waits on, in the words the worker's own hover uses. */
  waitingDetail: string;
  /** The repository's folder name. */
  repository: string;
};

/**
 * The open work of `worker`'s repository that no worker holds.
 *
 * It is the repository's number, so each of its workers shows the same one,
 * asleep or not. Work a worker holds is in that worker's own summary instead:
 * the workers' own counts and this one add up to the repository's open work,
 * with no task counted twice and none on no worker at all. Counting the Ready
 * work alone left 25 blocked tasks that no worker showed. A worker of another
 * kind in the same folder shares none of it, so it is not shown any (ADR 0200).
 * Undefined when there is none.
 */
export function sharedWork(worker: Worker, tasks: readonly Task[]): SharedWork | undefined {
  if (worker.role === "queen") return undefined;
  const shared = worker.shared_repository;
  const unheld = tasks.filter((task) => isOpenTaskState(task.state) && !task.assigned_worker_id
    && (shared ? (task.shared?.repository ?? repositoryOf(task).key) === shared.repository : !task.shared && task.workspace === worker.workspace));
  if (unheld.length === 0) return undefined;
  const startable = (task: Task) => task.state === "ready" && Boolean(task.shared);
  const waiting = unheld.filter((task) => !startable(task));
  return {
    ready: unheld.length - waiting.length,
    waiting: waiting.length,
    waitingDetail: waitBreakdown(waiting),
    repository: shared?.label ?? repositoryOf(unheld[0]).label,
  };
}
