import { expect, test } from "vitest";

import type { DecisionRequest, Task, Worker } from "../api";
import { workerTitleLine } from "./workerTitleLine";

const worker: Worker = {
  id: "worker", hive_id: "hive", name: "Daisy", role: "worker", provider: "claude_code",
  workspace: "/projects/daisy", autostart: false, board_read: false, system_access: "none", position: 1, active_session_id: "session",
  running: true, attention_state: "resting", created_at: 1, updated_at: 1,
};

function task(id: string, patch: Partial<Task>): Task {
  return {
    id, hive_id: "hive", title: id, description: "", operator_instruction: "", priority: "normal", state: "ready",
    workspace: "/projects/daisy", assigned_worker_id: "worker", assigned_session_id: null, position: 1, created_at: 1, updated_at: 1,
    ...patch,
  } as Task;
}

const asked: DecisionRequest = {
  id: "decision-1", hive_id: "hive", requesting_worker_id: "worker", task_id: null, kind: "input", urgency: "normal",
  title: "Which layout to keep", reason: "", risk: "", evidence: "", summary: "", suggested_action: "", allowed_actions: ["a"],
  deadline: null, state: "pending", resolution_action: null, resolution_note: "", resolved_by_operator_id: null,
  created_at: 5, updated_at: 5, resolved_at: null, delivery_state: null,
};

test("an Active task is what the worker is doing, whatever else it holds", () => {
  const tasks = [task("ready", {}), task("Ship the export", { state: "active" }), task("dated", { state: "blocked", lane: "scheduled", blocked_until: 50 })];
  expect(workerTitleLine({ ...worker, attention_state: "buzzing" }, tasks, [asked])).toEqual({ text: "Ship the export" });
  // Another worker's Active task is not this one's.
  expect(workerTitleLine(worker, [task("theirs", { state: "active", assigned_worker_id: "other" })], [])).toEqual({ text: "Nothing waiting" });
});

test("a worker waiting on the operator names what it asks", () => {
  const prompt = { ...worker, attention_state: "awaiting_operator" as const, permission_prompt: { tool: "Bash", since: 1 } };
  expect(workerTitleLine(prompt, [], [])).toEqual({ text: "Asking you: permission to use Bash" });
  expect(workerTitleLine({ ...prompt, permission_prompt: { tool: null, since: 1 } }, [], [])).toEqual({ text: "Asking you: a permission prompt" });

  const waiting = { ...worker, attention_state: "awaiting_operator" as const, held_for_answer_since: 5 };
  const older = { ...asked, id: "decision-0", title: "Which repository", created_at: 2 };
  const queens = { ...asked, id: "decision-2", title: "For Queen", created_at: 1, awaiting_queen: true };
  const anothers = { ...asked, id: "decision-3", title: "Not mine", created_at: 1, requesting_worker_id: "other" };
  expect(workerTitleLine(waiting, [], [asked, older, queens, anothers])).toEqual({ text: "Asking you: Which repository" });
  expect(workerTitleLine({ ...worker, attention_state: "awaiting_operator" }, [], [])).toEqual({ text: "Asking you: a question in its terminal" });
});

test("a busy worker with no Active task is flagged, since the board cannot see that work", () => {
  expect(workerTitleLine({ ...worker, attention_state: "buzzing" }, [task("ready", {})], [])).toEqual({ text: "Working with no task Active", untracked: true });
  // Busy with a decision pending is still work the board cannot see.
  const pending = { ...worker, attention_state: "awaiting_operator" as const, held_for_answer_since: 5, provider_activity: "active" as const };
  expect(workerTitleLine(pending, [], [asked])).toEqual({ text: "Working with no task Active", untracked: true });
  // Resting with a shell still running reads as busy too.
  expect(workerTitleLine({ ...worker, background_work: true }, [], [])?.untracked).toBe(true);
});

test("a busy worker finishing its own Review work names it instead of the warning", () => {
  const busy = { ...worker, attention_state: "buzzing" as const };
  // Queen sent it back to merge on her GO: Review, and its move.
  const merging = task("Merge the card change", { state: "review", next_move_owner: "worker", updated_at: 30 });
  expect(workerTitleLine(busy, [merging], [])).toEqual({ text: "Finishing: Merge the card change" });
  // The newest of several, with how many more.
  const older = task("Answer the returned review", { state: "review", next_move_owner: "worker", updated_at: 10 });
  const parked = task("Wait for the tag", { state: "awaiting_release", next_move_owner: "worker", updated_at: 20 });
  expect(workerTitleLine(busy, [older, merging, parked], [])).toEqual({ text: "Finishing: Merge the card change (+2 more)" });
  // Review waiting on Queen, or another worker's, names nothing: the warning stays.
  const queens = task("Queen reads it", { state: "review", next_move_owner: "queen" });
  const theirs = task("Theirs", { state: "review", next_move_owner: "worker", assigned_worker_id: "other" });
  expect(workerTitleLine(busy, [queens, theirs], [])).toEqual({ text: "Working with no task Active", untracked: true });
  // A resting worker is not finishing anything.
  expect(workerTitleLine(worker, [merging], [])?.text).toBe("Nothing waiting");
});

test("a resting worker says when its next task comes back by itself", () => {
  const tasks = [
    task("Read the metrics", { state: "blocked", lane: "scheduled", blocked_until: 1_790_000_900 }),
    task("Store review", { state: "blocked", lane: "waiting_on_others", wait: { kind: "outside", needs: "x", party: "App Review", resume_at: 1_790_000_100, done_at: null, cleared: false } }),
    task("On a decision", { state: "blocked", lane: "blocked", blocked_until: 1_790_000_000 }),
  ];
  expect(workerTitleLine(worker, tasks, [])?.text).toMatch(/^Back .+: Store review$/);
  expect(workerTitleLine(worker, [task("ready", {})], [])).toEqual({ text: "Nothing waiting" });
});

test("a sleeping worker, Queen, and a worker with you or blocked keep their own line", () => {
  expect(workerTitleLine({ ...worker, running: false }, [], [])).toBeUndefined();
  expect(workerTitleLine({ ...worker, role: "queen", attention_state: "buzzing" }, [], [])).toBeUndefined();
  expect(workerTitleLine({ ...worker, attention_state: "with_operator" }, [], [])).toBeUndefined();
  expect(workerTitleLine({ ...worker, turn_failure: "rate_limit" }, [], [])).toBeUndefined();
});

test("a resting worker whose repository has shared work Ready does not say nothing waits", () => {
  const shop = { repository: "/projects/shop/.git", label: "shop" };
  const shared = task("shared", { assigned_worker_id: null, shared: { ...shop, workers: [] } });
  expect(workerTitleLine({ ...worker, shared_repository: shop }, [shared], [])).toEqual({ text: "Nothing of its own waiting" });
  expect(workerTitleLine(worker, [shared], [])).toEqual({ text: "Nothing waiting" });
});

test("a check it has been given is named, and only for the worker that has it", () => {
  const check = {
    id: "check", checks_task_id: "storm", checks_task_title: "Stop the refusal storm", what: "the refusal count",
    after_seconds: 0, environment: "production", pass_when: "0 refusals", with_worker: worker.id,
  } as const;
  const reading = { text: "Reading a check: Stop the refusal storm" };
  expect(workerTitleLine({ ...worker, attention_state: "buzzing" }, [], [], [check])).toEqual(reading);
  expect(workerTitleLine(worker, [], [], [check])).toEqual(reading);
  expect(workerTitleLine(worker, [], [], [{ ...check, with_worker: "other" }])).toEqual({ text: "Nothing waiting" });
  expect(workerTitleLine(worker, [task("mine", { state: "active", title: "Ship the export" })], [], [check])).toEqual({ text: "Ship the export" });
});
