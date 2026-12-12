import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { Task, Worker } from "../api";
import TaskRow from "./TaskRow";
import { dueDay } from "./taskImportance";

afterEach(cleanup);

const NOW = 1_800_000_000 * 1000;
const seconds = NOW / 1000;

const worker = { id: "worker-1", name: "Daisy" } as Worker;
const task: Task = {
  id: "task-1", hive_id: "hive-1", title: "Repair checkout", workspace: "/projects/shop-2", state: "review",
  description: "", operator_instruction: "", priority: "urgent", assigned_worker_id: worker.id, assigned_session_id: null,
  position: 0, created_at: seconds - 86_400, updated_at: seconds - 2 * 3600, state_entered_at: seconds - 40 * 60,
  repository: { repository: "/projects/shop/.git", label: "shop" },
};

function renderRow(overrides: Partial<Task> = {}, props: Partial<React.ComponentProps<typeof TaskRow>> = {}) {
  const onToggle = vi.fn();
  render(
    <ul>
      <TaskRow
        task={{ ...task, ...overrides }} workers={[worker]} open={false} cardId="card-1" now={NOW} onToggle={onToggle}
        draggable={false} dropTarget={false} onDragStart={vi.fn()} onDragEnd={vi.fn()} onDragTarget={vi.fn()} onDragLeave={vi.fn()} onDropBefore={vi.fn()}
        {...props}
      />
    </ul>,
  );
  return { onToggle, row: within(screen.getByRole("listitem")) };
}

test("a row reads title, repository, time in its state, update, worker and priority", () => {
  const { row } = renderRow();
  expect(row.getByRole("button", { name: "Repair checkout" })).toBeInTheDocument();
  // The repository, not the worktree folder the task was filed from.
  expect(row.getByText("shop")).toHaveAttribute("title", "/projects/shop/.git");
  expect(row.getByText("In Review for 40m")).toBeInTheDocument();
  expect(row.getByText("Updated 2h ago")).toBeInTheDocument();
  expect(row.getByText("Daisy")).toBeInTheDocument();
  expect(row.getByText("Urgent")).toBeInTheDocument();
});

test("a row says who holds the work: Shared, a worker, or nobody", () => {
  expect(renderRow({ shared: { repository: "/projects/shop/.git", label: "shop", workers: [] } }).row.getByText("Shared")).toBeInTheDocument();
  cleanup();
  expect(renderRow({ assigned_worker_id: null }).row.getByText("Unassigned")).toBeInTheDocument();
});

test("a task whose folder no worker works in is named by its folder", () => {
  const { row } = renderRow({ repository: undefined });
  expect(row.getByText("shop-2")).toHaveAttribute("title", "/projects/shop-2");
});

test("a scheduled row says who it waits on and when it is checked again", () => {
  const { row } = renderRow({
    state: "blocked", lane: "scheduled",
    wait: { kind: "outside", needs: "the build approved", party: "Google Play", resume_at: seconds + 2 * 86_400, done_at: null, cleared: false },
  });
  expect(row.getByText(/^Waiting on Google Play, rechecks \S+ \d+$/)).toBeInTheDocument();
  expect(row.getByText(/^In Scheduled for /)).toBeInTheDocument();
});

test("a review behind another task says what it waits on and who moves that (ADR 0248)", () => {
  const { row } = renderRow({
    next_move_owner: "blocked",
    lane_through: { task_id: "seed", title: "Write the af seed", moved_by: { owner: "worker", workspace: "/home/me/rcg-platform" } },
  });
  expect(row.getByText("Waits on “Write the af seed” · rcg-platform workers")).toBeInTheDocument();
  cleanup();
  const held = renderRow({
    next_move_owner: "blocked",
    lane_through: { task_id: "seed", title: "Write the af seed", moved_by: { owner: "queen", workspace: "/home/me/rcg-platform" } },
  });
  expect(held.row.getByText("Waits on “Write the af seed” · Queen")).toBeInTheDocument();
  cleanup();
  expect(renderRow().row.queryByText(/^Waits on/)).toBeNull();
});

test("a wait on the operator is a way into Needs you", () => {
  const onOpenNeedsYou = vi.fn();
  const { row } = renderRow({
    state: "blocked", lane: "blocked", next_move_owner: "operator",
    wait: { kind: "operator_action", needs: "sign in", party: null, resume_at: null, done_at: null, cleared: false },
  }, { onOpenNeedsYou });
  fireEvent.click(row.getByRole("button", { name: "Waiting on you" }));
  expect(onOpenNeedsYou).toHaveBeenCalledTimes(1);
  // Said once, not twice.
  expect(row.getAllByText("Waiting on you")).toHaveLength(1);
});

test("the title opens and closes the card it names", () => {
  const { onToggle, row } = renderRow({}, { open: true });
  const title = row.getByRole("button", { name: "Repair checkout" });
  expect(title).toHaveAttribute("aria-expanded", "true");
  expect(title).toHaveAttribute("aria-controls", "card-1");
  fireEvent.click(title);
  expect(onToggle).toHaveBeenCalledTimes(1);
});

test("a task that just entered its state says so plainly", () => {
  const { row } = renderRow({ state_entered_at: seconds - 5, updated_at: seconds - 5 });
  expect(row.getByText("In Review for under a minute")).toBeInTheDocument();
  expect(row.getByText("Updated just now")).toBeInTheDocument();
});

test("a started task that made way says for what, beside its place (ADR 0270)", () => {
  const ready_order = { place: 1, queue_place: 1, tier: "normal" as const, frees: 0, placed_by: null, reason: "normal priority" };
  const set_aside = { why: "Paused for the **granted card**. The branch is pushed at 1a2b3c4.", at: seconds - 60 };
  const { row } = renderRow({ state: "ready", ready_order, set_aside });
  expect(row.getByText("Set aside: Paused for the granted card.")).toBeInTheDocument();
  expect(row.getByText("1st in its queue · normal priority")).toBeInTheDocument();
  cleanup();
  // The operator may say nothing, and a task that moved on is not set aside.
  expect(renderRow({ state: "ready", set_aside: { ...set_aside, why: "" } }).row.getByText("Set aside after it started")).toBeInTheDocument();
  cleanup();
  expect(renderRow({ state: "active", set_aside }).row.queryByText(/^Set aside/)).toBeNull();
});

test("a Ready task says its place in its queue and why, or that it cannot start (ADR 0262)", () => {
  const ready_order = { place: 14, queue_place: 2, tier: "high" as const, frees: 3, placed_by: null, reason: "high priority, 3 tasks wait on it" };
  renderRow({ state: "ready", ready_order });
  expect(screen.getByText("2nd in its queue · high priority, 3 tasks wait on it")).toBeInTheDocument();
  cleanup();
  for (const [queue_place, words] of [[1, "1st"], [3, "3rd"], [11, "11th"], [21, "21st"]] as const) {
    renderRow({ state: "ready", ready_order: { ...ready_order, queue_place } });
    expect(screen.getByText(`${words} in its queue · ${ready_order.reason}`)).toBeInTheDocument();
    cleanup();
  }
  // Not ranked yet says nothing; the place comes with the next pass.
  renderRow({ state: "ready" });
  expect(screen.queryByText(/in its queue|Cannot start/)).not.toBeInTheDocument();
  cleanup();
  renderRow({ state: "ready", prerequisites: [{ task_id: "other", title: "Other", state: "active" } as never] });
  expect(screen.getByText("Cannot start yet · waits on 1 unfinished task")).toBeInTheDocument();
});

test("a row says its due date once: in its facts, or in its place in the queue (ADR 0263)", () => {
  const importance = { due_on: "2027-01-20" };
  const day = dueDay(importance.due_on);
  expect(renderRow({ state: "blocked", importance }).row.getByText(`Due ${day}`)).toBeInTheDocument();
  cleanup();
  const ready_order = { place: 1, queue_place: 1, tier: "due_soon" as const, frees: 0, placed_by: null, reason: "due Jan 20" };
  const { row } = renderRow({ state: "ready", importance, ready_order });
  expect(row.getByText("1st in its queue · due Jan 20")).toBeInTheDocument();
  expect(row.queryByText(`Due ${day}`)).not.toBeInTheDocument();
  cleanup();
  // Urgent work's line gives another reason, so the date still shows.
  const urgent = { ...ready_order, tier: "urgent" as const, reason: "broken for people now" };
  expect(renderRow({ state: "ready", importance, ready_order: urgent }).row.getByText(`Due ${day}`)).toBeInTheDocument();
  cleanup();
  // A proposal decides nothing, so the row does not show it.
  renderRow({ importance: { proposed: { due_on: "2027-01-20", reason: "The plan", by: "Daisy", at: 1 } } });
  expect(screen.queryByText(/^Due /)).not.toBeInTheDocument();
});

test("a worker's own task is marked as its own in a list of shared work", () => {
  expect(renderRow({ state: "ready" }, { own: true }).row.getByText("Daisy’s own")).toBeInTheDocument();
  cleanup();
  expect(renderRow({ state: "ready" }, { own: true, workers: [{ ...worker, name: "Member Services" }] }).row.getByText("Member Services’ own")).toBeInTheDocument();
});
