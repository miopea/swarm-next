import { expect, test } from "vitest";

import type { Task, TaskState } from "../api";
import { isOpenTaskState } from "../api/tasks";
import { OPEN_PARTS, countParts, partOf, partsLine } from "./openParts";

function task(id: string, state: TaskState, extra: Partial<Task> = {}): Task {
  return {
    id, hive_id: "hive", title: id, description: "", operator_instruction: "", priority: "normal", workspace: "/repo",
    state, assigned_worker_id: null, assigned_session_id: null, position: 0, created_at: 1, updated_at: 1, ...extra,
  };
}

const prerequisite = (state: TaskState, removed = false) => ({
  task_id: "t", prerequisite_id: `${state}-${removed}`, title: "Upstream", state, assigned_worker_id: null, removed, reason: "First", created_at: 1,
});
const check = { checks_task_id: "done", checks_task_title: "Done", environment: "development", due_at: 900, holding: true } as unknown as NonNullable<Task["check"]>;
const wait = (kind: "task" | "outside" | "date" | "queen") => ({ kind, needs: "x", party: null, resume_at: null, done_at: null, cleared: false });

/**
 * Every state, by name: a state added to the lifecycle does not compile here
 * until somebody says which part of the open work it is in.
 */
const EVERY_STATE: Record<TaskState, string | null> = {
  draft: "draft",
  ready: "can_start",
  active: "in_progress",
  blocked: "waiting",
  review: "built",
  awaiting_release: "built",
  completed: null,
  abandoned: null,
};

test("every open task is in exactly one part, so the parts add up to the open total", () => {
  const states = Object.keys(EVERY_STATE) as TaskState[];
  const all = states.map((state) => task(state, state));
  expect(Object.fromEntries(all.map((one) => [one.state, partOf(one)]))).toEqual(EVERY_STATE);

  const more = [
    ...all,
    task("ready-behind", "ready", { prerequisites: [prerequisite("active")] }),
    task("check", "blocked", { check, wait: wait("date") }),
    // A state from a newer server, which this page has never heard of.
    task("newer", "paused" as TaskState),
  ];
  const counts = countParts(more);
  expect(counts).toEqual({ can_start: 1, in_progress: 1, waiting: 3, check_later: 1, built: 2, draft: 1 });
  expect(Object.keys(counts).sort()).toEqual(OPEN_PARTS.map((part) => part.id).sort());
  expect(Object.values(counts).reduce((sum, count) => sum + count, 0)).toBe(more.filter((one) => isOpenTaskState(one.state)).length);
});

test("Ready work can start only once what it waits for is finished", () => {
  expect(partOf(task("behind", "ready", { prerequisites: [prerequisite("completed"), prerequisite("review")] }))).toBe("waiting");
  expect(partOf(task("free", "ready", { prerequisites: [prerequisite("completed"), prerequisite("active", true)] }))).toBe("can_start");
});

test("a check is for later only while the check is what it waits for", () => {
  expect(partOf(task("due-later", "blocked", { check }))).toBe("check_later");
  expect(partOf(task("asks-queen", "blocked", { check, wait: wait("queen") }))).toBe("waiting");
  // A check that came due is work a worker can start.
  expect(partOf(task("due", "ready", { check: { ...check, holding: false } }))).toBe("can_start");
});

test("the line names the parts that hold anything, and counts one as one", () => {
  expect(partsLine({ can_start: 103, in_progress: 5, waiting: 114, check_later: 1, built: 55, draft: 0 }))
    .toBe("103 can start · 5 being worked on · 114 waiting · 1 check for later · 55 built, not closed");
  expect(partsLine(countParts([]))).toBe("");
});
