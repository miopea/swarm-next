import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { Task, Worker } from "../api";
import TaskAssignment from "./TaskAssignment";

afterEach(cleanup);

const worker = (over: Partial<Worker> = {}): Worker => ({
  id: "worker-1", hive_id: "hive-1", name: "Sculpt Studio", role: "worker", provider: "claude_code",
  workspace: "/workspace/sculpt", autostart: false, board_read: false, system_access: "none", position: 1, active_session_id: "session-new",
  running: true, attention_state: "buzzing", created_at: 1, updated_at: 1, ...over,
});

const task = (over: Partial<Task> = {}): Task => ({
  id: "task-1", hive_id: "hive-1", title: "Ship the reader", description: "", operator_instruction: "",
  priority: "normal", workspace: "/workspace/sculpt", state: "ready", assigned_worker_id: "worker-1",
  // Recorded before the worker restarted, so it names a session that is gone.
  assigned_session_id: "session-that-ended", position: 1, created_at: 1, updated_at: 1, ...over,
});

const render_ = (t: Task, workers: Worker[]) => render(
  <TaskAssignment
    task={t}
    workers={workers}
    busy={false}
    onAssign={vi.fn()}
    onOpenWorker={vi.fn()}
    onTransition={vi.fn()}
    onStartWorker={vi.fn()}
  />,
);

test("does not offer to wake a worker that is already running", () => {
  // Every worker gets a new session when it restarts. Judging running-ness from
  // the session the task recorded made every task assigned before a restart
  // offer to wake a worker that was working at that moment.
  render_(task(), [worker()]);

  expect(screen.queryByRole("button", { name: /^Wake/ })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Start work" })).toBeInTheDocument();
});

test("still offers to wake a worker that is genuinely asleep", () => {
  render_(task(), [worker({ running: false, active_session_id: null, attention_state: "sleeping" })]);

  expect(screen.getByRole("button", { name: "Wake Sculpt Studio" })).toBeInTheDocument();
});

test("a Shared task names its repository and whoever it waits for, and offers no wake", () => {
  // Two workers in one repository share its untouched work (ADR 0198). The
  // task has no holder, so there is nobody to wake or start it for.
  const shared = { repository: "/workspace/sculpt/.git", label: "sculpt" };
  const workers = [
    worker({ shared_repository: shared }),
    worker({ id: "worker-2", name: "Sculpt Studio 2", workspace: "/workspace/sculpt-2", shared_repository: shared }),
  ];
  render_(task({
    assigned_worker_id: null,
    assigned_session_id: null,
    shared: { ...shared, workers: [{ id: "worker-1", name: "Sculpt Studio" }, { id: "worker-2", name: "Sculpt Studio 2" }] },
  }), workers);

  expect(screen.getByText("Shared · sculpt")).toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent("first of Sculpt Studio, Sculpt Studio 2 to rest");
  expect(screen.queryByRole("button", { name: /^Wake|Start work|Choose worker/ })).not.toBeInTheDocument();
  const options = screen.getAllByRole("option").map((option) => option.textContent);
  expect(options[1]).toBe("Shared · sculpt · 2 workers");
  expect(screen.getByRole("combobox")).toHaveValue("shared:/workspace/sculpt/.git");
});

test("a pinned task says why it is held by its worker alone", () => {
  render_(task({ pin: { worker_id: "worker-1", reason: "chosen by the operator" } }), [worker()]);

  expect(screen.getByText("Pinned to Sculpt Studio: chosen by the operator")).toBeInTheDocument();
});
