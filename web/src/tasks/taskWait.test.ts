import { describe, expect, it } from "vitest";
import type { Task, TaskWait } from "../api";
import { laneOf, returnsAt, scheduledLabel, waitLabel } from "./taskWait";

const outside: TaskWait = { kind: "outside", needs: "The build approved.", party: "App Review", resume_at: 1_790_000_000, done_at: null, cleared: false };

describe("wait labels", () => {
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
});
