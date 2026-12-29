import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { Task } from "../api";
import TaskDetailDialog from "./TaskDetailDialog";

afterEach(cleanup);

const task: Task = {
  id: "task-1", hive_id: "hive-1", title: "Repair the worker picker", workspace: "/workspace/swarm",
  state: "draft", description: "Keep the roster easy to scan", operator_instruction: "", priority: "normal",
  assigned_worker_id: null, assigned_session_id: null, position: 0, created_at: 1, updated_at: 1,
};

function renderDialog(onClose = vi.fn()) {
  render(<TaskDetailDialog task={task} operatorToken="token" busy={false} onClose={onClose} onSave={vi.fn()} onRemove={vi.fn()} />);
  return onClose;
}

test("task dialog escapes workspace containment and removes its overlay on close", () => {
  const { container, unmount } = render(<div className="workspace" style={{ contain: "layout paint" }}>
    <TaskDetailDialog task={task} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />
  </div>);
  const dialog = screen.getByRole("dialog", { name: "Review and edit task" });
  expect(dialog.closest(".workspace")).toBeNull();
  expect(dialog.closest(".task-detail-backdrop")?.parentElement).toBe(document.body);
  expect(container.querySelector("[role=dialog]")).toBeNull();
  unmount();
  expect(document.querySelector(".task-detail-backdrop")).toBeNull();
});

test.each([
  [{ state: "ready", assigned_worker_id: "worker-1", next_move_owner: "worker" }, "Assigned", "Assigned worker"],
  [{ state: "active", dispatch_state: "uncertain", next_move_owner: "queen" }, "Delivery unconfirmed", "Queen"],
  [{ state: "completed", closed_on_evidence: false, next_move_owner: "nobody" }, "Finished · unverified", "No next move"],
  [{ state: "blocked", next_move_owner: "operator" }, "Blocked", "You"],
  [{ state: "draft" }, "Draft", "Not recorded"],
  [{ state: "draft", assigned_worker_id: "worker-1", next_move_owner: "blocked", prerequisites: [{
    task_id: "task-1", prerequisite_id: "upstream", title: "Upstream", state: "active", assigned_worker_id: null, removed: false, reason: "First", created_at: 1,
  }] }, "Routed · waiting on 1 task", "Dependency or hold"],
])("task detail agrees with board state and preserves recorded next ownership: %j", (fields, status, nextMove) => {
  render(<TaskDetailDialog task={{ ...task, ...fields } as Task} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  const summary = screen.getByLabelText("Task summary");
  expect(summary).toHaveTextContent(status);
  expect(summary).toHaveTextContent(`Next move${nextMove}`);
});

test("a review behind another task names who moves that task, and Queen once its own limit passes (ADR 0248)", () => {
  const platform = { id: "worker-p", name: "Platform", role: "worker" } as unknown as import("../api").Worker;
  const behind = (moved_by: import("../api").WaitMover) => ({
    ...task, state: "review", assigned_worker_id: "worker-1", next_move_owner: "blocked",
    lane_through: { task_id: "seed", title: "Write the af seed", moved_by },
  }) as Task;
  const { rerender } = render(<TaskDetailDialog task={behind({ owner: "worker", workspace: "/home/me/rcg-platform" })} workers={[platform]} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.getByLabelText("Task summary")).toHaveTextContent("Next movercg-platform workers, on “Write the af seed”");
  rerender(<TaskDetailDialog task={behind({ owner: "worker", worker_id: "worker-p", workspace: "/home/me/rcg-platform" })} workers={[platform]} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.getByLabelText("Task summary")).toHaveTextContent("Next movePlatform, on “Write the af seed”");
  rerender(<TaskDetailDialog task={behind({ owner: "queen", workspace: "/home/me/rcg-platform" })} workers={[platform]} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.getByLabelText("Task summary")).toHaveTextContent("Next moveQueen, on “Write the af seed”");
});

test("merged work says what its release waits for (ADR 0280)", () => {
  const parked = { ...task, state: "awaiting_release", assigned_worker_id: "worker-1", next_move_owner: "release" } as Task;
  const held = { ...parked, lane_through: { task_id: "strings", title: "Write the strings", moved_by: { owner: "worker", workspace: "/home/me/rcg-platform" } } } as Task;
  const { rerender } = render(<TaskDetailDialog task={held} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.getByLabelText("Task summary")).toHaveTextContent("Next moveShipping waits for rcg-platform workers, on “Write the strings”");
  rerender(<TaskDetailDialog task={parked} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.getByLabelText("Task summary")).toHaveTextContent(/Next moveShipping(?! waits)/);
});

test("a task waiting on Queen says so, and says when she has answered (ADR 0166)", () => {
  const wait = { kind: "queen", needs: "her GO on the exact head", party: null, resume_at: null, done_at: null, cleared: false } as const;
  const blocked = { ...task, state: "blocked", assigned_worker_id: "worker-1", next_move_owner: "queen", wait } as Task;
  const { rerender } = render(<TaskDetailDialog task={blocked} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  const summary = screen.getByLabelText("Task summary");
  expect(summary).toHaveTextContent("Waiting forQueen: her GO on the exact head");
  expect(summary).toHaveTextContent("Next moveQueen");
  rerender(<TaskDetailDialog task={{ ...blocked, next_move_owner: "worker", wait: { ...wait, done_at: 5, cleared: true } } as Task} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.getByLabelText("Task summary")).toHaveTextContent("Waiting forQueen: answered");
});

test("guards edits from close, backdrop, and Escape until the operator chooses", () => {
  const onClose = renderDialog();
  fireEvent.change(screen.getByLabelText("Title"), { target: { value: "Repair every worker picker" } });
  fireEvent.click(screen.getByRole("button", { name: "Close" }));

  expect(onClose).not.toHaveBeenCalled();
  expect(screen.getByRole("alertdialog", { name: "Unsaved task changes" })).toBeInTheDocument();
  const keepEditing = screen.getByRole("button", { name: "Keep editing" });
  expect(keepEditing).toHaveFocus();
  fireEvent.click(keepEditing);
  expect(screen.getByLabelText("Title")).toHaveValue("Repair every worker picker");

  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.getByRole("alertdialog", { name: "Unsaved task changes" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
  expect(onClose).toHaveBeenCalledOnce();
});

test("closes an unchanged task without an unnecessary warning", () => {
  const onClose = renderDialog();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(onClose).toHaveBeenCalledOnce();
  expect(screen.queryByRole("alertdialog", { name: "Unsaved task changes" })).not.toBeInTheDocument();
});

test("carries one operator instruction, apart from the brief", () => {
  // The operator regularly needs to say how a task should be approached —
  // "interview me first", "analyse this, do not act on it". Put in the brief it
  // reads as part of the work, and a worker can reasonably treat it that way.
  const save = vi.fn().mockResolvedValue(undefined);
  render(<TaskDetailDialog task={task} operatorToken="token" busy={false} onClose={vi.fn()} onSave={save} onRemove={vi.fn()} />);

  const instruction = screen.getByLabelText("How to approach this");
  expect(instruction).toHaveAttribute("maxLength", "280");
  fireEvent.change(instruction, { target: { value: "Interview me first" } });
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));

  expect(save).toHaveBeenCalledWith(expect.objectContaining({
    operator_instruction: "Interview me first",
  }));
});

test.each([
  [{ state: "completed", assigned_worker_id: "worker-p" }, "Worked on byPlatform"],
  [{ state: "active", assigned_worker_id: "worker-p" }, "WorkerPlatform"],
  [{ state: "completed", assigned_worker_id: "worker-gone" }, "Worked on byA worker no longer on the roster"],
  [{ state: "abandoned" }, "Worked on byNot recorded"],
  [{ state: "ready", shared: true }, "WorkerShared, nobody yet"],
])("the summary names the task's worker: %j", (fields, said) => {
  const platform = { id: "worker-p", name: "Platform", role: "worker" } as unknown as import("../api").Worker;
  render(<TaskDetailDialog task={{ ...task, ...fields } as Task} workers={[platform]} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.getByLabelText("Task summary")).toHaveTextContent(said);
});
