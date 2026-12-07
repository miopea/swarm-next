import { expect, test } from "vitest";

import type { JiraTaskLink, Task, Worker } from "../api";
import { buildTaskBoardView, withLanesInPlace, type TaskBoardQuery } from "./taskBoardModel";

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

const baseQuery: TaskBoardQuery = { text: "", filter: "all", source: "all", sort: "queue", project: "all", worker: "all" };

test("in queue order, completed work reads most recently closed first", () => {
  const older = { ...tasks[3], id: "older", title: "Closed earlier", position: 0, updated_at: 10 };
  const newer = { ...tasks[3], id: "newer", title: "Closed later", position: 9, updated_at: 20 };
  const view = buildTaskBoardView([older, newer], [], [worker], baseQuery);
  expect(view.completed.map((task) => task.id)).toEqual(["newer", "older"]);
  const byCreated = buildTaskBoardView([older, newer], [], [worker], { ...baseQuery, sort: "created" });
  expect(byCreated.completed.map((task) => task.id)).toEqual(["older", "newer"]);
});

test("search finds what its box promises: title, description, Jira key and project", () => {
  for (const text of ["repair", "cart fails", "wwd-42", "website development"]) {
    const view = buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, text });
    expect(view.open.map((task) => task.id), text).toEqual(["jira"]);
  }
});

test("separates completed work and retains the total open count while filtering", () => {
  const view = buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, filter: "attention" });
  expect(view.open.map((task) => task.id)).toEqual([]);
  expect(view.blocked.map((task) => task.id)).toEqual(["blocked"]);
  expect(view.completed.map((task) => task.id)).toEqual(["done"]);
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

test("searches Jira identity and combines project, worker, and assignment filters", () => {
  const view = buildTaskBoardView(tasks, [jiraLink], [worker], {
    ...baseQuery, text: "wwd-42", project: "WWD", worker: worker.id, filter: "assigned",
  });
  expect(view.open.map((task) => task.id)).toEqual(["jira"]);
  expect(view.jiraByTask.get("jira")?.project_name).toBe("Website Development");
});

test("sorts by product meaning while preserving queue position as the tie breaker", () => {
  // Blocked work has its own lane (ADR 0210), sorted the same way within it.
  const sorted = (sort: TaskBoardQuery["sort"]) => buildTaskBoardView([...tasks, { ...tasks[1], id: "review", state: "review", priority: "high", updated_at: 3 }], [jiraLink], [worker], { ...baseQuery, sort }).open.map((task) => task.id);
  expect(sorted("priority")).toEqual(["jira", "review", "local"]);
  expect(sorted("updated")).toEqual(["jira", "review", "local"]);
  expect(sorted("project")).toEqual(["local", "review", "jira"]);
});

test("separates Jira, email, and Swarm-created sources without losing Jira projects", () => {
  expect(buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, source: "jira", project: "WWD" }, new Set(["blocked"])).open.map((task) => task.id)).toEqual(["jira"]);
  expect(buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, source: "email" }, new Set(["blocked"])).blocked.map((task) => task.id)).toEqual(["blocked"]);
  expect(buildTaskBoardView(tasks, [jiraLink], [worker], { ...baseQuery, source: "local" }, new Set(["blocked"])).open.map((task) => task.id)).toEqual(["local"]);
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
    { text: "", filter: "all", source: "email", sort: "updated", project: "all", worker: "all" },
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
    { text: "", filter: "all", source: "all", sort: "updated", project: "all", worker: "all" },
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
  const byCreated = buildTaskBoardView(aged, [], [worker], { ...baseQuery, sort: "created" });
  expect(byCreated.open.map((task) => task.id)).toEqual(["oldest", "middle", "newest"]);

  // And it is a different answer from "recently updated", which is the whole
  // reason for adding it: the oldest task here was touched most recently.
  const byUpdated = buildTaskBoardView(aged, [], [worker], { ...baseQuery, sort: "updated" });
  expect(byUpdated.open.map((task) => task.id)).toEqual(["oldest", "newest", "middle"]);
  expect(byCreated.open.map((task) => task.id)).not.toEqual(byUpdated.open.map((task) => task.id));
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

  expect(view.open.map((task) => task.id)).not.toContain("dropped");
  expect(view.unverified.map((task) => task.id)).not.toContain("dropped");
  // Still visible: a state that only exists in the database is not a state.
  expect(view.completed.map((task) => task.id)).toContain("dropped");
});

test("abandoned work is excluded from the open count", () => {
  const before = buildTaskBoardView(tasks, [jiraLink], [worker], baseQuery).allOpenCount;
  const after = buildTaskBoardView([...tasks, abandoned], [jiraLink], [worker], baseQuery).allOpenCount;
  expect(after).toBe(before);
});

test("blocked work splits into a Blocked lane and a Scheduled lane, soonest back first (ADR 0210)", () => {
  const blocked = tasks[2];
  const wait = (kind: "task" | "outside" | "date", resume_at: number | null) => ({ kind, needs: "x", party: kind === "outside" ? "App Review" : null, resume_at, done_at: null, cleared: false });
  const onTask = { ...blocked, id: "on-task", lane: "blocked", wait: wait("task", null), position: 4 } as Task;
  const later = { ...blocked, id: "later", lane: "scheduled", wait: wait("date", 900), position: 5 } as Task;
  const sooner = { ...blocked, id: "sooner", lane: "scheduled", wait: wait("outside", 500), position: 6 } as Task;
  const held = { ...blocked, id: "held", lane: "scheduled", wait: null, blocked_until: 700, position: 7 } as Task;
  const all = [...tasks, onTask, later, sooner, held];
  const view = buildTaskBoardView(all, [jiraLink], [worker], baseQuery);
  expect(view.open.map((task) => task.id)).toEqual(["local", "jira"]);
  // A blocked task from a server that sent no lane is in Blocked, as before.
  expect(view.blocked.map((task) => task.id)).toEqual(["blocked", "on-task"]);
  expect(view.scheduled.map((task) => task.id)).toEqual(["sooner", "held", "later"]);
  expect(view.allCounts).toEqual({ open: 2, blocked: 2, scheduled: 3 });
  expect(view.allOpenCount).toBe(7);
  // Scheduled work needs nobody until it is back, so it is not attention.
  const attention = buildTaskBoardView(all, [jiraLink], [worker], { ...baseQuery, filter: "attention" });
  expect(attention.blocked.map((task) => task.id)).toEqual(["blocked", "on-task"]);
  expect(attention.scheduled).toEqual([]);
  expect(attention.allCounts.scheduled).toBe(3);
});

test("reordering Active work leaves blocked and scheduled work where it stood in the queue", () => {
  const queue = ["a", "blocked", "b", "scheduled", "c"];
  expect(withLanesInPlace(queue, ["c", "a", "b"])).toEqual(["c", "blocked", "a", "scheduled", "b"]);
  expect(withLanesInPlace(queue, ["a", "b", "c"])).toEqual(queue);
  const view = buildTaskBoardView([tasks[2], tasks[0], tasks[1]], [], [worker], baseQuery);
  expect(view.queueOrder).toEqual(["local", "jira", "blocked"]);
});
