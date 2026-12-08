import { describe, expect, it } from "vitest";
import type { Task, TaskWait } from "../api";
import type { TaskPrerequisite } from "../api/tasks";
import { comesBackByItself, laneOf, returnsAt, scheduledLabel, waitLabel, waitLine } from "./taskWait";

const outside: TaskWait = { kind: "outside", needs: "The build approved.", party: "App Review", resume_at: 1_790_000_000, done_at: null, cleared: false };

describe("wait labels", () => {
  it("says a Check task starts at its deployment, then when it is due (ADR 0222)", () => {
    const check = {
      checks_task_id: "storm",
      checks_task_title: "Stop the refusal storm",
      what: "the refusal count",
      after_seconds: 86_400,
      environment: "production",
      pass_when: "fewer than 5 an hour",
      holding: true,
    };
    const waiting = { state: "blocked", lane: "scheduled", wait: null, blocked_until: null, prerequisites: [], check } as unknown as Task;
    expect(scheduledLabel(waiting)).toBe("Starts after the production deployment of “Stop the refusal storm”");
    expect(waitLine(waiting)).toBe("Starts after the production deployment");
    expect(comesBackByItself(waiting)).toBe(true);

    const started = { ...check, started_at: 1_789_913_600, due_at: 1_790_000_000 };
    const due = { ...waiting, blocked_until: 1_790_000_000, check: started } as Task;
    expect(scheduledLabel(due)).toMatch(/^Check due /);
    expect(waitLine(due)).toMatch(/^Check due /);

    // A closed check, or one whose time has come, is an ordinary task again.
    const closed = { ...due, check: { ...started, result: "pass", holding: false } } as Task;
    expect(scheduledLabel(closed)).toMatch(/^A date, back /);
    const comeDue = { ...due, check: { ...started, holding: false } } as Task;
    expect(waitLine(comeDue)).toMatch(/^Back /);

    // A wait on the operator set on top of a check is theirs.
    const reblocked = { ...due, lane: "blocked", blocked_until: null, wait: { kind: "operator_action", needs: "Turn the export back on.", party: null, resume_at: null, done_at: null, cleared: false } } as Task;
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
    expect(scheduledLabel(task)).toMatch(/^A date, back /);
    expect(laneOf({ ...task, lane: undefined })).toBe("blocked");
    expect(laneOf({ ...task, state: "ready" })).toBeNull();
  });

  it("names the task a chained wait goes through, and when its chain comes back (ADR 0219)", () => {
    const task = {
      state: "blocked",
      lane: "scheduled",
      wait: { kind: "task", needs: "Pacing first.", party: null, resume_at: null, done_at: null, cleared: false },
      lane_through: { task_id: "pacing", title: "Pacing", returns_at: 1_790_000_000 },
      prerequisites: [],
      blocked_until: null,
    } as unknown as Task;
    expect(returnsAt(task)).toBe(1_790_000_000);
    expect(scheduledLabel(task)).toMatch(/^After “Pacing”, back /);
    expect(waitLine(task)).toMatch(/^Back after “Pacing” \(\w+ \d+\)$/);
    expect(waitLine({ ...task, lane_through: { task_id: "pacing", title: "Pacing", returns_at: null } } as Task)).toBe("Back after “Pacing”");
    const waiting = { ...task, lane: "waiting_on_others" } as Task;
    expect(comesBackByItself(waiting)).toBe(true);
    expect(scheduledLabel(waiting)).toMatch(/^Through “Pacing”, waiting on others, back /);
    expect(waitLine(waiting)).toMatch(/^Waiting on others through “Pacing”, rechecks /);
    expect(comesBackByItself({ ...task, lane: "blocked" })).toBe(false);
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
    expect(waitLine(task)).toBe("Waiting on Queen");
    const answered = { ...task, wait: { ...queen, done_at: 1_790_000_000 } } as Task;
    expect(waitLine(answered)).toBe("Waiting on “Platform P1”");
    expect(waitLine({ ...answered, prerequisites: [{ ...prerequisite, state: "completed" }] } as Task)).toBe("Queen answered");
    const done = { ...answered, wait: { ...queen, kind: "operator_action", done_at: 1_790_000_000 } } as Task;
    expect(waitLine(done)).toBe("Waiting on “Platform P1”");
    expect(waitLine({ ...done, prerequisites: [] } as Task)).toBe("You: done");
  });

  it("reads an outside wait as waiting on others, with its Recheck", () => {
    const task = { state: "blocked", lane: "waiting_on_others", wait: outside, blocked_until: null } as unknown as Task;
    expect(laneOf(task)).toBe("waiting_on_others");
    expect(returnsAt(task)).toBe(1_790_000_000);
    expect(waitLine(task)).toMatch(/^Waiting on App Review, rechecks /);
  });
});
