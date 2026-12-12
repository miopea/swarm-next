import { expect, test } from "vitest";

import type { JiraTaskLink, Task, Worker } from "../api";
import { TASK_TABS, buildTaskBoardView, repositoryChoices, repositoryOf, tabOf, withOthersInPlace, type TaskBoardQuery, type TaskTab } from "./taskBoardModel";

const worker: Worker = {
  id: "worker-a", hive_id: "hive", name: "Daisy", role: "worker", provider: "claude_code",
  workspace: "/projects/a", autostart: false, board_read: false, system_access: "none", position: 0, active_session_id: null,
  created_at: 1, updated_at: 1, running: false, attention_state: "sleeping",
};

const tasks: Task[] = [
  { id: "local", hive_id: "hive", title: "Local notes", workspace: "/projects/a", state: "draft", description: "", operator_instruction: "", priority: "low", assigned_worker_id: null, assigned_session_id: null, position: 0, created_at: 1, updated_at: 2 },
  { id: "jira", hive_id: "hive", title: "Repair checkout", workspace: "/projects/a", state: "ready", description: "Cart fails", operator_instruction: "", priority: "urgent", assigned_worker_id: worker.id, assigned_session_id: null, position: 1, created_at: 1, updated_at: 4 },
  { id: "blocked", hive_id: "hive", title: "Await credentials", workspace: "/projects/a", state: "blocked", description: "", operator_instruction: "", priority: "normal", assigned_worker_id: worker.id, assigned_session_id: null, position: 2, created_at: 1, updated_at: 3 },
  { id: "done", hive_id: "hive", title: "Already shipped", workspace: "/projects/a", state: "completed", closed_on_evidence: true, description: "", operator_instruction: "", priority: "high", assigned_worker_id: worker.id, assigned_session_id: null, position: 3, created_at: 1, updated_at: 5 },
];

const jiraLink: JiraTaskLink = {
  issue_id: "1", issue_key: "WWD-42", issue_url: "https://jira.example/browse/WWD-42", binding_id: "binding",
  project_key: "WWD", project_name: "Website Development", task_id: "jira", jira_status_id: "1", jira_status_name: "To Do",
  jira_assignee_account_id: "me", jira_assignee_name: "Operator", remote_updated_at: "2026-08-13T12:00:00Z", last_synced_at: 1, outbound_state: null,
};

const baseQuery: TaskBoardQuery = {
  tab: "ready", text: "", source: "all", sort: "queue", project: "all", worker: "all",
  repository: "all", priority: "all", recent: false, shared: false, waitingOnYou: false, part: "all",
};

const ids = (list: readonly Task[]) => list.map((task) => task.id);

test("in queue order, completed work reads most recently closed first", () => {
  const older = { ...tasks[3], id: "older", title: "Closed earlier", position: 0, updated_at: 10 };
  const newer = { ...tasks[3], id: "newer", title: "Closed later", position: 9, updated_at: 20 };
  const view = buildTaskBoardView([older, newer], [], [worker], baseQuery);
  expect(ids(view.completed)).toEqual(["newer", "older"]);
  // And in each tab's own order, which means nothing to finished work.
  expect(ids(buildTaskBoardView([older, newer], [], [worker], { ...baseQuery, sort: "default" }).completed)).toEqual(["newer", "older"]);
  const byCreated = buildTaskBoardView([older, newer], [], [worker], { ...baseQuery, sort: "oldest" });
  expect(ids(byCreated.completed)).toEqual(["older", "newer"]);
});

test("search finds what its box promises: title, description, Jira key and project", () => {
  for (const text of ["repair", "cart fails", "wwd-42", "website development"]) {
    const view = buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, text });
    expect(ids(view.rows), text).toEqual(["jira"]);
  }
});

test("separates completed work and retains the total open count while filtering", () => {
  const onYou = tasks.map((task) => (task.id === "blocked" ? { ...task, next_move_owner: "operator" } as Task : task));
  const view = buildTaskBoardView(onYou, [jiraLink], [worker], { ...baseQuery, waitingOnYou: true });
  expect(ids(view.rows)).toEqual([]);
  expect(view.tabCounts).toEqual({ draft: 0, ready: 0, active: 0, blocked: 1, scheduled: 0, waiting: 0, review: 0, awaiting_release: 0 });
  expect(view.allTabCounts).toEqual({ draft: 1, ready: 1, active: 0, blocked: 1, scheduled: 0, waiting: 0, review: 0, awaiting_release: 0 });
  // Whose move it is says nothing about finished work, so it stays listed.
  expect(ids(view.completed)).toEqual(["done"]);
  expect(view.allOpenCount).toBe(3);
});

test("work recorded unverifiable leaves the waiting queue without ever counting as verified", () => {
  // The operator ruled for this control because the panel asked for evidence
  // and offered no way to give any. It has to take a row OUT of the queue —
  // nothing is coming for it — while never joining the side of the board that
  // means somebody checked.
  const base = tasks[0];
  const waiting = { ...base, id: "waiting", state: "completed", closed_on_evidence: false } as Task;
  const unverifiable = {
    ...base,
    id: "unverifiable",
    state: "completed",
    closed_on_evidence: false,
    closed_unverifiable: true,
  } as Task;

  const view = buildTaskBoardView([waiting, unverifiable], [], [], baseQuery);

  expect(view.unverified.map((task) => task.id)).toEqual(["waiting"]);
  expect(view.completed.map((task) => task.id)).toEqual(["unverifiable"]);
  // The row that left is still not evidence. Anything reading closed_on_evidence
  // to mean "somebody checked" must keep getting false for it.
  expect(view.completed[0].closed_on_evidence).toBe(false);
});

test("finished work with no evidence is held apart from completed work", () => {
  // Completed is where work goes to stop being looked at. Filing unverified
  // work there put the one closed state that still needs somebody in the place
  // least likely to get it.
  const base = tasks[0];
  const shipped = { ...base, id: "shipped", state: "completed", closed_on_evidence: true } as Task;
  const exempted = { ...base, id: "exempted", state: "completed", deployment_recorded: false, closed_on_evidence: true } as Task;
  const waiting = { ...base, id: "waiting", state: "completed", closed_on_evidence: false } as Task;

  const view = buildTaskBoardView([shipped, exempted, waiting], [], [], baseQuery);

  expect(view.unverified.map((task) => task.id)).toEqual(["waiting"]);
  // An approved nothing-to-deploy claim closes a task as surely as a deployment
  // does, so it belongs with completed work and not beside it.
  expect(view.completed.map((task) => task.id).sort()).toEqual(["exempted", "shipped"]);
  // And the count of completed work does not quietly carry the unverified row.
  expect(view.completed).toHaveLength(2);
});

test("a Jira issue nobody here worked on is not Swarm work awaiting evidence", () => {
  // Twelve of these sat in the section asking somebody to chase evidence nobody
  // owed. They were imported from Jira, completed in Jira, and no Swarm worker
  // ever acted on them — the completion record exists, in the system that owns
  // the work.
  const base = tasks[0];
  const mirrored = { ...base, id: "mirrored", state: "completed", closed_on_evidence: false, worked_here: false } as Task;
  const link = { ...jiraLink, task_id: "mirrored" };

  const view = buildTaskBoardView([mirrored], [link], [], baseQuery);

  expect(view.unverified).toHaveLength(0);
  expect(view.completed.map((task) => task.id)).toEqual(["mirrored"]);
});

test("work a Swarm worker really did against a Jira issue still needs evidence", () => {
  // The boundary that matters most, and it protects a case that has never
  // occurred on this Hive — zero Jira-linked tasks have any worker activity, in
  // any state. Making the Jira link alone sufficient would turn a correct fix
  // into a blind spot, and no live row would reveal it.
  const base = tasks[0];
  const worked = { ...base, id: "worked", state: "completed", closed_on_evidence: false, worked_here: true } as Task;
  const link = { ...jiraLink, task_id: "worked" };

  const view = buildTaskBoardView([worked], [link], [], baseQuery);

  expect(view.unverified.map((task) => task.id)).toEqual(["worked"]);
  expect(view.completed).toHaveLength(0);
});

test("a local task nobody worked on is still Swarm's to account for", () => {
  // Worker involvement is not sufficient on its own either. Without a Jira
  // link there is no other system holding the record, so the row stays.
  const base = tasks[0];
  const local = { ...base, id: "local", state: "completed", closed_on_evidence: false, worked_here: false } as Task;

  const view = buildTaskBoardView([local], [], [], baseQuery);

  expect(view.unverified.map((task) => task.id)).toEqual(["local"]);
});

test("searches Jira identity and combines project, worker, repository and priority filters", () => {
  const view = buildTaskBoardView(tasks, [jiraLink], [worker], {
    ...baseQuery, text: "wwd-42", project: "WWD", worker: worker.id, repository: "/projects/a", priority: "urgent",
  });
  expect(ids(view.rows)).toEqual(["jira"]);
  for (const narrower of [{ worker: "unassigned" }, { repository: "/projects/b" }, { priority: "high" as const }]) {
    expect(ids(buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, ...narrower }).rows), JSON.stringify(narrower)).toEqual([]);
  }
  expect(view.jiraByTask.get("jira")?.project_name).toBe("Website Development");
});

test("sorts by product meaning while preserving queue position as the tie breaker", () => {
  const ready = [{ ...tasks[0], state: "ready" } as Task, tasks[1], { ...tasks[1], id: "review", priority: "high", updated_at: 3, position: 5 } as Task];
  const sorted = (sort: TaskBoardQuery["sort"]) => ids(buildTaskBoardView(ready, [jiraLink], [worker], { ...baseQuery, sort }).rows);
  expect(sorted("priority")).toEqual(["jira", "review", "local"]);
  expect(sorted("updated")).toEqual(["jira", "review", "local"]);
  expect(sorted("project")).toEqual(["local", "review", "jira"]);
});

test("separates Jira, email, and Swarm-created sources without losing Jira projects", () => {
  const rows = (query: Partial<TaskBoardQuery>) => ids(buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, ...query }, new Set(["blocked"])).rows);
  expect(rows({ source: "jira", project: "WWD" })).toEqual(["jira"]);
  expect(rows({ source: "email", tab: "blocked" })).toEqual(["blocked"]);
  expect(rows({ source: "email" })).toEqual([]);
  expect(rows({ source: "local", tab: "draft" })).toEqual(["local"]);
});

test("filters and sorts finished work the same way as work in progress", () => {
  // "When I sort by source email it only sorts the active tasks, not the closed
  // tasks. It should do both." The query applied to open work only, so choosing
  // a source narrowed the top of the board and left everything below it alone.
  const base = tasks[0];
  const open = { ...base, id: "open-email", title: "Bravo", state: "active" } as Task;
  const closedEmail = { ...base, id: "closed-email", title: "Alpha", state: "completed", closed_on_evidence: true } as Task;
  const closedLocal = { ...base, id: "closed-local", title: "Zulu", state: "completed", closed_on_evidence: true } as Task;

  const view = buildTaskBoardView(
    [open, closedLocal, closedEmail],
    [],
    [],
    { ...baseQuery, source: "email", sort: "updated" },
    new Set(["open-email", "closed-email"]),
  );

  // The source filter reaches finished work.
  expect(view.completed.map((entry) => entry.id)).toEqual(["closed-email"]);
  // And so does the sort: this list is ordered, not merely passed through.
  const newest = { ...closedLocal, id: "closed-new", title: "Newest", updated_at: 900 } as Task;
  const oldest = { ...closedEmail, id: "closed-old", title: "Oldest", updated_at: 100 } as Task;
  const ordered = buildTaskBoardView(
    [open, oldest, newest],
    [],
    [],
    { ...baseQuery, sort: "updated" },
    new Set(),
  );
  expect(ordered.completed.map((entry) => entry.title)).toEqual(["Newest", "Oldest"]);
});

test("orders by when work was created, oldest first, so neglect surfaces", () => {
  // updated_at moves whenever anything touches a task, including automation, so
  // it answers "what changed recently". The question that finds a five-day-old
  // draft nobody has picked up is "what has been waiting longest", and
  // newest-first would bury exactly those.
  const aged: Task[] = [
    { ...tasks[0], id: "newest", created_at: 900, updated_at: 900, position: 0 },
    { ...tasks[0], id: "oldest", created_at: 100, updated_at: 999, position: 1 },
    { ...tasks[0], id: "middle", created_at: 500, updated_at: 500, position: 2 },
  ];
  const byCreated = buildTaskBoardView(aged, [], [worker], { ...baseQuery, tab: "draft", sort: "oldest" });
  expect(ids(byCreated.rows)).toEqual(["oldest", "middle", "newest"]);

  // And it is a different answer from "recently updated", which is the whole
  // reason for adding it: the oldest task here was touched most recently.
  const byUpdated = buildTaskBoardView(aged, [], [worker], { ...baseQuery, tab: "draft", sort: "updated" });
  expect(ids(byUpdated.rows)).toEqual(["oldest", "newest", "middle"]);
  expect(ids(byCreated.rows)).not.toEqual(ids(byUpdated.rows));
});

/**
 * Abandoned work is closed, and it owes nothing.
 *
 * Two separate ways this could go wrong, so both are asserted. `allOpenCount`
 * decided openness with `state !== "completed"`, which would have counted
 * abandoned work as open forever. And the unverified queue selects closed work
 * carrying no evidence -- which abandoned work never carries, by definition --
 * so without excluding it every abandoned task would sit there asking somebody
 * to chase evidence that cannot exist. That is the clicking this state was
 * added to delete, reappearing one layer up.
 */
const abandoned: Task = {
  id: "dropped", hive_id: "hive", title: "Superseded by the rewrite", workspace: "/projects/a",
  state: "abandoned", description: "", operator_instruction: "", priority: "normal",
  assigned_worker_id: worker.id, assigned_session_id: null, position: 4, created_at: 1, updated_at: 6,
};

test("abandoned work is not open, and never asks for evidence", () => {
  const view = buildTaskBoardView([...tasks, abandoned], [jiraLink], [worker], baseQuery);

  expect(Object.values(view.allTabCounts).reduce((sum, count) => sum + count, 0)).toBe(3);
  expect(view.queueOrder).not.toContain("dropped");
  expect(view.unverified.map((task) => task.id)).not.toContain("dropped");
  // Still visible: a state that only exists in the database is not a state.
  expect(view.completed.map((task) => task.id)).toContain("dropped");
});

test("abandoned work is excluded from the open count", () => {
  const before = buildTaskBoardView(tasks, [jiraLink], [worker], baseQuery).allOpenCount;
  const after = buildTaskBoardView([...tasks, abandoned], [jiraLink], [worker], baseQuery).allOpenCount;
  expect(after).toBe(before);
});

test("blocked work splits into Blocked, Scheduled and Waiting on, soonest back first (ADR 0210, ADR 0240)", () => {
  const blocked = tasks[2];
  const wait = (kind: "task" | "outside" | "date" | "queen", resume_at: number | null) => ({ kind, needs: "x", party: kind === "outside" ? "App Review" : null, resume_at, done_at: null, cleared: false });
  const onTask = { ...blocked, id: "on-task", lane: "blocked", wait: wait("task", null), position: 4, state_entered_at: 50 } as Task;
  const later = { ...blocked, id: "later", lane: "scheduled", wait: wait("date", 900), position: 5 } as Task;
  const sooner = { ...blocked, id: "sooner", lane: "scheduled", wait: wait("date", 500), position: 6 } as Task;
  const held = { ...blocked, id: "held", lane: "scheduled", wait: null, blocked_until: 700, position: 7 } as Task;
  const store = { ...blocked, id: "store", lane: "waiting_on_others", wait: wait("outside", 800), position: 8 } as Task;
  // A wait on a task that waits on a party off the board is Blocked by it.
  const chained = { ...blocked, id: "chained", lane: "blocked", wait: wait("task", null), lane_through: { task_id: "store", title: "Store review", returns_at: 600 }, position: 9, state_entered_at: 70 } as Task;
  // A wait on Queen is Waiting on, with no date, after those that have one.
  const onQueen = { ...blocked, id: "on-queen", lane: "waiting_on_others", wait: wait("queen", null), position: 10 } as Task;
  const all = [...tasks, onTask, later, sooner, held, store, chained, onQueen];
  const view = (tab: TaskTab) => buildTaskBoardView(all, [jiraLink], [worker], { ...baseQuery, tab, sort: "default" });
  // A blocked task from a server that sent no lane is in Blocked, as before.
  expect(ids(view("blocked").rows)).toEqual(["blocked", "on-task", "chained"]);
  expect(ids(view("scheduled").rows)).toEqual(["sooner", "held", "later"]);
  expect(ids(view("waiting").rows)).toEqual(["store", "on-queen"]);
  expect(view("blocked").allTabCounts).toEqual({ draft: 1, ready: 1, active: 0, blocked: 3, scheduled: 3, waiting: 2, review: 0, awaiting_release: 0 });
  expect(view("blocked").allOpenCount).toBe(10);
  expect(all.map(tabOf)).toEqual(["draft", "ready", "blocked", null, "blocked", "scheduled", "scheduled", "scheduled", "waiting", "blocked", "waiting"]);
  expect(TASK_TABS.find((tab) => tab.id === "waiting")?.label).toBe("Waiting on");
});

test("a part of the open work narrows every tab, and opens the one that holds most of it", () => {
  const review = { ...tasks[1], id: "review", state: "review", position: 4 } as Task;
  const parked = ["parked-1", "parked-2"].map((id, index) => ({ ...tasks[1], id, state: "awaiting_release", position: 5 + index }) as Task);
  const all = [...tasks, review, ...parked];
  const everything = buildTaskBoardView(all, [jiraLink], [worker], baseQuery);
  expect(everything.partCounts).toEqual({ can_start: 1, in_progress: 0, waiting: 1, check_later: 0, built: 3, draft: 1 });
  expect(Object.values(everything.partCounts).reduce((sum, count) => sum + count, 0)).toBe(everything.allOpenCount);
  expect(everything.partTab("built")).toBe("awaiting_release");
  expect(everything.partTab("can_start")).toBe("ready");
  expect(everything.partTab("in_progress")).toBeNull();

  const built = buildTaskBoardView(all, [jiraLink], [worker], { ...baseQuery, tab: "awaiting_release", part: "built" });
  expect(ids(built.rows)).toEqual(["parked-1", "parked-2"]);
  expect(built.tabCounts).toEqual({ draft: 0, ready: 0, active: 0, blocked: 0, scheduled: 0, waiting: 0, review: 1, awaiting_release: 2 });
  // The line still says how much each part holds, or choosing one would empty the rest.
  expect(built.partCounts).toEqual(everything.partCounts);
  // The other filters do narrow it: one worker's work is not the board's.
  expect(buildTaskBoardView(all, [jiraLink], [worker], { ...baseQuery, worker: "unassigned" }).partCounts).toEqual({ can_start: 0, in_progress: 0, waiting: 0, check_later: 0, built: 0, draft: 1 });
});

test("reordering one tab leaves every other task where it stood in the queue", () => {
  const queue = ["a", "blocked", "b", "scheduled", "c"];
  expect(withOthersInPlace(queue, ["c", "a", "b"])).toEqual(["c", "blocked", "a", "scheduled", "b"]);
  expect(withOthersInPlace(queue, ["a", "b", "c"])).toEqual(queue);
  const view = buildTaskBoardView([tasks[2], tasks[0], tasks[1]], [], [worker], baseQuery);
  expect(view.queueOrder).toEqual(["local", "jira", "blocked"]);
});

/**
 * Each tab's own order (ADR 0211), agreed with the operator. The fixture gives
 * every order a different answer: queue position, creation, time in the state
 * and the time a task comes back all disagree, so a tab sorted the wrong way
 * fails here rather than looking plausible.
 */
const ordered = (state: Task["state"], extra: Partial<Task> = {}) => [
  // position, created, entered its state, comes back
  { ...tasks[0], ...extra, state, id: "first-in-queue", position: 0, created_at: 200, state_entered_at: 300, blocked_until: 3_000 },
  { ...tasks[0], ...extra, state, id: "newest", position: 1, created_at: 300, state_entered_at: 100, blocked_until: 2_000 },
  { ...tasks[0], ...extra, state, id: "oldest", position: 2, created_at: 100, state_entered_at: 200, blocked_until: 1_000 },
] as Task[];

const defaultOrder = (tab: TaskTab, list: Task[]) => ids(buildTaskBoardView(list, [], [worker], { ...baseQuery, tab, sort: "default" }).rows);

test("Draft lists the newest draft first", () => {
  expect(defaultOrder("draft", ordered("draft"))).toEqual(["newest", "first-in-queue", "oldest"]);
});

test("Ready lists work in queue order, the order workers take it", () => {
  expect(defaultOrder("ready", ordered("ready"))).toEqual(["first-in-queue", "newest", "oldest"]);
});

test("Active keeps queue order", () => {
  expect(defaultOrder("active", ordered("active"))).toEqual(["first-in-queue", "newest", "oldest"]);
});

test("Blocked lists the work waiting longest first", () => {
  // Waiting longest is time in the state, not age: "newest" was created last
  // and has been blocked longest.
  expect(defaultOrder("blocked", ordered("blocked", { lane: "blocked" }))).toEqual(["newest", "oldest", "first-in-queue"]);
});

test("Scheduled lists what comes back soonest first", () => {
  expect(defaultOrder("scheduled", ordered("blocked", { lane: "scheduled" }))).toEqual(["oldest", "newest", "first-in-queue"]);
});

test("Review lists the oldest work first", () => {
  expect(defaultOrder("review", ordered("review"))).toEqual(["oldest", "first-in-queue", "newest"]);
});

test("Awaiting release lists the oldest work first", () => {
  expect(defaultOrder("awaiting_release", ordered("awaiting_release"))).toEqual(["oldest", "first-in-queue", "newest"]);
});

test("a chosen order applies to whichever tab is open", () => {
  const list = ordered("review");
  const rows = (sort: TaskBoardQuery["sort"]) => ids(buildTaskBoardView(list, [], [worker], { ...baseQuery, tab: "review", sort }).rows);
  expect(rows("queue")).toEqual(["first-in-queue", "newest", "oldest"]);
  expect(rows("newest")).toEqual(["newest", "first-in-queue", "oldest"]);
  expect(rows("in_state")).toEqual(["newest", "oldest", "first-in-queue"]);
  expect(buildTaskBoardView(list, [], [worker], { ...baseQuery, tab: "review", sort: "default" }).order).toBe("oldest");
});

test("a task with no state-entered time reads as in its state since it was made", () => {
  const list = ordered("blocked", { lane: "blocked" }).map((task) => (task.id === "first-in-queue" ? { ...task, state_entered_at: undefined, created_at: 50 } : task));
  expect(defaultOrder("blocked", list)).toEqual(["first-in-queue", "newest", "oldest"]);
});

test("there is a tab for every open state and none for finished work", () => {
  expect(TASK_TABS.map((tab) => tab.id)).toEqual(["draft", "ready", "active", "blocked", "scheduled", "waiting", "review", "awaiting_release"]);
  expect(tabOf({ ...tasks[0], state: "completed" } as Task)).toBeNull();
  expect(tabOf({ ...tasks[0], state: "abandoned" } as Task)).toBeNull();
});

test("one repository's worktrees are one repository", () => {
  const home = { repository: "/projects/app/.git", label: "app" };
  const main = { ...tasks[1], id: "main", workspace: "/projects/app", repository: home } as Task;
  const tree = { ...tasks[1], id: "tree", workspace: "/projects/app-2", repository: home, position: 2 } as Task;
  const stray = { ...tasks[1], id: "stray", workspace: "/projects/other/", position: 3 } as Task;
  expect(repositoryOf(tree)).toEqual({ key: "/projects/app/.git", label: "app" });
  // A folder no worker works in is its own repository, named by its folder.
  expect(repositoryOf(stray)).toEqual({ key: "/projects/other/", label: "other" });
  const done = { ...main, id: "done", state: "completed", repository: { repository: "/projects/gone/.git", label: "gone" } } as Task;
  expect(repositoryChoices([stray, tree, main, done])).toEqual([{ key: "/projects/app/.git", label: "app" }, { key: "/projects/other/", label: "other" }]);
  const view = buildTaskBoardView([main, tree, stray], [], [worker], { ...baseQuery, repository: "/projects/app/.git" });
  expect(ids(view.rows)).toEqual(["main", "tree"]);
});

test("the last day's work is what was created in the last 24 hours", () => {
  const now = 1_000_000_000_000;
  const seconds = now / 1000;
  const fresh = { ...tasks[1], id: "fresh", created_at: seconds - 60 } as Task;
  const edge = { ...tasks[1], id: "edge", created_at: seconds - 24 * 3600, position: 2 } as Task;
  const stale = { ...tasks[1], id: "stale", created_at: seconds - 24 * 3600 - 1, updated_at: seconds, position: 3 } as Task;
  const view = buildTaskBoardView([fresh, edge, stale], [], [worker], { ...baseQuery, recent: true }, new Set(), now);
  // Created, not touched: the stale task was updated a moment ago.
  expect(ids(view.rows)).toEqual(["fresh", "edge"]);
  expect(view.tabCounts.ready).toBe(2);
  expect(view.allTabCounts.ready).toBe(3);
});

test("Shared and waiting on you narrow open work only", () => {
  const shared = { ...tasks[1], id: "shared", shared: { repository: "/projects/a/.git", label: "a", workers: [] } } as Task;
  const mine = { ...tasks[1], id: "mine", next_move_owner: "operator", position: 2 } as Task;
  const closed = { ...tasks[3], id: "closed" } as Task;
  const list = [shared, mine, tasks[1], closed];
  const sharedView = buildTaskBoardView(list, [], [worker], { ...baseQuery, shared: true });
  expect(ids(sharedView.rows)).toEqual(["shared"]);
  expect(ids(sharedView.completed)).toEqual(["closed"]);
  const yours = buildTaskBoardView(list, [], [worker], { ...baseQuery, waitingOnYou: true });
  expect(ids(yours.rows)).toEqual(["mine"]);
  expect(ids(yours.completed)).toEqual(["closed"]);
});

test("a worker's Ready list has the work its repository shares, ranked with its own", () => {
  const shop = { repository: "/projects/shop/.git", label: "shop" };
  const sharer: Worker = { ...worker, shared_repository: shop };
  const second: Worker = { ...sharer, id: "worker-b", name: "Clover" };
  const elsewhere: Worker = { ...worker, id: "worker-c", name: "Fern" };
  const ready = (id: string, place: number, patch: Partial<Task>): Task => ({
    ...tasks[1], id, position: 9 - place, assigned_worker_id: null,
    ready_order: { place, queue_place: place, tier: "normal", frees: 0, placed_by: null, reason: "normal priority" }, ...patch,
  });
  const mark = { ...shop, workers: [{ id: worker.id, name: "Daisy" }, { id: "worker-b", name: "Clover" }] };
  const board = [
    ready("shared-third", 3, { shared: mark }),
    ready("own-second", 2, { assigned_worker_id: worker.id }),
    ready("shared-first", 1, { shared: mark }),
    ready("others", 4, { assigned_worker_id: "worker-b" }),
    ready("another-repository", 5, { shared: { ...mark, repository: "/projects/barn/.git" } }),
    ready("shared-blocked", 6, { shared: mark, state: "blocked" }),
  ];
  const list = (id: string) => ids(buildTaskBoardView(board, [], [sharer, second, elsewhere], { ...baseQuery, sort: "default", worker: id }).rows);
  expect(list(sharer.id)).toEqual(["shared-first", "own-second", "shared-third"]);
  expect(list("worker-b")).toEqual(["shared-first", "shared-third", "others"]);
  // A worker that shares nothing has its own work alone.
  expect(list("worker-c")).toEqual([]);
  // The operator, 2026-12-04: "Ready and blocked should be seen across the work trees".
  expect(ids(buildTaskBoardView(board, [], [sharer, second], { ...baseQuery, worker: sharer.id, tab: "blocked" }).rows)).toEqual(["shared-blocked"]);
});
