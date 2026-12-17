import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { RuntimeRequestError, type Task, type TaskMoves } from "../api";
import TaskDetailDialog from "./TaskDetailDialog";
import { localInput, rfc3339 } from "./TaskStatusEditor";

const moves: TaskMoves = {
  moves: {
    draft: ["ready", "blocked", "abandoned"],
    ready: ["active", "blocked", "abandoned"],
    active: ["ready", "blocked", "review", "abandoned"],
    blocked: ["ready", "active", "completed", "abandoned"],
    review: ["ready", "active", "awaiting_release", "completed", "abandoned"],
    awaiting_release: ["active", "completed", "abandoned"],
    completed: [],
    abandoned: [],
  },
  wait_seconds: { min: 3_600, max: 30 * 86_400 },
};

const DAY = 86_400;
const now = Math.floor(Date.now() / 1000);
const task: Task = {
  id: "task-1", hive_id: "hive-1", title: "Read the export timings", workspace: "/workspace/swarm",
  state: "blocked", description: "After the pacing change", operator_instruction: "", priority: "normal",
  assigned_worker_id: "worker-1", assigned_session_id: null, position: 0, created_at: 1, updated_at: 1,
  blocked_until: now + 2 * DAY, lane: "scheduled",
  wait: { kind: "date", needs: "", party: null, resume_at: now + 2 * DAY, done_at: null, cleared: false },
};

let requests: string[] = [];
beforeEach(() => {
  requests = [];
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    requests.push(url);
    if (url === "/api/v1/tasks/moves") return new Response(JSON.stringify(moves), { status: 200, headers: { "Content-Type": "application/json" } });
    throw new Error(`Unexpected request: ${url}`);
  }));
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function renderView(shown: Task = task, onMove = vi.fn(async () => {}), onChangeWait = vi.fn(async () => {})) {
  const onClose = vi.fn();
  render(<TaskDetailDialog task={shown} operatorToken="token" busy={false} onClose={onClose} onSave={vi.fn()} onRemove={vi.fn()} onMove={onMove} onChangeWait={onChangeWait} />);
  return { onMove, onChangeWait, onClose };
}

async function openStatus() {
  fireEvent.click(screen.getByRole("button", { name: "Change status" }));
  return screen.findByRole("form", { name: /^Change the status of / });
}

test("a scheduled task offers every move its state allows, and its wait in place", async () => {
  renderView();
  // Nothing is read until the operator asks to change something.
  expect(requests).toEqual([]);
  const form = within(await openStatus());
  expect(requests).toEqual(["/api/v1/tasks/moves"]);
  expect(form.getAllByRole("option").map((option) => option.textContent)).toEqual([
    "Choose a change", "Change what it waits on", "Move to Ready", "Move to In progress", "Move to Completed",
    "Move to Abandoned",
  ]);
  // Focus moves in an effect after the moves arrive, so it is awaited: a
  // loaded CI runner showed the form a moment before the effect ran.
  await waitFor(() => expect(form.getByLabelText("Change")).toHaveFocus());
  expect(form.getByRole("button", { name: "Choose a change" })).toBeDisabled();
  // While a change is open, the brief's Save cannot be mistaken for sending it.
  expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();
  expect(screen.queryByLabelText("Title")).not.toBeInTheDocument();
});

test("moves a scheduled task to a new date in place, starting from its own", async () => {
  const { onChangeWait, onMove } = renderView();
  const form = within(await openStatus());
  fireEvent.change(form.getByLabelText("Change"), { target: { value: "wait" } });
  const date = form.getByLabelText("Comes back on");
  expect(date).toHaveValue(localInput(now + 2 * DAY));
  expect(date).toHaveAttribute("min");
  expect(date).toHaveAttribute("max");
  fireEvent.change(date, { target: { value: localInput(now + 5 * DAY) } });
  fireEvent.change(form.getByLabelText("Why (optional)"), { target: { value: "The pacing change slipped." } });
  fireEvent.click(form.getByRole("button", { name: "Change the wait" }));

  await waitFor(() => expect(onChangeWait).toHaveBeenCalledOnce());
  expect(onChangeWait).toHaveBeenCalledWith(`The pacing change slipped.\nBlocked until: ${rfc3339(localInput(now + 5 * DAY))}`);
  expect(onMove).not.toHaveBeenCalled();
  // The view returns to the brief, and focus to the control that opened it.
  await waitFor(() => expect(screen.queryByRole("form", { name: /^Change the status of / })).not.toBeInTheDocument());
  await waitFor(() => expect(screen.getByRole("button", { name: "Change status" })).toHaveFocus());
  expect(screen.getByRole("button", { name: "Save changes" })).toBeInTheDocument();
});

test("takes a scheduled task off its date with a plain move", async () => {
  const { onMove } = renderView();
  const form = within(await openStatus());
  fireEvent.change(form.getByLabelText("Change"), { target: { value: "ready" } });
  expect(form.queryByRole("group", { name: "What it waits on" })).not.toBeInTheDocument();
  fireEvent.click(form.getByRole("button", { name: "Move to Ready" }));
  await waitFor(() => expect(onMove).toHaveBeenCalledWith("ready", ""));
});

test("setting work in progress aside asks what goes first, and needs no answer", async () => {
  const active: Task = { ...task, state: "active", lane: undefined, wait: null, blocked_until: null };
  const { onMove } = renderView(active);
  const form = within(await openStatus());
  fireEvent.change(form.getByLabelText("Change"), { target: { value: "ready" } });
  expect(form.getByRole("button", { name: "Move to Ready" })).toBeEnabled();
  fireEvent.change(form.getByLabelText("What goes first (optional)"), { target: { value: "The release" } });
  fireEvent.click(form.getByRole("button", { name: "Move to Ready" }));
  await waitFor(() => expect(onMove).toHaveBeenCalledWith("ready", "The release"));
});

test("blocking names what it waits on, in the lines the store reads", async () => {
  const ready: Task = { ...task, state: "ready", lane: undefined, wait: null, blocked_until: null };
  const { onMove } = renderView(ready);
  const form = within(await openStatus());
  expect(form.queryByRole("option", { name: "Change what it waits on" })).not.toBeInTheDocument();
  fireEvent.change(form.getByLabelText("Change"), { target: { value: "blocked" } });
  const send = form.getByRole("button", { name: "Move to Blocked" });
  // A date wait with no date is not a wait.
  expect(send).toBeDisabled();

  fireEvent.click(form.getByRole("radio", { name: "Someone off the board" }));
  fireEvent.change(form.getByLabelText("Who"), { target: { value: "A supplier" } });
  expect(send).toBeDisabled();
  fireEvent.change(form.getByLabelText("What they must do"), { target: { value: "send the signed form" } });
  fireEvent.change(form.getByLabelText("Look again on"), { target: { value: localInput(now + 3 * DAY) } });
  expect(send).toBeEnabled();
  fireEvent.click(send);
  await waitFor(() => expect(onMove).toHaveBeenCalledOnce());
  expect(onMove).toHaveBeenCalledWith("blocked", `Waiting on: A supplier\nNeeds: send the signed form\nRecheck: ${rfc3339(localInput(now + 3 * DAY))}`);
});

test("a wait on Queen takes what she must decide and no date", async () => {
  const ready: Task = { ...task, state: "ready", lane: undefined, wait: null, blocked_until: null };
  const { onMove } = renderView(ready);
  const form = within(await openStatus());
  fireEvent.change(form.getByLabelText("Change"), { target: { value: "blocked" } });
  fireEvent.click(form.getByRole("radio", { name: "Queen" }));
  expect(form.queryByLabelText(/^Look again on|^Comes back on/)).not.toBeInTheDocument();
  fireEvent.change(form.getByLabelText("What Queen must decide"), { target: { value: "which release carries it" } });
  fireEvent.click(form.getByRole("button", { name: "Move to Blocked" }));
  await waitFor(() => expect(onMove).toHaveBeenCalledWith("blocked", "Waiting on: Queen\nNeeds: which release carries it"));
});

test("completing from review asks for its evidence", async () => {
  const review: Task = { ...task, state: "review", lane: undefined, wait: null, blocked_until: null };
  const { onMove } = renderView(review);
  const form = within(await openStatus());
  fireEvent.change(form.getByLabelText("Change"), { target: { value: "completed" } });
  const send = form.getByRole("button", { name: "Move to Completed" });
  expect(send).toBeDisabled();
  fireEvent.change(form.getByLabelText("Completion evidence"), { target: { value: "Released in the tag and running on the Hive" } });
  fireEvent.click(send);
  await waitFor(() => expect(onMove).toHaveBeenCalledWith("completed", "Released in the tag and running on the Hive"));
});

test("a refused change says the store's reason and keeps what was typed", async () => {
  const reason = "Name what it waits on: a Blocked until: time, or Waiting on: with Needs:.";
  const onChangeWait = vi.fn(async () => {
    throw new RuntimeRequestError(400, `Runtime request returned 400: ${reason}`, "invalid_task_wait", reason);
  });
  renderView(task, vi.fn(async () => {}), onChangeWait);
  const form = within(await openStatus());
  fireEvent.change(form.getByLabelText("Change"), { target: { value: "wait" } });
  fireEvent.change(form.getByLabelText("Why (optional)"), { target: { value: "Kept" } });
  fireEvent.click(form.getByRole("button", { name: "Change the wait" }));

  expect(await form.findByRole("alert")).toHaveTextContent(reason);
  expect(form.getByRole("alert")).not.toHaveTextContent("Runtime request returned");
  expect(form.getByLabelText("Why (optional)")).toHaveValue("Kept");
  expect(form.getByLabelText("Change")).toHaveValue("wait");
});

test("Escape leaves the status change before it leaves the task", async () => {
  const { onClose } = renderView();
  await openStatus();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(onClose).not.toHaveBeenCalled();
  expect(screen.queryByRole("form", { name: /^Change the status of / })).not.toBeInTheDocument();
  expect(screen.getByLabelText("Title")).toHaveValue(task.title);
  fireEvent.keyDown(window, { key: "Escape" });
  expect(onClose).toHaveBeenCalledOnce();
});

test("a finished task says nothing moves it, and offers the way back", async () => {
  renderView({ ...task, state: "completed", lane: undefined, wait: null, blocked_until: null });
  fireEvent.click(screen.getByRole("button", { name: "Change status" }));
  expect(await screen.findByText("Completed is final: nothing moves it from here.")).toBeVisible();
  expect(screen.queryByRole("form", { name: /^Change the status of / })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Change status" })).toHaveFocus());
});

test("the moves that cannot be read change nothing and can be read again", async () => {
  let fail = true;
  vi.stubGlobal("fetch", vi.fn(async () => {
    if (fail) return new Response("", { status: 503 });
    return new Response(JSON.stringify(moves), { status: 200, headers: { "Content-Type": "application/json" } });
  }));
  const { onMove, onChangeWait } = renderView();
  fireEvent.click(screen.getByRole("button", { name: "Change status" }));
  expect(await screen.findByText("The moves could not be read. Nothing changed.")).toBeVisible();
  fail = false;
  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("form", { name: /^Change the status of / })).toBeVisible();
  expect(onMove).not.toHaveBeenCalled();
  expect(onChangeWait).not.toHaveBeenCalled();
});

test("a dialog given no move handlers shows no status control", () => {
  render(<TaskDetailDialog task={task} operatorToken="token" busy={false} onClose={vi.fn()} onSave={vi.fn()} onRemove={vi.fn()} />);
  expect(screen.queryByRole("button", { name: "Change status" })).not.toBeInTheDocument();
});
