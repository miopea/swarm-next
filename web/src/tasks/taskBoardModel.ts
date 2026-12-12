import type { JiraTaskLink, Task, TaskPriority, TaskState, Worker } from "../api";
import { isClosedTaskState, isOpenTaskState, prerequisiteOutstanding } from "../api/tasks";
import { noteGist } from "./noteGist";
import { emptyParts, partOf, type OpenPart } from "./openParts";
import { laneOf, returnsAt } from "./taskWait";

/**
 * The board's tabs (ADR 0211): one per open state, with blocked work split
 * into its three lanes (ADR 0210, ADR 0240).
 */
export type TaskTab = "draft" | "ready" | "active" | "blocked" | "scheduled" | "waiting" | "review" | "awaiting_release";
export const TASK_TABS: readonly { id: TaskTab; label: string }[] = [
  { id: "draft", label: "Draft" },
  { id: "ready", label: "Ready" },
  { id: "active", label: "Active" },
  { id: "blocked", label: "Blocked" },
  { id: "scheduled", label: "Scheduled" },
  { id: "waiting", label: "Waiting on" },
  { id: "review", label: "Review" },
  { id: "awaiting_release", label: "Awaiting release" },
];

export type TaskBoardSource = "all" | "jira" | "email" | "local";
export type TaskBoardSort =
  | "default"
  | "queue"
  | "newest"
  | "oldest"
  | "in_state"
  | "returns"
  | "updated"
  | "priority"
  | "worker"
  | "project";
export type TaskOrder = Exclude<TaskBoardSort, "default">;

/**
 * Each tab's own order, what "default" sorts by. Agreed with the operator: a
 * draft is read newest first, the queue in queue order, blocked work longest
 * waiting first, scheduled work soonest back first, and finished work oldest
 * first. Active work keeps the queue's order.
 */
export const TAB_ORDER: Record<TaskTab, TaskOrder> = {
  draft: "newest",
  ready: "queue",
  active: "queue",
  blocked: "in_state",
  scheduled: "returns",
  waiting: "returns",
  review: "oldest",
  awaiting_release: "oldest",
};

export type TaskBoardQuery = {
  tab: TaskTab;
  text: string;
  source: TaskBoardSource;
  sort: TaskBoardSort;
  /** A Jira project key, or "all". */
  project: string;
  /** A worker id, "unassigned", or "all". */
  worker: string;
  /** A repository key from `repositoryOf`, or "all". */
  repository: string;
  priority: TaskPriority | "all";
  /** Only work created in the last 24 hours. */
  recent: boolean;
  /** Only work Shared by a repository's workers (ADR 0198). */
  shared: boolean;
  /** Only work whose next move is the operator's. */
  waitingOnYou: boolean;
  /** Only one part of the open work, or "all". */
  part: OpenPart | "all";
};

export type TaskBoardView = {
  /** The open tab's tasks that match the view, in its order. */
  rows: Task[];
  /** The order `rows` is in, with "default" read as the tab's own. */
  order: TaskOrder;
  /** Each tab's tasks that match the view. */
  tabCounts: Record<TaskTab, number>;
  /** Each tab's tasks before the view's filters. */
  allTabCounts: Record<TaskTab, number>;
  /** What the other filters leave in each part, whichever part is chosen. */
  partCounts: Record<OpenPart, number>;
  /** The tab that holds most of a part, so choosing it never opens an empty list. */
  partTab: (part: OpenPart) => TaskTab | null;
  /** Every open task's id in queue order, for a reorder, which names them all. */
  queueOrder: string[];
  /**
   * Finished, with nothing showing it to be live.
   *
   * Held apart from `completed` rather than sorted within it. Completed is
   * where work goes to stop being looked at — 115 of 138 tasks on the reporting
   * Hive — so filing unverified work there put the one finished state that
   * still needs somebody's attention in the place least likely to get it.
   */
  unverified: Task[];
  completed: Task[];
  allOpenCount: number;
  jiraByTask: Map<string, JiraTaskLink>;
};

const DAY_SECONDS = 24 * 60 * 60;

/** The tab an open task is listed under, or null for finished work. */
export function tabOf(task: Task): TaskTab | null {
  if (task.state === "blocked") {
    const lane = laneOf(task);
    return lane === "scheduled" ? "scheduled" : lane === "waiting_on_others" ? "waiting" : "blocked";
  }
  if (!isOpenTaskState(task.state)) return null;
  return task.state as Exclude<TaskState, "blocked" | "completed" | "abandoned">;
}

/**
 * The repository a task is worked in, as the server read it from git's common
 * directory, so one repository's several folders are one (ADR 0198). A task
 * whose folder no worker works in falls back to the folder itself.
 */
export function repositoryOf(task: Task): { key: string; label: string } {
  if (task.repository) return { key: task.repository.repository, label: task.repository.label };
  const parts = task.workspace.split(/[\\/]/).filter(Boolean);
  return { key: task.workspace, label: parts.at(-1) ?? task.workspace };
}

/** The repositories open work is in, once each, by name. */
export function repositoryChoices(tasks: readonly Task[]): { key: string; label: string }[] {
  const byKey = new Map<string, string>();
  for (const task of tasks) {
    if (!isOpenTaskState(task.state)) continue;
    const { key, label } = repositoryOf(task);
    byKey.set(key, label);
  }
  return [...byKey].map(([key, label]) => ({ key, label })).sort((left, right) => left.label.localeCompare(right.label) || left.key.localeCompare(right.key));
}

/** When a task entered its state; its creation where the server did not say. */
export function enteredStateAt(task: Task): number {
  return task.state_entered_at ?? task.created_at;
}

const priorityOrder: Record<TaskPriority, number> = { urgent: 0, high: 1, normal: 2, low: 3 };

/**
 * Queue order: Ready work by the place the server gave it (ADR 0262), with
 * work that has none last; anything else by its own position.
 */
export function compareInQueue(left: Task, right: Task): number {
  const place = (task: Task) => (task.state === "ready" ? task.ready_order?.place ?? Number.MAX_SAFE_INTEGER : 0);
  return place(left) - place(right) || left.position - right.position;
}

/** The queue a task is handed out from: its shared repository's, else its worker's. */
export function queueOf(task: Task): string | null {
  return task.shared?.repository ?? task.assigned_worker_id;
}

/**
 * Whether `task` is work `worker`'s repository shares: no worker holds it, and
 * once it is Ready, Swarm hands it to the first of that repository's workers
 * to rest (ADR 0198). So each of them has it in view, asleep or not.
 */
export function sharedWith(task: Task, worker: Pick<Worker, "shared_repository"> | undefined): boolean {
  return Boolean(task.shared) && task.shared?.repository === worker?.shared_repository?.repository;
}

function ordinal(value: number): string {
  const teens = value % 100 >= 11 && value % 100 <= 13;
  return `${value}${teens ? "th" : ["th", "st", "nd", "rd"][value % 10] ?? "th"}`;
}

/**
 * A Ready task's place in its queue and why, for its row (ADR 0262). Null for
 * any other task. A worker's list holds two queues, its own and the one its
 * repository shares, so shared work names which it is in.
 */
export function readyOrderLine(task: Task): string | null {
  if (task.state !== "ready") return null;
  if (task.ready_order) return `${ordinal(task.ready_order.queue_place)} in ${task.shared ? "the shared" : "its"} queue · ${task.ready_order.reason}`;
  const waits = (task.prerequisites ?? []).filter(prerequisiteOutstanding).length;
  return waits === 0 ? null : `Cannot start yet · waits on ${waits} unfinished task${waits === 1 ? "" : "s"}`;
}

/** What a started task made way for, for its row (ADR 0270). Null for any other task. */
export function setAsideLine(task: Task): string | null {
  if (task.state !== "ready" || !task.set_aside) return null;
  const why = noteGist(task.set_aside.why);
  return why ? `Set aside: ${why}` : "Set aside after it started";
}

function taskComparator(
  order: TaskOrder,
  workerNames: Map<string, string>,
  jiraProjects: Map<string, string>,
): (left: Task, right: Task) => number {
    switch (order) {
    case "priority": return (left, right) => priorityOrder[left.priority] - priorityOrder[right.priority] || compareInQueue(left, right);
    case "newest": return (left, right) => right.created_at - left.created_at || compareInQueue(left, right);
    // updated_at moves whenever anything touches a task, including
    // automation, so it answers "what changed recently"; created_at answers
    // "what has been waiting longest", which surfaces neglect.
    case "oldest": return (left, right) => left.created_at - right.created_at || compareInQueue(left, right);
    case "in_state": return (left, right) => enteredStateAt(left) - enteredStateAt(right) || compareInQueue(left, right);
    case "returns": return (left, right) => (returnsAt(left) ?? Infinity) - (returnsAt(right) ?? Infinity) || compareInQueue(left, right);
    case "updated": return (left, right) => right.updated_at - left.updated_at || compareInQueue(left, right);
    case "worker": return (left, right) => (workerNames.get(left.assigned_worker_id ?? "") ?? "Unassigned").localeCompare(workerNames.get(right.assigned_worker_id ?? "") ?? "Unassigned") || compareInQueue(left, right);
    case "project": return (left, right) => (jiraProjects.get(left.id) ?? "Local work").localeCompare(jiraProjects.get(right.id) ?? "Local work") || compareInQueue(left, right);
    case "queue": return compareInQueue;
  }
}

/** The tab with the most tasks in `counts`, or null when every one is empty. */
function fullestTab(counts: Record<TaskTab, number>): TaskTab | null {
  return TASK_TABS.reduce<TaskTab | null>((best, { id }) => (counts[id] > (best ? counts[best] : 0) ? id : best), null);
}

function emptyCounts(): Record<TaskTab, number> {
  return { draft: 0, ready: 0, active: 0, blocked: 0, scheduled: 0, waiting: 0, review: 0, awaiting_release: 0 };
}

export function buildTaskBoardView(
  tasks: Task[],
  jiraTaskLinks: JiraTaskLink[],
  workers: Worker[],
  query: TaskBoardQuery,
  emailTaskIds: ReadonlySet<string> = new Set(),
  now: number = Date.now(),
): TaskBoardView {
  const allOpen = tasks.filter((task) => isOpenTaskState(task.state));
  const completed = tasks.filter((task) => isClosedTaskState(task.state));
  const jiraByTask = new Map(jiraTaskLinks.map((link) => [link.task_id, link]));
  const jiraProjects = new Map(jiraTaskLinks.map((link) => [link.task_id, link.project_name]));
  const workerNames = new Map(workers.map((worker) => [worker.id, worker.name]));
  const chosenWorker = workers.find((worker) => worker.id === query.worker);
  const normalizedText = query.text.trim().toLocaleLowerCase();
  const createdSince = Math.floor(now / 1000) - DAY_SECONDS;

  // One predicate for open and finished work alike. Filtering and sorting used
  // to apply to open work only, so choosing a source narrowed the top of the
  // board and left finished work below it untouched — the operator sorted by
  // email and watched the closed tasks ignore them.
  const matches = (task: Task) => {
    const jiraLink = jiraByTask.get(task.id);
    const source = jiraLink ? "jira" : emailTaskIds.has(task.id) ? "email" : "local";
    const matchesText = !normalizedText || [task.title, task.description, jiraLink?.issue_key, jiraLink?.project_name]
      .some((value) => value?.toLocaleLowerCase().includes(normalizedText));
    if (!matchesText) return false;
    if (query.source !== "all" && source !== query.source) return false;
    if (query.project !== "all" && jiraLink?.project_key !== query.project) return false;
    if (query.worker === "unassigned" && task.assigned_worker_id) return false;
    if (query.worker !== "all" && query.worker !== "unassigned" && task.assigned_worker_id !== query.worker && !sharedWith(task, chosenWorker)) return false;
    if (query.repository !== "all" && repositoryOf(task).key !== query.repository) return false;
    if (query.priority !== "all" && task.priority !== query.priority) return false;
    if (query.recent && task.created_at < createdSince) return false;
    return true;
  };
  // Who holds work and whose move it is describe work in progress, so they
  // say nothing about finished work and are not asked of it.
  const matchesOpen = (task: Task) => matches(task)
    && (!query.shared || Boolean(task.shared))
    && (!query.waitingOnYou || task.next_move_owner === "operator");

  const tabCounts = emptyCounts();
  const allTabCounts = emptyCounts();
  const partCounts = emptyParts();
  const tabsOfPart = new Map<OpenPart, Record<TaskTab, number>>();
  const rows: Task[] = [];
  for (const task of allOpen) {
    const tab = tabOf(task);
    if (!tab) continue;
    allTabCounts[tab] += 1;
    if (!matchesOpen(task)) continue;
    const part = partOf(task);
    if (part) {
      partCounts[part] += 1;
      const tabs = tabsOfPart.get(part) ?? emptyCounts();
      tabs[tab] += 1;
      tabsOfPart.set(part, tabs);
    }
    if (query.part !== "all" && part !== query.part) continue;
    tabCounts[tab] += 1;
    if (tab === query.tab) rows.push(task);
  }
  const order = query.sort === "default" ? TAB_ORDER[query.tab] : query.sort;
  rows.sort(taskComparator(order, workerNames, jiraProjects));

  const closed = completed.filter(matches);
  // Queue order is a place in the queue, and finished work has left it. In
  // that order, or the tab's own, the closed list reads most recently closed
  // first, as the server sends it; every other sort applies to both lists.
  closed.sort(order === "queue" || query.sort === "default"
    ? (left, right) => right.updated_at - left.updated_at
    : taskComparator(order, workerNames, jiraProjects));
  // Evidence, not deployment. A task closed on a no-deployment claim Queen
  // approved is properly finished — somebody looked and agreed there was
  // nothing to ship — and keying this off deployment_recorded alone called 30
  // of the 68 rows it touched unverified when they were not.
  //
  // And a Jira issue mirrored in, that no Swarm worker ever acted on, is not
  // Swarm work awaiting evidence at all: the completion record exists, in the
  // system that owns the work. Twelve of these sat in the section asking
  // somebody to chase evidence nobody owed.
  //
  // The condition is worker involvement AND Jira ownership, never the Jira link
  // alone. Work a Swarm worker really did against a Jira issue and never
  // deployed is a genuine gap and stays visible — that case has never occurred
  // on this Hive, which is precisely why it is written down rather than left to
  // the shape of today's data.
  const ownedElsewhere = (task: Task) => Boolean(jiraByTask.get(task.id)) && !task.worked_here;
  // Recorded-unverifiable leaves this queue because nothing is coming for it:
  // the operator has said nobody can now establish where it went. It does NOT
  // move to the verified side either -- completed still renders it as
  // unverifiable, so the board never claims somebody checked.
  // ABANDONED WORK OWES NOTHING, so it never joins this queue. It carries no
  // evidence for the same reason it was abandoned -- nothing shipped and
  // nothing is coming -- and without this line every abandoned task would
  // appear here asking somebody to chase evidence that cannot exist. That is
  // the clicking this state was added to delete, reintroduced one layer up.
  const unverified = closed.filter(
    (task) =>
      task.state !== "abandoned" &&
      !task.closed_on_evidence &&
      !task.closed_unverifiable &&
      !ownedElsewhere(task),
  );
  return {
    rows,
    order,
    tabCounts,
    allTabCounts,
    partCounts,
    partTab: (part) => fullestTab(tabsOfPart.get(part) ?? emptyCounts()),
    queueOrder: [...allOpen].sort((left, right) => left.position - right.position).map((task) => task.id),
    unverified,
    // ABANDONED WORK BELONGS HERE, and the alternative was invisibility. It
    // is excluded from `unverified` because it owes no evidence, so unless
    // it is admitted here it lands in neither list and disappears from the
    // board -- closed in the database and nowhere on the screen.
    completed: closed.filter(
      (task) =>
        task.state === "abandoned" ||
        task.closed_on_evidence ||
        task.closed_unverifiable ||
        ownedElsewhere(task),
    ),
    allOpenCount: allOpen.length,
    jiraByTask,
  };
}

/**
 * The whole queue, with `reordered` in the places its tasks held, so a move
 * within one tab leaves every other task where it stood in the queue. The
 * server takes only a complete order.
 */
export function withOthersInPlace(queueOrder: readonly string[], reordered: readonly string[]): string[] {
  const moved = new Set(reordered);
  const next = [...reordered];
  return queueOrder.map((id) => (moved.has(id) ? next.shift() ?? id : id));
}
