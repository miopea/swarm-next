import { describe, expect, it } from "vitest";
import type { Task, TaskWait, Worker } from "../api";
import type { TaskPrerequisite } from "../api/tasks";
import { cardWaitLabel, comesBackByItself, laneOf, moverName, returnsAt, waitLabel, waitLine, waitingBehindLine } from "./taskWait";

const outside: TaskWait = { kind: "outside", needs: "The build approved.", party: "App Review", resume_at: 1_790_000_000, done_at: null, cleared: false };

describe("wait labels", () => {
  it("says a Check task is Blocked by its original until the deployment, then when it is due (ADR 0222, ADR 0240)", () => {
    const check = {
      checks_task_id: "storm",
      checks_task_title: "Stop the refusal storm",
      what: "the refusal count",
      after_seconds: 86_400,
      environment: "production",
      pass_when: "fewer than 5 an hour",
      holding: true,
    };
    const waiting = { state: "blocked", lane: "blocked", wait: null, blocked_until: null, prerequisites: [], check } as unknown as Task;
    expect(cardWaitLabel(waiting)).toBe("Blocked by “Stop the refusal storm” until its production deployment");
    expect(waitLine(waiting)).toBe("Blocked by “Stop the refusal storm” until its production deployment");
    expect(comesBackByItself(waiting)).toBe(false);

    const started = { ...check, started_at: 1_789_913_600, due_at: 1_790_000_000 };
    const due = { ...waiting, lane: "scheduled", blocked_until: 1_790_000_000, check: started } as Task;
    expect(comesBackByItself(due)).toBe(true);
    expect(cardWaitLabel(due)).toMatch(/^Check due /);
    expect(waitLine(due)).toMatch(/^Check due /);

    // A closed check, or one whose time has come, is an ordinary task again.
    const closed = { ...due, check: { ...started, result: "pass", holding: false } } as Task;
    expect(cardWaitLabel(closed)).toMatch(/^A date, back /);
    const comeDue = { ...due, check: { ...started, holding: false } } as Task;
    expect(waitLine(comeDue)).toMatch(/^Back /);

    // A wait on the operator set on top of a check is theirs.
    const reblocked = { ...due, lane: "waiting_on_others", blocked_until: null, wait: { kind: "operator_action", needs: "Turn the export back on.", party: null, resume_at: null, done_at: null, cleared: false } } as Task;
    expect(waitLine(reblocked)).toBe("Waiting on you");
  });

  it("drops a needs line's full stop before the time it comes back", () => {
    expect(waitLabel(outside)).toMatch(/^App Review: The build approved, back /);
    expect(waitLabel({ ...outside, resume_at: null })).toBe("App Review: The build approved.");
  });

  it("reads a scheduled task's return from its wait, then from its Recheck date", () => {
    const task = { state: "blocked", lane: "scheduled", wait: null, blocked_until: 1_790_000_000 } as unknown as Task;
    expect(laneOf(task)).toBe("scheduled");
    expect(returnsAt(task)).toBe(1_790_000_000);
    expect(cardWaitLabel(task)).toMatch(/^A date, back /);
    expect(laneOf({ ...task, lane: undefined })).toBe("blocked");
    expect(laneOf({ ...task, state: "ready" })).toBeNull();
  });

  it("names the task a Blocked task waits on, and that task's own date (ADR 0240)", () => {
    const task = {
      state: "blocked",
      lane: "blocked",
      wait: { kind: "task", needs: "Pacing first.", party: null, resume_at: null, done_at: null, cleared: false },
      lane_through: { task_id: "pacing", title: "Pacing", returns_at: 1_790_000_000 },
      prerequisites: [],
      blocked_until: null,
    } as unknown as Task;
    expect(returnsAt(task)).toBe(1_790_000_000);
    expect(cardWaitLabel(task)).toMatch(/^Blocked by “Pacing”, back /);
    expect(waitLine(task)).toMatch(/^Blocked by “Pacing” \(\w+ \d+\)$/);
    expect(waitLine({ ...task, lane_through: { task_id: "pacing", title: "Pacing", returns_at: null } } as Task)).toBe("Blocked by “Pacing”");
    expect(comesBackByItself(task)).toBe(false);
    // A task and a person: the row names both.
    const alsoOutside = { ...task, wait: outside } as Task;
    expect(cardWaitLabel(alsoOutside)).toMatch(/^Blocked by “Pacing”, back .+; App Review: The build approved, back /);
    expect(waitLine(alsoOutside)).toMatch(/^Blocked by “Pacing” \(\w+ \d+\); waiting on App Review, rechecks /);
    // An abandoned prerequisite holds nothing, so an older server's list does not name it.
    const fallback = { ...task, lane_through: null, prerequisites: [{ task_id: "x", prerequisite_id: "p", title: "Dropped", state: "abandoned", assigned_worker_id: null, removed: false, reason: "r", created_at: 1 }] } as unknown as Task;
    expect(waitLine(fallback)).toBe("Blocked by another task");
  });

  it("names the task that still holds an answered wait, not who answered it", () => {
    const queen: TaskWait = { kind: "queen", needs: "The full id of P1.", party: null, resume_at: null, done_at: null, cleared: false };
    const prerequisite: TaskPrerequisite = {
      task_id: "admin",
      prerequisite_id: "p1",
      title: "Platform P1",
      state: "active",
      assigned_worker_id: null,
      removed: false,
      reason: "Builds on it",
      created_at: 1,
    };
    const task = { state: "blocked", lane: "blocked", wait: queen, blocked_until: null, prerequisites: [prerequisite] } as unknown as Task;
    expect(waitLine(task)).toBe("Blocked by “Platform P1”; waiting on Queen");
    expect(waitLine({ ...task, lane: "waiting_on_others", prerequisites: [] } as Task)).toBe("Waiting on Queen");
    const answered = { ...task, wait: { ...queen, done_at: 1_790_000_000 } } as Task;
    expect(waitLine(answered)).toBe("Blocked by “Platform P1”");
    expect(waitLine({ ...answered, prerequisites: [{ ...prerequisite, state: "completed" }] } as Task)).toBe("Queen answered");
    const done = { ...answered, wait: { ...queen, kind: "operator_action", done_at: 1_790_000_000 } } as Task;
    expect(waitLine(done)).toBe("Blocked by “Platform P1”");
    expect(waitLine({ ...done, prerequisites: [] } as Task)).toBe("You: done");
  });

  it("reads an outside wait as Waiting on, with its Recheck", () => {
    const task = { state: "blocked", lane: "waiting_on_others", wait: outside, blocked_until: null } as unknown as Task;
    expect(laneOf(task)).toBe("waiting_on_others");
    expect(returnsAt(task)).toBe(1_790_000_000);
    expect(waitLine(task)).toMatch(/^Waiting on App Review, rechecks /);
  });
});

describe("who moves the task a task waits on (ADR 0248)", () => {
  const workers = [{ id: "worker-p", name: "Platform" }] as Worker[];
  it("names that task's own next move", () => {
    expect(moverName({ owner: "worker", workspace: "/home/me/rcg-platform" }, workers)).toBe("rcg-platform workers");
    expect(moverName({ owner: "worker", worker_id: "worker-p", workspace: "/x" }, workers)).toBe("Platform");
    expect(moverName({ owner: "worker", worker_id: "gone", workspace: "/x" }, workers)).toBe("Its worker");
    expect(moverName({ owner: "queen", workspace: "/x" }, workers)).toBe("Queen");
    expect(moverName({ owner: "operator", workspace: "/x" }, workers)).toBe("You");
    expect(moverName({ owner: "release", workspace: "/x" }, workers)).toBe("Shipping");
    expect(moverName({ owner: "blocked", workspace: "/x" }, workers)).toBe("Another wait");
  });
  it("says what merged work ships after (ADR 0280)", () => {
    const held = {
      state: "awaiting_release",
      lane_through: { task_id: "strings", title: "Write the strings", moved_by: { owner: "worker", worker_id: "worker-p", workspace: "/x" } },
    } as Task;
    expect(waitingBehindLine(held, workers)).toBe("Ships after “Write the strings” · Platform");
    expect(waitingBehindLine({ ...held, lane_through: null } as Task, workers)).toBeNull();
  });
  it("is a Review's or a Draft's row line, and nothing else's", () => {
    const behind = {
      state: "review", lane_through: { task_id: "seed", title: "Seed", moved_by: { owner: "queen", workspace: "/x" } },
    } as Task;
    expect(waitingBehindLine(behind, workers)).toBe("Waits on “Seed” · Queen");
    expect(waitingBehindLine({ ...behind, state: "draft" } as Task, workers)).toBe("Waits on “Seed” · Queen");
    expect(waitingBehindLine({ ...behind, lane_through: { task_id: "seed", title: "Seed" } } as Task, workers)).toBe("Waits on “Seed”");
    expect(waitingBehindLine({ ...behind, state: "blocked" } as Task, workers)).toBeNull();
    expect(waitingBehindLine({ ...behind, lane_through: null } as Task, workers)).toBeNull();
  });
});
