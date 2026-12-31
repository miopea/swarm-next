import { expect, test } from "vitest";

import type { Task, Worker } from "../api";
import { sharedWork, workerWork } from "./workerWork";

function task(id: string, state: Task["state"], position: number): Task {
  return {
    id, hive_id: "hive", title: `${state} ${id}`, description: "", operator_instruction: "", priority: "normal", workspace: "/repo",
    state, assigned_worker_id: "worker", assigned_session_id: null, position, created_at: position, updated_at: position,
  };
}

test("summarizes unfinished work in operational order", () => {
  const result = workerWork([
    task("draft", "draft", 1),
    task("ready-two", "ready", 2),
    task("done", "completed", 0),
    task("review", "review", 3),
    task("ready-one", "ready", 1),
    task("active", "active", 4),
  ]);

  expect(result.current?.id).toBe("active");
  expect(result.summary).toBe("1 active · 1 review · 2 ready · 1 draft");
});

test("omits a work summary when the worker has no unfinished work", () => {
  const work = workerWork([task("done", "completed", 0)]);

  expect(work.summary).toBeUndefined();
  expect(work.current).toBeUndefined();
});

test("counts every open task the worker owns so none stay invisible", () => {
  const work = workerWork([
    task("active", "active", 1),
    task("ready", "ready", 2),
    task("draft", "draft", 3),
    task("done", "completed", 4),
  ]);

  expect(work.current?.id).toBe("active");
  expect(work.openCount).toBe(3);
});

test("reports no open work rather than an absent count", () => {
  expect(workerWork([task("done", "completed", 1)]).openCount).toBe(0);
});

/**
 * The operator, looking at the Swarm Next worker: "why is that one showing as
 * the active task?" It had one blocked task and fifteen ready ones, and none
 * active — and the blocked one was displayed as its current work.
 *
 * Blocked means the worker is waiting on somebody else. It cannot be what the
 * worker is on while there is anything it could actually pick up.
 */
test("a blocked task is not what the worker is on while ready work exists", () => {
  const work = workerWork([
    task("blocked", "blocked", 1),
    task("ready-one", "ready", 2),
    task("ready-two", "ready", 3),
  ]);

  expect(work.current?.id).toBe("ready-one");
  // The summary still reads as a progression, which is a different question.
  expect(work.summary).toBe("1 waiting · 2 ready");
});

/** Same reasoning: work in review is finished and waiting on Queen. */
test("work awaiting review does not outrank work the worker could start", () => {
  const work = workerWork([
    task("review", "review", 1),
    task("ready", "ready", 2),
  ]);

  expect(work.current?.id).toBe("ready");
});

/** Anything genuinely running still wins. */
test("an active task is what the worker is on, whatever else is open", () => {
  const work = workerWork([
    task("review", "review", 1),
    task("blocked", "blocked", 2),
    task("ready", "ready", 3),
    task("active", "active", 4),
  ]);

  expect(work.current?.id).toBe("active");
});

/** With nothing startable, the waiting work is still worth naming. */
test("falls back to blocked work when there is nothing else open", () => {
  const work = workerWork([task("blocked", "blocked", 1)]);

  expect(work.current?.id).toBe("blocked");
});

// THE OPERATOR'S TWO SCREENSHOTS, 2026-09-02. The terminal header said
// "AWAITING RELEASE — Two delivery paths…" with a "+31" badge; the roster card
// beside it said "1 review · 6 blocked". They asked which was the error.
//
// Neither and both. The badge counted all 32 open tasks and was right; the
// summary dropped `awaiting_release` entirely, so it described 7 of them; and
// the task the header chose to display was the one the worker was least on.
test("a worker's finished-but-unshipped work is counted, summarised, and never called current", () => {
  const tasks = [
    task("t1", "review", 1),
    task("t2", "blocked", 2),
    ...Array.from({ length: 25 }, (_, index) => task(`r${index}`, "awaiting_release", 10 + index)),
  ];

  const work = workerWork(tasks);

  expect(work.openCount).toBe(27);
  // The summary must account for every open task, or it disagrees with the
  // badge printed next to it by exactly the states it forgot.
  expect(work.summary).toBe("1 review · 25 awaiting release · 1 waiting");
  // AND THE HEADER MUST NOT LEAD WITH FINISHED WORK. `indexOf` returned -1 for
  // awaiting_release and -1 sorts before 0, so it outranked everything.
  expect(work.current?.state).toBe("review");
});

// The bug generator, not the bug. A state added to the lifecycle and forgotten
// in these arrays used to jump to the FRONT of both orders; it must now fall to
// the back, where being forgotten costs nothing.
test("a state nobody listed sorts last instead of taking over the display", () => {
  const unlisted = task("x", "sideways" as Task["state"], 1);
  const work = workerWork([task("t1", "active", 2), unlisted]);

  expect(work.current?.id).toBe("t1");
  expect(work.openCount).toBe(2);
});

// Abandoned is closed. Counting it as open inflates the badge with work nobody
// will do again — five such tasks sat against this worker when it was found.
test("abandoned work is closed and does not swell the open count", () => {
  const work = workerWork([task("t1", "active", 1), task("t2", "abandoned", 2)]);

  expect(work.openCount).toBe(1);
  expect(work.summary).toBe("1 active");
});

/**
 * The operator, 2026-12-13, of "1 active · 1 review · 8 blocked · 8 scheduled ·
 * 7 waiting on · 1 ready" over "63 shared ready · 7 waiting, no worker": "not
 * clear, duplicate information". Blocked work is one waiting count, and its
 * hover says what each task waits on (ADR 0240, amended 2026-12-13).
 */
test("blocked work is one waiting count, and its hover says what each task waits on", () => {
  const work = workerWork([
    task("active", "active", 1),
    { ...task("on-task", "blocked", 2), lane: "blocked" },
    { ...task("store", "blocked", 3), lane: "waiting_on_others" },
    { ...task("date", "blocked", 4), lane: "scheduled" },
    { ...task("later", "blocked", 5), lane: "scheduled" },
    task("ready", "ready", 6),
  ]);

  expect(work.summary).toBe("1 active · 4 waiting · 1 ready");
  expect(work.detail).toBe("Open work: 1 active · 4 waiting · 1 ready. 4 waiting: 1 on another task · 2 on a date · 1 on a person.");
  expect(work.openCount).toBe(6);
});

/**
 * The operator, 2026-12-12, with one of three workers of a repository reading
 * "2 ready" while 70 tasks waited for any of them: "ALL shared workers should
 * share the ready number."
 */
test("every worker of a repository has the repository's shared Ready number, asleep or not", () => {
  const shop = { repository: "/projects/shop/.git", label: "shop" };
  const worker = (id: string, patch: Partial<Worker> = {}): Worker => ({
    id, hive_id: "hive", name: id, role: "worker", provider: "claude_code", workspace: "/projects/shop", shared_repository: shop,
    autostart: false, board_read: false, system_access: "none", position: 1, active_session_id: null,
    running: false, attention_state: "sleeping", created_at: 1, updated_at: 1, ...patch,
  });
  const shared = (id: string, state: Task["state"] = "ready", repository = shop.repository): Task => ({
    ...task(id, state, 1), assigned_worker_id: null, shared: { repository, label: "shop", workers: [] },
  });
  const tasks = [shared("one"), shared("two"), shared("blocked", "blocked"), shared("barn", "ready", "/projects/barn/.git"), { ...task("started", "ready", 1), assigned_worker_id: "awake" }];

  const awake = worker("awake", { running: true, attention_state: "resting" });
  expect(sharedWork(awake, tasks)).toEqual({ ready: 2, waiting: 1, waitingDetail: "1 on another task", repository: "shop" });
  expect(sharedWork(worker("asleep"), tasks)).toEqual({ ready: 2, waiting: 1, waitingDetail: "1 on another task", repository: "shop" });
  // The task a worker started is in its own count alone.
  expect(workerWork(tasks.filter((candidate) => candidate.assigned_worker_id === "awake")).summary).toBe("1 ready");
  expect(sharedWork(worker("alone", { shared_repository: undefined }), tasks)).toBeUndefined();
  expect(sharedWork(awake, [])).toBeUndefined();
});

/**
 * The operator, 2026-12-12: "How are there 323 tasks open when the worker load
 * is FAR less. Feels like a bunch are hidden". 25 of them were: blocked work
 * with no worker was in no worker's number.
 */
test("the workers' own counts and the one for work nobody holds add up to the repository's open work", () => {
  const shop = { repository: "/projects/shop/.git", label: "shop" };
  const worker = (id: string, workspace: string, patch: Partial<Worker> = {}): Worker => ({
    id, hive_id: "hive", name: id, role: "worker", provider: "claude_code", workspace,
    autostart: false, board_read: false, system_access: "none", position: 1, active_session_id: null,
    running: false, attention_state: "sleeping", created_at: 1, updated_at: 1, ...patch,
  });
  const sharers = [worker("shop-1", "/projects/shop", { shared_repository: shop }), worker("shop-2", "/projects/shop-2", { shared_repository: shop })];
  const alone = worker("barn", "/projects/barn");
  const states: Task["state"][] = ["draft", "ready", "active", "blocked", "review", "awaiting_release", "completed", "abandoned"];
  const held = (by: Worker) => states.map((state, index) => ({ ...task(`${by.id}-${state}`, state, index), workspace: by.workspace, assigned_worker_id: by.id }));
  const unheld = (id: string, state: Task["state"], folder: string, extra: Partial<Task> = {}): Task => ({ ...task(id, state, 1), workspace: folder, assigned_worker_id: null, ...extra });
  const shared = { shared: { ...shop, workers: [] }, repository: shop };
  const shopTasks = [
    ...sharers.flatMap(held),
    unheld("ready", "ready", "/projects/shop", shared),
    unheld("blocked", "blocked", "/projects/shop-2", shared),
    unheld("draft", "draft", "/projects/shop", { repository: shop }),
    unheld("closed", "completed", "/projects/shop", { repository: shop }),
  ];
  const barnTasks = [...held(alone), unheld("barn-draft", "draft", "/projects/barn")];
  const all = [...shopTasks, ...barnTasks];
  const open = (list: Task[]) => list.filter((one) => one.state !== "completed" && one.state !== "abandoned").length;
  const own = (one: Worker) => workerWork(all.filter((candidate) => candidate.assigned_worker_id === one.id)).openCount;

  const shopShared = sharedWork(sharers[0], all);
  expect(shopShared).toEqual({ ready: 1, waiting: 2, waitingDetail: "1 on another task · 1 not yet routed", repository: "shop" });
  expect(sharers.reduce((sum, one) => sum + own(one), 0) + 1 + 2).toBe(open(shopTasks));

  expect(sharedWork(alone, all)).toEqual({ ready: 0, waiting: 1, waitingDetail: "1 not yet routed", repository: "barn" });
  expect(own(alone) + 1).toBe(open(barnTasks));
  // A worker of another kind in a sharer's folder is never handed the shared work.
  expect(sharedWork(worker("shop-other", "/projects/shop"), all)).toEqual({ ready: 0, waiting: 1, waitingDetail: "1 not yet routed", repository: "shop" });
  // Queen works in a folder too, and holds no work of a repository's.
  expect(sharedWork(worker("queen", "/projects/barn", { role: "queen" }), all)).toBeUndefined();
});

/**
 * A worker that shares its repository keeps only some Ready work: its hover
 * says why that work is its own, and points to the Shared line for the rest.
 * A worker alone in its repository is given all of it, and says nothing.
 */
test("a sharing worker's own Ready work says why it is its own", () => {
  const tasks = [task("set-aside", "ready", 1), { ...task("vendor", "blocked", 2), lane: "waiting_on_others" as const }];

  const sharing = workerWork(tasks, true);
  expect(sharing.summary).toBe("1 waiting · 1 ready");
  expect(sharing.detail).toBe("Open work: 1 waiting · 1 ready. 1 waiting: 1 on a person. 1 ready kept for this worker: started and set aside, or given to it by you. The rest of its repository's Ready work is on the Shared line.");
  expect(workerWork(tasks).detail).toBe("Open work: 1 waiting · 1 ready. 1 waiting: 1 on a person.");
});

test("names what comes after the current task, and counts what waits and what is unreleased", () => {
  const work = workerWork([
    task("active", "active", 1), task("later", "ready", 3), task("next", "ready", 2),
    task("stuck", "blocked", 4), task("shipped-soon", "awaiting_release", 5),
  ]);
  expect(work.next?.id).toBe("next");
  expect([work.waiting, work.unreleased]).toEqual([1, 1]);
  // The Ready task already shown as current is not also what comes next.
  expect(workerWork([task("only", "ready", 1)]).next).toBeUndefined();
});
