import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { DecisionRequest, Task, Worker } from "../api";
import WorkerContextBar from "./WorkerContextBar";
import WorkerHeader, { type WorkerHeaderProps } from "./WorkerHeader";

afterEach(cleanup);

const worker: Worker = {
  id: "worker-1", hive_id: "hive", name: "Public Website", role: "worker", provider: "claude_code",
  workspace: "/home/operator/projects/rcg/rcg-public-web", autostart: false, board_read: false, system_access: "none", position: 1,
  active_session_id: "session", running: true, attention_state: "resting", created_at: 1, updated_at: 1,
};

const task: Task = {
  id: "task-1", hive_id: "hive", title: "Render content blocks", description: "", operator_instruction: "", priority: "normal",
  workspace: "/repo", state: "active", assigned_worker_id: "worker-1", assigned_session_id: null,
  position: 1, created_at: 1, updated_at: 1,
};

const header = (over: Partial<WorkerHeaderProps> = {}) =>
  render(
    <WorkerHeader
      worker={worker}
      work={{ current: task, openCount: 1, waiting: 0, unreleased: 0 }}
      onClaim={vi.fn()}
      onOpenQueue={vi.fn()}
      onOpenUnreleased={vi.fn()}
      onAnswer={vi.fn()}
      {...over}
    />,
  );

const now = () => Math.floor(Date.now() / 1000);

test("opens the worker's queue focused on the task it names", () => {
  const onOpenQueue = vi.fn();
  header({ onOpenQueue });

  fireEvent.click(screen.getByRole("button", { name: /Render content blocks/ }));

  // Both arguments matter: a focused task behind a filter that hides it is why
  // a one-task worker showed an empty board.
  expect(onOpenQueue).toHaveBeenCalledWith("worker-1", "task-1");
});

test("offers the rest of the queue only when there is more than one task", () => {
  header();
  expect(screen.queryByRole("button", { name: /Show all/ })).not.toBeInTheDocument();

  cleanup();
  const onOpenQueue = vi.fn();
  header({ work: { current: task, openCount: 4, waiting: 0, unreleased: 0, summary: "1 active · 3 review" }, onOpenQueue });
  const queue = screen.getByRole("button", { name: "Show all 4 open tasks for Public Website" });

  // Three *others*, beside the one already named.
  expect(queue).toHaveTextContent("+3");
  expect(queue).toHaveAttribute("title", "1 active · 3 review");
  fireEvent.click(queue);
  expect(onOpenQueue).toHaveBeenCalledWith("worker-1");
});

test("names the next task, and does not count it among the others", () => {
  header({ work: { current: task, next: { ...task, id: "task-2", title: "Print the seed list", state: "ready" }, openCount: 4, waiting: 0, unreleased: 0 } });

  expect(screen.getByRole("button", { name: "Print the seed list" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Show all 4/ })).toHaveTextContent("+2");
});

test("only Active work reads as worked on", () => {
  header({ latest: { update: null, active_since: now() - 42 * 60, finished: 0 } });
  expect(screen.getByText("Working on · 42 min")).toBeInTheDocument();

  cleanup();
  header({ work: { current: { ...task, state: "ready" }, openCount: 1, waiting: 0, unreleased: 0 } });
  expect(screen.getByText("Next up")).toBeInTheDocument();
  expect(screen.queryByText(/Working on/)).not.toBeInTheDocument();
});

test("busy with something the board holds no task for, it says that and not its next task", () => {
  header({ busyWith: "Reading a check: Render content blocks", work: { current: { ...task, state: "ready", title: "Something later" }, openCount: 1, waiting: 0, unreleased: 0 } });

  expect(screen.getByText("Reading a check: Render content blocks")).toBeInTheDocument();
  expect(screen.queryByText("Something later")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Show all 1/ })).toHaveTextContent("+1");
});

test("says what last happened, and counts only what there is", () => {
  const onOpenUnreleased = vi.fn();
  header({
    latest: { update: { at: now() - 360, note: "REPORT.\nTests pass, opening the pull request.", task_id: "task-1", task_title: "Render content blocks" }, active_since: null, finished: 5 },
    work: { current: task, openCount: 3, waiting: 0, unreleased: 2 },
    onOpenUnreleased,
  });

  expect(screen.getByText("Latest · 6 min ago")).toBeInTheDocument();
  expect(screen.getByText("Tests pass, opening the pull request.")).toBeInTheDocument();
  expect(screen.getByText("5 finished today")).toBeInTheDocument();
  expect(screen.queryByText(/waiting/)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "2 not live yet" }));
  expect(onOpenUnreleased).toHaveBeenCalledWith("worker-1");
});

test("a question takes the latest section over until it is answered", () => {
  const onAnswer = vi.fn();
  header({
    question: { id: "decision-1", title: "Keep the old dates?" } as DecisionRequest,
    latest: { update: { at: now(), note: "Asked.", task_id: "task-1", task_title: "Render content blocks" }, active_since: null, finished: 0 },
    onAnswer,
  });

  expect(screen.getByText("Keep the old dates?")).toBeInTheDocument();
  expect(screen.queryByText("Asked.")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Answer" }));
  expect(onAnswer).toHaveBeenCalledWith("decision-1");
});

test("shows the branch and how much differs from HEAD", () => {
  header({ repository: { branch: "main", detached: false, changed_paths: 0 } });
  expect(screen.getByText("main")).toBeInTheDocument();
  expect(screen.queryByText(/file/)).not.toBeInTheDocument();

  cleanup();
  header({ repository: { branch: "main", detached: false, changed_paths: 3 } });
  expect(screen.getByText("3 files")).toBeInTheDocument();
});

test("names a detached HEAD rather than inventing a branch", () => {
  header({ repository: { branch: null, detached: true, changed_paths: 0 } });
  expect(screen.getByText("detached")).toBeInTheDocument();
});

test("says nothing about a workspace that is not a checkout", () => {
  header({ repository: null });
  expect(document.querySelector(".worker-header-repository")).toBeNull();
});

test("a normal connection is not said, and a lost one replaces the state", () => {
  header({ connection: "connected" });
  expect(screen.getByText("Resting")).toBeInTheDocument();
  expect(screen.queryByText(/connected/)).not.toBeInTheDocument();

  cleanup();
  header({ connection: "disconnected" });
  expect(screen.getByRole("status")).toHaveTextContent("Terminal disconnected");
  expect(screen.queryByText("Resting")).not.toBeInTheDocument();
});

test("says what the unconfirmed-delivery mark means and where to look", () => {
  // The roster mark explains itself on hover and then leads nowhere: opening
  // the worker said nothing about what it meant or how to clear it.
  render(<WorkerContextBar worker={{ ...worker, unconfirmed_delivery: true }} onClaim={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent("Briefing unconfirmed");
  expect(screen.getByRole("status")).toHaveTextContent("check the terminal");

  cleanup();
  render(<WorkerContextBar worker={worker} onClaim={vi.fn()} />);
  expect(screen.queryByText(/Briefing unconfirmed/)).not.toBeInTheDocument();
});

test("offers to take a worker held by another screen, without typing into it", () => {
  // ADR 0049. The badge named the device holding the worker and offered nothing
  // to do about it, so the only way to take it back was to type into the worker
  // — which sends real input to a real provider. Reclaiming a screen and
  // instructing an agent are not the same act.
  const onClaim = vi.fn();
  const engagement = { deviceClass: "mobile" as const, detail: "a phone is driving this worker" };
  header({ engagement, onClaim });
  expect(screen.getByRole("status")).toHaveTextContent("Your phone has this worker");
  fireEvent.click(screen.getByRole("button", { name: "Work here" }));

  cleanup();
  render(<WorkerContextBar worker={worker} engagement={engagement} onClaim={onClaim} />);
  fireEvent.click(screen.getByRole("button", { name: "Work here" }));
  expect(onClaim).toHaveBeenCalledTimes(2);
});

test("says nothing about claiming a worker no other screen holds", () => {
  header();
  render(<WorkerContextBar worker={worker} onClaim={vi.fn()} />);
  expect(screen.queryByRole("button", { name: "Work here" })).not.toBeInTheDocument();
});
