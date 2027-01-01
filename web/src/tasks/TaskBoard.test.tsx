import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, test, vi } from "vitest";

import { RuntimeRequestError, type HiveIdentity, type Task, type TaskActivityPage, type TaskState, type Worker } from "../api";
import TaskBoard from "./TaskBoard";
import { localInput, rfc3339 } from "./TaskStatusEditor";
import { TASK_TABS, tabOf } from "./taskBoardModel";
import { DEFAULT_TASK_VIEW, type TaskView } from "./taskView";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const task: Task = {
  id: "task-1",
  hive_id: "hive-1", title: "Make reload stable", workspace: "/workspace/swarm", state: "draft",
  description: "Keep terminal history attached", operator_instruction: "", priority: "high",
  assigned_worker_id: null, assigned_session_id: null, position: 0, created_at: 1, updated_at: 1,
};
const worker: Worker = {
  id: "worker-1", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code",
  workspace: "/workspace/swarm", autostart: false, board_read: false, system_access: "none", position: 1, active_session_id: null,
  created_at: 1, updated_at: 1, running: false, attention_state: "sleeping",
};
const jiraTaskLink = {
  issue_id: "20001", issue_key: "WEB-42", issue_url: "https://jira.example.test/browse/WEB-42", binding_id: "binding-1",
  project_key: "WEB", project_name: "Website Services", task_id: task.id,
  jira_status_id: "1", jira_status_name: "To Do", jira_assignee_account_id: "account-1", jira_assignee_name: "Bradford",
  remote_updated_at: "2026-08-13T13:00:00Z", last_synced_at: 1, outbound_state: null,
} as const;

type BoardProps = React.ComponentProps<typeof TaskBoard>;

/** The view a board opens on in these tests: the first open task's tab, with its card open. */
function firstTaskView(tasks: readonly Task[]): TaskView {
  const first = tasks.find((candidate) => tabOf(candidate) !== null);
  const tab = first ? tabOf(first) : null;
  return first && tab ? { ...DEFAULT_TASK_VIEW, tab, open: first.id } : DEFAULT_TASK_VIEW;
}

/**
 * The board as App holds it, its view in state (ADR 0211). A test that passes
 * a view controls it; otherwise the first open task's card is open.
 */
function Board(props: BoardProps) {
  const [held, setHeld] = useState<TaskView>(() => firstTaskView(props.tasks));
  return <TaskBoard {...props} view={props.view ?? held} onViewChange={(change) => { props.onViewChange?.(change); setHeld((current) => ({ ...current, ...change })); }} />;
}

/** Opens a task's card through its tab and row, as the operator does, and returns it. */
function openCard(task: Task) {
  const shown = screen.queryByRole("article", { name: task.title });
  if (shown) return within(shown);
  const label = TASK_TABS.find((tab) => tab.id === tabOf(task))?.label;
  if (!label) throw new Error(`${task.title} is not open work`);
  fireEvent.click(screen.getByRole("tab", { name: new RegExp(`^${label} `) }));
  fireEvent.click(screen.getByRole("button", { name: task.title, expanded: false }));
  return within(screen.getByRole("article", { name: task.title }));
}

/** A task's one-line row. */
function rowOf(task: Task): HTMLElement {
  const row = document.querySelector<HTMLElement>(`.task-row[data-task-id="${CSS.escape(task.id)}"]`);
  if (!row) throw new Error(`no row for ${task.title}`);
  return row;
}

/** The open tab's rows, by title, in the order shown. */
const rowTitles = () => [...document.querySelectorAll(".task-row-title")].map((title) => title.textContent);

/** The form that writes a new task, apart from the board's own filters. */
const composer = () => within(screen.getByRole("region", { name: "What should the Hive take on next?" }));

function renderBoard(overrides: Partial<BoardProps> = {}) {
  const props: BoardProps = {
    tasks: [task], jiraTaskLinks: [], operatorToken: "operator-token", sessions: [], workers: [worker], busy: false,
    onCreate: vi.fn(), onUpdate: vi.fn(), onRemove: vi.fn(), onRestore: vi.fn(), onTransition: vi.fn(), onAssign: vi.fn(), onStartWorker: vi.fn(), onOpenWorker: vi.fn(), onFetchActivity: vi.fn().mockResolvedValue({ events: [], truncated: false }), onFetchJiraComments: vi.fn().mockResolvedValue([]), onAddJiraComment: vi.fn().mockResolvedValue({ state: "delivered" }), onRetryJira: vi.fn(), onJiraImported: vi.fn().mockResolvedValue(undefined), onReorder: vi.fn(),
    ...overrides,
  };
  return { props, ...render(<Board {...props} />) };
}

test("links prerequisites from the task card and does not offer premature resumption", () => {
  const onOpenTask = vi.fn();
  const blocked = { ...task, state: "blocked" as const, prerequisites: [{
    task_id: task.id, prerequisite_id: "upstream", title: "Shared API contract",
    state: "ready" as const, assigned_worker_id: worker.id, removed: false,
    reason: "Contract first", created_at: 1,
  }] };
  const { props, rerender } = renderBoard({ tasks: [blocked], onOpenTask });
  expect(screen.queryByRole("button", { name: "Mark ready" })).not.toBeInTheDocument();
  expect(screen.getByText("Waiting for prerequisites · Queen coordinates the next move")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Shared API contract" }));
  expect(onOpenTask).toHaveBeenCalledWith("upstream");
  rerender(<Board {...props} tasks={[{ ...blocked, prerequisites: [{ ...blocked.prerequisites[0], state: "completed" }] }]} />);
  expect(screen.getByRole("button", { name: "Mark ready" })).toBeEnabled();
  expect(screen.getByText("Prerequisites completed · Queen checks remaining blockers before resuming")).toBeVisible();
});

test("a draft Queen routed behind unfinished work reads as waiting, apart from drafts she has not touched", () => {
  const upstream = (state: TaskState, removed = false) => ({
    task_id: "routed", prerequisite_id: `upstream-${state}-${removed}`, title: `Upstream ${state}${removed ? " (removed)" : ""}`,
    state, assigned_worker_id: null, removed, reason: "First", created_at: 1,
  });
  const routed = { ...task, id: "routed", title: "Routed behind two", assigned_worker_id: worker.id, next_move_owner: "blocked" as const,
    prerequisites: [upstream("active"), upstream("awaiting_release"), upstream("completed"), upstream("abandoned"), upstream("ready", true)] };
  const filed = { ...task, id: "filed", title: "Filed behind one", next_move_owner: "blocked" as const, prerequisites: [upstream("blocked")] };
  const untouched = { ...task, id: "untouched", title: "Not yet routed", next_move_owner: "queen" as const };
  const released = { ...task, id: "released", title: "Its only prerequisite was abandoned", assigned_worker_id: worker.id,
    next_move_owner: "queen" as const, prerequisites: [upstream("abandoned")] };
  const asked = { ...routed, id: "asked", title: "The operator holds this one", next_move_owner: "operator" as const };
  renderBoard({ tasks: [routed, filed, untouched, released, asked] });
  const card = openCard;

  expect(card(routed).getByText("Routed · waiting on 2 tasks")).toHaveClass("task-state", "waiting");
  expect(card(routed).queryByRole("button", { name: "Mark ready" })).not.toBeInTheDocument();
  expect(card(filed).getByText("Draft · waiting on 1 task")).toHaveClass("task-state", "waiting");
  expect(card(untouched).getByText("Draft")).not.toHaveClass("waiting");
  expect(card(untouched).getByRole("button", { name: "Mark ready" })).toBeEnabled();
  // Abandoned work never finishes, so it holds nothing (ADR 0135): the draft is Queen's.
  expect(card(released).getByText("Draft")).not.toHaveClass("waiting");
  expect(card(released).getByRole("button", { name: "Mark ready" })).toBeEnabled();
  // The server never calls a draft the operator holds blocked, so neither does the card.
  expect(card(asked).getByText("Draft")).not.toHaveClass("waiting");
});

test("unblocks assigned work into Ready without starting it over the worker's active task", () => {
  const blocked = { ...task, state: "blocked" as const, assigned_worker_id: worker.id };
  const active = { ...task, id: "current-task", title: "Current work", state: "active" as const, assigned_worker_id: worker.id };
  const { props } = renderBoard({ tasks: [active, blocked], workers: [{ ...worker, running: true, active_session_id: "session-1" }] });
  fireEvent.click(openCard(blocked).getByRole("button", { name: "Mark ready" }));
  expect(props.onTransition).toHaveBeenCalledExactlyOnceWith(blocked, "ready");
  expect(props.onStartWorker).not.toHaveBeenCalled();
});

test("unblocking a sleeping worker's task does not wake it", () => {
  const blocked = { ...task, state: "blocked" as const, assigned_worker_id: worker.id };
  const { props } = renderBoard({ tasks: [blocked] });
  fireEvent.click(screen.getByRole("button", { name: "Mark ready" }));
  expect(props.onTransition).toHaveBeenCalledExactlyOnceWith(blocked, "ready");
  expect(props.onStartWorker).not.toHaveBeenCalled();
});

test.each(["blocked", "review"] as const)("opens the prerequisite editor from a %s task's actions", (state) => {
  renderBoard({ tasks: [{ ...task, state }], onPrerequisiteChanged: vi.fn() });
  fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Manage prerequisites" }));
  expect(screen.getByRole("dialog", { name: "Prerequisites" })).toBeVisible();
  expect(screen.getByLabelText("Why change this link?")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(screen.queryByRole("dialog", { name: "Prerequisites" })).not.toBeInTheDocument();
});

test("keeps active work above the fold on phones until task creation is requested", async () => {
  vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: true }));
  renderBoard({ tasks: [] });

  expect(screen.queryByLabelText("Task title")).not.toBeInTheDocument();
  const toggle = screen.getByRole("button", { name: "Write task" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(toggle);
  const title = screen.getByLabelText("Task title");
  expect(title).toBeInTheDocument();
  await waitFor(() => expect(title).toHaveFocus());
  expect(screen.getByRole("button", { name: "Close task form" })).toHaveAttribute("aria-expanded", "true");
});

test("opens and focuses task creation when requested from global navigation", async () => {
  vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }));
  const { props, rerender } = renderBoard({ tasks: [], composeRequest: 0 });

  expect(screen.queryByLabelText("Task title")).not.toBeInTheDocument();
  rerender(<Board {...props} composeRequest={1} />);

  const title = await screen.findByLabelText("Task title");
  await waitFor(() => expect(title).toHaveFocus());
  expect(screen.getByRole("button", { name: "Close task form" })).toHaveAttribute("aria-expanded", "true");
});

test.each([false, true])("reveals and focuses a completed task with reduced motion=%s", async (reduce) => {
  vi.stubGlobal("matchMedia", vi.fn().mockImplementation((query: string) => ({ matches: query === "(prefers-reduced-motion: reduce)" && reduce, addEventListener: vi.fn(), removeEventListener: vi.fn() })));
  const completed = { ...task, state: "completed" as const, closed_on_evidence: true };
  const scrollIntoView = vi.fn();
  Element.prototype.scrollIntoView = scrollIntoView;
  renderBoard({ tasks: [completed], focusTaskId: completed.id, focusRequest: 1 });

  const card = screen.getByRole("article", { name: completed.title });
  await waitFor(() => expect(card).toHaveFocus());
  expect(card.closest("details")).toHaveAttribute("open");
  expect(scrollIntoView).toHaveBeenCalledWith({ behavior: reduce ? "instant" : "smooth", block: "center" });
});

test("an unverified task needs no reveal, because it is not behind a fold", async () => {
  const waiting = { ...task, state: "completed" as const, closed_on_evidence: false };
  Element.prototype.scrollIntoView = vi.fn();
  renderBoard({ tasks: [waiting], focusTaskId: waiting.id, focusRequest: 1 });

  const card = screen.getByRole("article", { name: waiting.title });
  await waitFor(() => expect(card).toHaveFocus());
  expect(card.closest("details")).toBeNull();
});

test("keeps task creation focused after navigating from a completed task", async () => {
  const completed = { ...task, state: "completed" as const };
  Element.prototype.scrollIntoView = vi.fn();
  const { props, rerender } = renderBoard({ tasks: [completed], focusTaskId: completed.id, focusRequest: 1, composeRequest: 0 });
  await waitFor(() => expect(screen.getByRole("article", { name: completed.title })).toHaveFocus());

  rerender(<Board {...props} tasks={[completed]} focusTaskId={completed.id} focusRequest={1} composeRequest={1} />);

  await waitFor(() => expect(screen.getByLabelText("Task title")).toHaveFocus());
});

test("dragging a task exposes only legal workflow targets and performs the drop", () => {
  const onTransition = vi.fn().mockResolvedValue(undefined);
  renderBoard({ onTransition });
  const dataTransfer = { effectAllowed: "none", setData: vi.fn() };

  fireEvent.dragStart(rowOf(task), { dataTransfer });

  expect(screen.getByText(task.title, { selector: ".task-drop-strip strong" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Ready" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "In progress" })).not.toBeInTheDocument();

  fireEvent.drop(screen.getByRole("button", { name: "Ready" }), { dataTransfer });
  expect(onTransition).toHaveBeenCalledWith(task, "ready");
  expect(screen.queryByText(task.title, { selector: ".task-drop-strip strong" })).not.toBeInTheDocument();
});

test("creates a task with useful context and priority", () => {
  const onCreate = vi.fn().mockResolvedValue(undefined);
  renderBoard({ tasks: [], onCreate });

  fireEvent.click(screen.getByRole("button", { name: "Write task" }));
  expect(screen.getByLabelText("Who should handle this?")).toHaveValue("");
  expect(screen.getByRole("button", { name: "Create draft" })).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Task title"), { target: { value: "Ship task editing" } });
  expect(screen.getByRole("button", { name: "Create draft" })).toBeDisabled();
  fireEvent.change(screen.getByLabelText(/Description/), { target: { value: "Keep failed forms open" } });
  fireEvent.change(composer().getByLabelText("Priority"), { target: { value: "urgent" } });
  fireEvent.change(screen.getByLabelText("Who should handle this?"), { target: { value: worker.id } });
  fireEvent.click(screen.getByRole("button", { name: "Create draft" }));

  expect(onCreate).toHaveBeenCalledWith({
    title: "Ship task editing",
    description: "Keep failed forms open",
    priority: "urgent",
    worker_id: worker.id,
  });
});

test("says what the open work is, and a part opens its own list", () => {
  const onViewChange = vi.fn();
  const one = (id: string, state: TaskState): Task => ({ ...task, id, title: id, state });
  const tasks = [one("free", "ready"), one("on-it", "active"), one("stuck", "blocked"), one("shipped", "awaiting_release"), one("shipped-too", "awaiting_release"), one("checked", "review"), one("over", "completed")];
  const { rerender, props } = renderBoard({ tasks, view: DEFAULT_TASK_VIEW, onViewChange });
  const line = within(screen.getByRole("group", { name: "What the open work is" }));
  expect(line.getByText("6 open")).toBeVisible();
  expect(line.getAllByRole("button").map((button) => button.textContent)).toEqual(["1 can start", "1 being worked on", "1 waiting", "3 built, not closed"]);

  fireEvent.click(line.getByRole("button", { name: "3 built, not closed" }));
  expect(onViewChange).toHaveBeenLastCalledWith({ part: "built", tab: "awaiting_release", open: null });

  // Choosing it again shows all of the work, on the tab already open.
  rerender(<Board {...props} view={{ ...DEFAULT_TASK_VIEW, part: "built", tab: "awaiting_release" }} />);
  expect(line.getByRole("button", { name: "3 built, not closed" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("tab", { name: "Ready 0 of 1 task" })).toBeVisible();
  fireEvent.click(line.getByRole("button", { name: "3 built, not closed" }));
  expect(onViewChange).toHaveBeenLastCalledWith({ part: "all", open: null });
});

test("offers one clear recovery action when filters hide every open task", () => {
  const onViewChange = vi.fn();
  renderBoard({
    view: {
      ...DEFAULT_TASK_VIEW, tab: "draft", sort: "newest", open: task.id,
      text: "missing", source: "jira", project: "WEB", worker: worker.id, repository: "/elsewhere", priority: "low", recent: true, shared: true, waitingOnYou: true, part: "built",
    },
    onViewChange,
  });

  expect(screen.getByText("One or more board filters are hiding it.")).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "Draft 0 of 1 task" })).toHaveAttribute("aria-selected", "true");
  fireEvent.click(screen.getByRole("button", { name: "Show all of it" }));

  // Every filter clears; the tab, the order and the open card stay.
  expect(onViewChange).toHaveBeenCalledExactlyOnceWith({
    text: "", source: "all", project: "all", worker: "all", repository: "all", priority: "all", recent: false, shared: false, waitingOnYou: false, part: "all",
  });
});

test("preserves selected email work while the operator switches task entry paths", async () => {
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/integrations/email/readiness")) return ok({ configured: true, connection: "ready", account_name: "Bea", account_address: "bea@example.com" });
    if (url.includes("/integrations/email/inbox")) return ok([{
      id: "message-1", conversation_id: "thread-1", internet_message_id: null, subject: "Broken form",
      sender_name: "Alex", sender_address: "alex@example.com", received_at: 1_786_000_000,
      web_url: "https://outlook.test/message-1", has_attachments: false, preview: "The form does not submit.",
    }]);
    return ok([]);
  }));
  renderBoard();

  fireEvent.click(screen.getByRole("button", { name: "Use email" }));
  const message = await composer().findByRole("checkbox");
  fireEvent.click(message);
  expect(message).toBeChecked();

  fireEvent.click(screen.getByRole("button", { name: "Write task" }));
  expect(composer().queryByRole("checkbox")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Use email" }));

  expect(composer().getByRole("checkbox")).toBeChecked();
});

test("lets the operator recover removed local work without mixing in Jira work", async () => {
  const removed = { ...task, id: "removed-1", title: "Recover this idea", removed_at: 2 };
  vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/tasks/removed")) return Promise.resolve(ok([removed]));
    return Promise.resolve(ok([]));
  }));
  const onRestore = vi.fn().mockResolvedValue(undefined);
  renderBoard({ tasks: [], onRestore });

  const disclosure = await screen.findByText("Removed local work");
  fireEvent.click(disclosure);
  expect(screen.getByText("Recover a task removed from this Hive. Jira work stays under Jira and never appears here.")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Restore to board" }));

  await waitFor(() => expect(onRestore).toHaveBeenCalledWith(removed));
  await waitFor(() => expect(screen.queryByText(removed.title)).not.toBeInTheDocument());
});

test("a retired task reads as retired, not as work still waiting on something", async () => {
  // Four tasks were retired by putting them in Blocked, because there was no
  // way to retire one. The recovery list then labelled them with that state
  // alone — "Blocked · removed" — which is the same lie on the archive that
  // Blocked was on the board: the next reader tries to unblock them.
  const removed = { ...task, id: "removed-3", title: "Superseded finding", state: "blocked" as const, removed_at: 2 };
  vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/tasks/removed")) return Promise.resolve(ok([removed]));
    return Promise.resolve(ok([]));
  }));
  renderBoard({ tasks: [], onRestore: vi.fn() });

  fireEvent.click(await screen.findByText("Removed local work"));
  expect(screen.getByText(/Retired from Blocked/)).toBeInTheDocument();
});

test("keeps removed work recoverable when restoration fails", async () => {
  const removed = { ...task, id: "removed-2", title: "Try recovery again", removed_at: 2 };
  vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => Promise.resolve(ok(
    String(input).endsWith("/api/v1/tasks/removed") ? [removed] : [],
  ))));
  const onRestore = vi.fn().mockRejectedValue(new Error("recovery unavailable"));
  renderBoard({ tasks: [], onRestore });

  fireEvent.click(await screen.findByText("Removed local work"));
  fireEvent.click(screen.getByRole("button", { name: "Restore to board" }));

  await waitFor(() => expect(onRestore).toHaveBeenCalledWith(removed));
  await waitFor(() => expect(screen.getByRole("button", { name: "Restore to board" })).toBeEnabled());
  expect(screen.getByText(removed.title)).toBeInTheDocument();
  expect(screen.getByText(`“${removed.title}” could not be restored. It remains available here.`)).toBeInTheDocument();
});

test("distinguishes unavailable removed work from an empty recovery list", async () => {
  let attempts = 0;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/tasks/removed")) {
      attempts += 1;
      if (attempts === 1) return new Response("temporarily unavailable", { status: 502 });
      return ok([]);
    }
    return ok([]);
  }));
  renderBoard({ tasks: [] });

  expect(await screen.findByText("Removed local work could not be refreshed. No task was changed.")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Retry removed work" }));
  await waitFor(() => expect(screen.queryByText("Removed local work could not be refreshed. No task was changed.")).not.toBeInTheDocument());
});

test("warns when email source metadata cannot support reliable board filtering", async () => {
  let attempts = 0;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/integrations/email/task-links")) {
      attempts += 1;
      if (attempts === 1) return new Response("temporarily unavailable", { status: 502 });
      return ok([]);
    }
    return ok([]);
  }));
  renderBoard();

  expect(await screen.findByText(/email source filters may be incomplete/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Retry email details" }));
  await waitFor(() => expect(screen.queryByText(/email source filters may be incomplete/)).not.toBeInTheDocument());
});

test("creates Apiary work from Tasks instead of the supervisory Apiary view", async () => {
  const requests: Array<{ url: string; init?: RequestInit }> = [];
  vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    requests.push({ url, init });
    if (url.endsWith("/api/v1/tasks/email-sources")) return Promise.resolve(ok([]));
    if (url.endsWith("/api/v1/apiary/members")) return Promise.resolve(ok([
      { hive_id: "hive-1", hive_name: "Lead Hive", operator_id: "operator-1", operator_display_name: "Bea", role: "keeper", is_local: true },
      { hive_id: "hive-2", hive_name: "Clover Hive", operator_id: "operator-2", operator_display_name: "Cora", role: "member", is_local: false },
    ]));
    if (url.endsWith("/api/v1/apiary/tasks") && init?.method === "POST") {
      return Promise.resolve({ ...ok({ id: "apiary-task-1", apiary_id: "apiary-1", source: "swarm", title: "Coordinate release", description: "Across both Hives", priority: "high", state: "ready", home_node_id: null, home_hive_id: "hive-2", revision: 1, created_at: 1, updated_at: 1 }), status: 201 });
    }
    if (url.endsWith("/api/v1/apiary/tasks")) return Promise.resolve(ok([]));
    throw new Error(`Unexpected request: ${url}`);
  }));
  renderBoard({ tasks: [], hiveIdentity: keeperIdentity() });

  fireEvent.click(screen.getByRole("button", { name: "Write task" }));
  fireEvent.click(screen.getByRole("radio", { name: /Apiary/ }));
  fireEvent.change(screen.getByLabelText("Task title"), { target: { value: "  Coordinate release  " } });
  fireEvent.change(screen.getByLabelText(/Description/), { target: { value: "  Across both Hives  " } });
  fireEvent.change(composer().getByLabelText("Priority"), { target: { value: "high" } });
  await waitFor(() => expect(screen.getByLabelText(/Route to a Hive/)).toHaveTextContent("Clover Hive"));
  fireEvent.change(screen.getByLabelText(/Route to a Hive/), { target: { value: "hive-2" } });
  fireEvent.click(screen.getByRole("button", { name: "Create for Apiary" }));

  await waitFor(() => expect(requests.some(({ url, init }) => url.endsWith("/api/v1/apiary/tasks") && init?.method === "POST")).toBe(true));
  const request = requests.find(({ url, init }) => url.endsWith("/api/v1/apiary/tasks") && init?.method === "POST");
  expect(JSON.parse(String(request?.init?.body))).toEqual({ title: "Coordinate release", description: "Across both Hives", priority: "high", home_hive_id: "hive-2" });
});

test("keeps local tasks usable and retries a partial Apiary work refresh", async () => {
  let taskAttempts = 0;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/apiary/tasks")) {
      taskAttempts += 1;
      if (taskAttempts === 1) return new Response("keeper unavailable", { status: 502 });
      return ok([]);
    }
    if (url.endsWith("/api/v1/apiary/my-stewardship")) return ok(null);
    return ok([]);
  }));
  renderBoard({ hiveIdentity: memberIdentity() });

  expect(screen.getByRole("article", { name: task.title })).toBeInTheDocument();
  expect((await screen.findByText(/Shared Apiary work could not be fully refreshed/)).closest('[role="alert"]')).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Retry Apiary work" }));
  await waitFor(() => expect(screen.queryByText(/Shared Apiary work could not be fully refreshed/)).not.toBeInTheDocument());
  expect(taskAttempts).toBe(2);
});

test("lets a Member claim shared work from Tasks", async () => {
  const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/v1/tasks/email-sources")) return Promise.resolve(ok([]));
    if (url.endsWith("/api/v1/apiary/members")) return Promise.resolve(ok([{ hive_id: "hive-2", hive_name: "Clover Hive", operator_id: "operator-2", operator_display_name: "Cora", role: "member", is_local: true }]));
    if (url.endsWith("/api/v1/apiary/tasks/task-shared/claim") && init?.method === "POST") return Promise.resolve(ok({ command: { task_id: "task-shared" }, state: "queued" }));
    if (url.endsWith("/api/v1/apiary/tasks")) return Promise.resolve(ok([apiaryTask()]));
    if (url.endsWith("/api/v1/apiary/tasks/local-executions") || url.endsWith("/api/v1/apiary/task-outbox")) return Promise.resolve(ok([]));
    if (url.endsWith("/api/v1/apiary/my-stewardship")) return Promise.resolve(ok(null));
    throw new Error(`Unexpected request: ${url}`);
  });
  vi.stubGlobal("fetch", fetchMock);
  renderBoard({ tasks: [], hiveIdentity: memberIdentity() });

  fireEvent.click(await screen.findByRole("button", { name: "Claim for this Hive" }));

  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining("/tasks/task-shared/claim"), expect.objectContaining({ method: "POST" })));
});

test("routes owned Apiary work to a private worker from Tasks", async () => {
  const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/v1/tasks/email-sources")) return Promise.resolve(ok([]));
    if (url.endsWith("/api/v1/apiary/members")) return Promise.resolve(ok([{ hive_id: "hive-2", hive_name: "Clover Hive", operator_id: "operator-2", operator_display_name: "Cora", role: "member", is_local: true }]));
    if (url.endsWith("/api/v1/apiary/tasks/task-shared/local-execution") && init?.method === "POST") return Promise.resolve(ok({ apiary_task_id: "task-shared", local_task_id: "local-1", worker_id: worker.id, state: "ready", created_at: 2 }));
    if (url.endsWith("/api/v1/apiary/tasks")) return Promise.resolve(ok([{ ...apiaryTask(), home_hive_id: "hive-2", home_node_id: "node-2" }]));
    if (url.endsWith("/api/v1/apiary/tasks/local-executions") || url.endsWith("/api/v1/apiary/task-outbox")) return Promise.resolve(ok([]));
    if (url.endsWith("/api/v1/apiary/my-stewardship")) return Promise.resolve(ok(null));
    throw new Error(`Unexpected request: ${url}`);
  });
  vi.stubGlobal("fetch", fetchMock);
  const onOpenTask = vi.fn();
  renderBoard({ tasks: [], hiveIdentity: memberIdentity(), onOpenTask });

  fireEvent.change(await screen.findByRole("combobox", { name: "Worker for Prepare shared brief" }), { target: { value: worker.id } });
  fireEvent.click(screen.getByRole("button", { name: "Send to worker" }));

  await waitFor(() => expect(onOpenTask).toHaveBeenCalledWith("local-1"));
});

test.each(["ready", "blocked", "completed", "abandoned"])("owned %s Apiary task has an honest next step without repository workers", async (state) => {
  const fetchMock = vi.fn((input: RequestInfo | URL, _init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/v1/apiary/tasks")) return Promise.resolve(ok([{ ...apiaryTask(), state, home_hive_id: "hive-2", home_node_id: "node-2" }]));
    if (url.endsWith("/api/v1/apiary/my-stewardship")) return Promise.resolve(ok(null));
    return Promise.resolve(ok([]));
  });
  vi.stubGlobal("fetch", fetchMock);
  renderBoard({ tasks: [], workers: [{ ...worker, role: "queen" }], hiveIdentity: memberIdentity() });
  if (state === "completed" || state === "abandoned") {
    fireEvent.click(await screen.findByRole("button", { name: "Show closed shared work · 1" }));
    expect(screen.getByLabelText("Open shared tasks")).toHaveTextContent("0");
  }
  await screen.findByText("Prepare shared brief");
  expect(screen.queryByRole("button", { name: "Send to worker" })).not.toBeInTheDocument();
  if (state === "ready") {
    expect(screen.getByRole("link", { name: "Set up a worker" })).toHaveAttribute("href", "#settings-workers");
    expect(screen.getByText(/Your Hive keeps ownership while you set up/)).toBeInTheDocument();
  } else {
    expect(screen.queryByRole("link", { name: "Set up a worker" })).not.toBeInTheDocument();
    expect(screen.getByText(state === "blocked" ? "Worker routing becomes available when this task is Ready." : "Closed · retained in shared history.")).toBeInTheDocument();
  }
  expect(fetchMock.mock.calls.every(([, init]) => !init?.method || init.method === "GET")).toBe(true);
});

test("refreshes shared work on invalidation and ignores an older in-flight response", async () => {
  let resolveOld!: (response: ReturnType<typeof ok>) => void;
  let reads = 0;
  const fetchMock = vi.fn((input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/apiary/tasks")) {
      reads += 1;
      if (reads === 2) return new Promise<ReturnType<typeof ok>>((resolve) => { resolveOld = resolve; });
      return Promise.resolve(ok([{ ...apiaryTask(), state: reads === 1 ? "ready" : "abandoned" }]));
    }
    if (url.endsWith("/api/v1/apiary/my-stewardship")) return Promise.resolve(ok(null));
    return Promise.resolve(ok([]));
  });
  vi.stubGlobal("fetch", fetchMock);
  const { props, rerender } = renderBoard({ tasks: [], hiveIdentity: memberIdentity(), sharedWorkRefreshKey: "0" });
  await screen.findByRole("button", { name: "Claim for this Hive" });
  rerender(<Board {...props} sharedWorkRefreshKey="1" />);
  await waitFor(() => expect(reads).toBe(2));
  rerender(<Board {...props} sharedWorkRefreshKey="2" />);
  fireEvent.click(await screen.findByRole("button", { name: "Show closed shared work · 1" }));
  await screen.findByText("Closed · retained in shared history.");
  await act(async () => { resolveOld(ok([apiaryTask()])); });
  expect(screen.queryByRole("button", { name: "Claim for this Hive" })).not.toBeInTheDocument();
  expect(screen.getByText("Closed · retained in shared history.")).toBeInTheDocument();
});

test("keeps last-known shared work on refresh failure and can retry", async () => {
  let fail = false;
  vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => {
    const url = String(input);
    if (url.endsWith("/api/v1/apiary/tasks")) return fail ? Promise.reject(new Error("offline")) : Promise.resolve(ok([apiaryTask()]));
    if (url.endsWith("/api/v1/apiary/my-stewardship")) return Promise.resolve(ok(null));
    return Promise.resolve(ok([]));
  }));
  const { props, rerender } = renderBoard({ tasks: [], hiveIdentity: memberIdentity(), sharedWorkRefreshKey: "0" });
  await screen.findByText("Prepare shared brief");
  fail = true;
  rerender(<Board {...props} sharedWorkRefreshKey="1" />);
  await screen.findByRole("button", { name: "Retry Apiary work" });
  expect(screen.getByText("Prepare shared brief")).toBeInTheDocument();
  fail = false;
  fireEvent.click(screen.getByRole("button", { name: "Retry Apiary work" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Retry Apiary work" })).not.toBeInTheDocument());
});

test("lets a Steward route work from Tasks only to Hives in her scope", async () => {
  const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/api/v1/tasks/email-sources")) return Promise.resolve(ok([]));
    if (url.endsWith("/api/v1/apiary/members")) return Promise.resolve(ok([
      { hive_id: "hive-3", hive_name: "Fern Hive", operator_id: "operator-3", operator_display_name: "Faye", role: "member", is_local: false },
      { hive_id: "hive-4", hive_name: "Poppy Hive", operator_id: "operator-4", operator_display_name: "Pia", role: "member", is_local: false },
    ]));
    if (url.endsWith("/api/v1/apiary/my-stewardship")) return Promise.resolve(ok({ stewardship: { managed_hive_ids: ["hive-3"], capabilities: ["assign"] } }));
    if (url.endsWith("/api/v1/apiary/steward/tasks") && init?.method === "POST") return Promise.resolve(ok({ command: { id: "command-1" }, state: "queued" }));
    if (url.endsWith("/api/v1/apiary/tasks") || url.endsWith("/api/v1/apiary/tasks/local-executions") || url.endsWith("/api/v1/apiary/task-outbox")) return Promise.resolve(ok([]));
    throw new Error(`Unexpected request: ${url}`);
  });
  vi.stubGlobal("fetch", fetchMock);
  renderBoard({ tasks: [], hiveIdentity: memberIdentity() });

  fireEvent.click(screen.getByRole("button", { name: "Write task" }));
  await waitFor(() => expect(screen.getByRole("radio", { name: /Apiary/ })).toBeInTheDocument());
  fireEvent.click(screen.getByRole("radio", { name: /Apiary/ }));
  fireEvent.change(screen.getByLabelText("Task title"), { target: { value: "Restore shared service" } });
  expect(screen.getByLabelText(/Route to a Hive/)).toHaveTextContent("Fern Hive");
  expect(screen.getByLabelText(/Route to a Hive/)).not.toHaveTextContent("Poppy Hive");
  fireEvent.change(screen.getByLabelText(/Route to a Hive/), { target: { value: "hive-3" } });
  fireEvent.click(screen.getByRole("button", { name: "Route through Keeper" }));

  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining("/apiary/steward/tasks"), expect.objectContaining({ method: "POST" })));
});

test("keeps worker ownership visible while the assigned worker is sleeping", () => {
  const sameWorkspace = { ...worker, id: "worker-2", name: "Poppy" };
  renderBoard({
    tasks: [{ ...task, state: "ready", assigned_worker_id: worker.id }],
    workers: [sameWorkspace, worker],
  });

  const card = screen.getByRole("article", { name: task.title });
  expect(within(card).getByText("Assigned", { selector: ".task-state" })).toBeInTheDocument();
  expect(within(card).queryByText("In progress", { selector: ".task-state" })).not.toBeInTheDocument();
  expect(within(card).getByText("Daisy")).toBeInTheDocument();
  expect(within(card).getByRole("combobox", { name: /Assign Swarm worker/ })).toHaveValue(worker.id);
});

test("lets the operator return assigned work to the unassigned queue", () => {
  const assigned = { ...task, state: "ready" as const, assigned_worker_id: worker.id };
  const onAssign = vi.fn().mockResolvedValue(undefined);
  renderBoard({ tasks: [assigned], onAssign });

  fireEvent.change(screen.getByRole("combobox", { name: /Assign Swarm worker/ }), { target: { value: "" } });

  expect(onAssign).toHaveBeenCalledWith(assigned, "");
});

test("does not infer assignment merely because a worker owns the repository", () => {
  renderBoard({ tasks: [{ ...task, state: "ready", assigned_worker_id: null }] });

  const card = screen.getByRole("article", { name: task.title });
  expect(within(card).getByText("Unassigned", { selector: ".task-owner" })).toBeInTheDocument();
  expect(within(card).getByRole("combobox", { name: /Assign Swarm worker/ })).toHaveValue("");
});

test("shares Jira project navigation and manual sync with the board controls", () => {
  const onJiraSync = vi.fn();
  renderBoard({
    projects: [{ key: "WWD", name: "Website Development", url: "https://jira.example.test/issues/?jql=project" }],
    onJiraSync,
  });

  expect(screen.getByRole("link", { name: "Open Website Development in Jira" })).toHaveAttribute("href", "https://jira.example.test/issues/?jql=project");
  expect(screen.getByText(/Jira refreshes every minute/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Sync now" }));
  expect(onJiraSync).toHaveBeenCalledOnce();
});

test("distinguishes assigned work from work that has started", () => {
  const assignedReady = { ...task, state: "ready" as const, assigned_worker_id: worker.id };
  const active = { ...assignedReady, id: "task-2", title: "Actively implement reload", state: "active" as const };
  renderBoard({ tasks: [assignedReady, active] });

  expect(openCard(assignedReady).getByText("Assigned", { selector: ".task-state" })).toBeInTheDocument();
  expect(openCard(active).getByText("In progress", { selector: ".task-state" })).toBeInTheDocument();
});

test("records verification evidence before review work can be completed", async () => {
  const reviewTask = { ...task, state: "review" as const, assigned_worker_id: worker.id };
  const onTransition = vi.fn().mockResolvedValue(undefined);
  renderBoard({ tasks: [reviewTask], onTransition });

  fireEvent.click(screen.getByRole("button", { name: "Finish review" }));
  const form = screen.getByRole("form", { name: `Complete ${reviewTask.title}` });
  const complete = within(form).getByRole("button", { name: "Complete task" });
  expect(complete).toBeDisabled();
  expect(within(form).getByText("This becomes part of the durable task history.")).toBeInTheDocument();

  fireEvent.change(within(form).getByLabelText("Completion evidence"), {
    target: { value: "Desktop and Android recovery verified; release 42 is live." },
  });
  fireEvent.click(complete);

  await waitFor(() => expect(onTransition).toHaveBeenCalledWith(
    reviewTask,
    "completed",
    "Desktop and Android recovery verified; release 42 is live.",
  ));
});

test("keeps Jira identity and remote status visible while routing work", () => {
  const onRetryJira = vi.fn();
  renderBoard({
    tasks: [{ ...task, state: "ready", assigned_worker_id: worker.id }],
    jiraTaskLinks: [{
      issue_id: "20001", issue_key: "WEB-42", issue_url: "https://jira.example.test/browse/WEB-42", binding_id: "binding-1",
      project_key: "WEB", project_name: "Website Services", task_id: task.id,
      jira_status_id: "1", jira_status_name: "To Do",
      jira_assignee_account_id: "account-1", jira_assignee_name: "Bradford",
      remote_updated_at: "2026-08-13T13:00:00Z", last_synced_at: 1, outbound_state: "conflict",
    }],
    onRetryJira,
  });

  const card = screen.getByRole("article", { name: task.title });
  expect(within(card).getByLabelText("Jira issue WEB-42")).toHaveTextContent("Website Services");
  expect(within(card).getByLabelText("Jira issue WEB-42")).toHaveTextContent("To Do");
  expect(within(card).getByLabelText("Jira issue WEB-42")).toHaveTextContent("Bradford");
  expect(within(card).getByLabelText("Jira issue WEB-42")).toHaveTextContent("Jira changed — review before retry");
  expect(within(card).getByText("Jira changed — review before retry")).toHaveAttribute(
    "title",
    "Jira changed or rejected a Swarm update. Its current status is shown above; retry only if Swarm should replace it.",
  );
  fireEvent.click(within(card).getByRole("button", { name: "Retry Swarm update" }));
  expect(onRetryJira).toHaveBeenCalledWith(expect.objectContaining({ id: task.id }));
  expect(within(card).getByRole("link", { name: /WEB-42/ })).toHaveAttribute("href", "https://jira.example.test/browse/WEB-42");
  const swarmDetails = within(card).getByRole("region", { name: "Swarm details" });
  expect(within(swarmDetails).getByText("Status")).toBeInTheDocument();
  expect(within(swarmDetails).getByText("Priority")).toBeInTheDocument();
  expect(within(card).getByText("Swarm worker")).toBeInTheDocument();
  const jiraDetails = within(card).getByRole("region", { name: "Jira issue WEB-42" });
  expect(within(jiraDetails).getByText("Issue")).toBeInTheDocument();
  expect(within(jiraDetails).getByText("Project")).toBeInTheDocument();
  expect(within(jiraDetails).getByText("Status")).toBeInTheDocument();
  expect(within(jiraDetails).getByText("Assignee")).toBeInTheDocument();
  expect(within(card).getByText("Assigned", { selector: ".task-state" })).toBeInTheDocument();
});

test("bounds linked image downloads, shows ready previews and cancels on close", async () => {
  const createObjectURL = vi.fn().mockReturnValue("blob:ready-preview");
  const revokeObjectURL = vi.fn();
  Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createObjectURL });
  Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeObjectURL });
  const pending: Array<{ signal: AbortSignal; resolve: (response: Response) => void }> = [];
  vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
    if (url.endsWith("/detail")) return Promise.resolve(new Response(JSON.stringify({
      summary: task.title, description: task.description,
      attachments: Array.from({ length: 8 }, (_, index) => ({
        id: `image-${index}`, filename: `evidence-${index}.png`, media_type: "image/png", byte_size: 128, is_image: true,
      })),
    }), { status: 200 }));
    if (url.includes("/attachments/")) return new Promise<Response>((resolve) => {
      pending.push({ signal: init!.signal as AbortSignal, resolve });
    });
    return Promise.resolve(new Response("[]", { status: 200 }));
  }));
  const { props, rerender } = renderBoard({ jiraTaskLinks: [jiraTaskLink] });
  fireEvent.click(screen.getByRole("button", { name: "Full view" }));
  await waitFor(() => expect(pending).toHaveLength(3));
  rerender(<Board {...props} jiraTaskLinks={[{ ...jiraTaskLink }]} workers={[{ ...worker }]} />);
  expect(pending).toHaveLength(3);
  expect(pending.every(({ signal }) => !signal.aborted)).toBe(true);
  // The second image finishes first; it need not wait for the first or last.
  pending[1].resolve(new Response(new Blob(["image"], { type: "image/png" })));
  expect(await screen.findByRole("img", { name: "evidence-1.png" })).toBeVisible();
  await waitFor(() => expect(pending).toHaveLength(4));
  const dialog = screen.getByRole("dialog", { name: "Review and edit task" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  expect(pending.every(({ signal }) => signal.aborted)).toBe(true);
  expect(revokeObjectURL).toHaveBeenCalledWith("blob:ready-preview");
  // A transport ignoring abort still must not publish or start queued reads.
  await act(async () => {
    for (const request of pending) request.resolve(new Response(new Blob(["late"])));
  });
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(pending).toHaveLength(4);
  expect(createObjectURL).toHaveBeenCalledTimes(1);
});

test("cancels linked detail discovery before any attachment starts", async () => {
  let detailSignal: AbortSignal | undefined;
  let finishDetail!: (response: Response) => void;
  const fetcher = vi.fn((url: string, init?: RequestInit) => {
    if (url.endsWith("/detail")) {
      detailSignal = init!.signal as AbortSignal;
      return new Promise<Response>((resolve) => { finishDetail = resolve; });
    }
    return Promise.resolve(new Response("[]", { status: 200 }));
  });
  vi.stubGlobal("fetch", fetcher);
  renderBoard({ jiraTaskLinks: [jiraTaskLink] });
  fireEvent.click(screen.getByRole("button", { name: "Full view" }));
  const dialog = screen.getByRole("dialog", { name: "Review and edit task" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  expect(detailSignal?.aborted).toBe(true);
  await act(async () => {
    finishDetail(new Response(JSON.stringify({ summary: task.title, description: "late", attachments: [
      { id: "late-image", filename: "late.png", media_type: "image/png", byte_size: 1, is_image: true },
    ] })));
  });
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(fetcher.mock.calls.some(([url]) => url.includes("/attachments/"))).toBe(false);
});

test("opens an editable task detail with Jira description and image on double click", async () => {
  const createObjectURL = vi.fn().mockReturnValue("blob:jira-image");
  const revokeObjectURL = vi.fn();
  Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createObjectURL });
  Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeObjectURL });
  vi.stubGlobal("fetch", vi.fn().mockImplementation((url: string) => {
    if (url.endsWith("/detail")) {
      return Promise.resolve(new Response(JSON.stringify({
        summary: task.title,
        description: "Full Jira description\nwith the missing screenshot.",
        attachments: [{ id: "attachment-1", filename: "evidence.png", media_type: "image/png", byte_size: 128, is_image: true }],
      }), { status: 200, headers: { "Content-Type": "application/json" } }));
    }
    return Promise.resolve(new Response(new Blob(["image"], { type: "image/png" }), { status: 200 }));
  }));
  renderBoard({ jiraTaskLinks: [jiraTaskLink] });

  fireEvent.doubleClick(screen.getByRole("article", { name: task.title }));

  const dialog = await screen.findByRole("dialog", { name: "Review and edit task" });
  expect(within(dialog).getByLabelText("Title")).toHaveValue(task.title);
  expect(within(dialog).getByLabelText("Work brief")).toHaveValue(task.description);
  expect(within(dialog).getByText(/Full Jira description/)).toBeInTheDocument();
  const image = await within(dialog).findByRole("img", { name: "evidence.png" });
  expect(image).toHaveAttribute("src", "blob:jira-image");
  expect(within(dialog).getByRole("link", { name: "Open in Jira" })).toHaveAttribute("href", jiraTaskLink.issue_url);
  const save = within(dialog).getByRole("button", { name: "Save changes" });
  expect(save.closest("footer")).toBe(dialog.querySelector("footer"));
  fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  await waitFor(() => expect(revokeObjectURL).toHaveBeenCalledWith("blob:jira-image"));
});

test("makes a partial Jira image failure visible and retryable", async () => {
  // Keyed on whether the operator has retried, not on how many times the
  // component happened to fetch. Counting calls made this test race: a second
  // fetch before the assertion would recover the image and the failure state
  // under test would never appear.
  let imagesRecovered = false;
  Object.defineProperty(URL, "createObjectURL", { configurable: true, value: vi.fn().mockReturnValue("blob:recovered-image") });
  Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: vi.fn() });
  vi.stubGlobal("fetch", vi.fn().mockImplementation((url: string) => {
    if (url.endsWith("/detail")) {
      return Promise.resolve(new Response(JSON.stringify({
        summary: task.title,
        description: "The screenshot carries the reproduction details.",
        attachments: [{ id: "attachment-1", filename: "evidence.png", media_type: "image/png", byte_size: 128, is_image: true }],
      }), { status: 200, headers: { "Content-Type": "application/json" } }));
    }
    if (url.includes("/attachments/")) {
      return imagesRecovered
        ? Promise.resolve(new Response(new Blob(["image"], { type: "image/png" }), { status: 200 }))
        : Promise.resolve(new Response("temporary failure", { status: 502 }));
    }
    return Promise.resolve(new Response("[]", { status: 200, headers: { "Content-Type": "application/json" } }));
  }));
  renderBoard({ jiraTaskLinks: [jiraTaskLink] });

  fireEvent.doubleClick(screen.getByRole("article", { name: task.title }));
  const dialog = await screen.findByRole("dialog", { name: "Review and edit task" });
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("1 linked image could not be loaded");
  // Scoped to the attachment list: once the retry succeeds the same filename
  // also captions the recovered image, and an unscoped query then matches both.
  expect(within(within(dialog).getByRole("list", { name: "Attachments" })).getByText("evidence.png")).toBeInTheDocument();
  imagesRecovered = true;
  fireEvent.click(within(dialog).getByRole("button", { name: "Retry images" }));
  expect(await within(dialog).findByRole("img", { name: "evidence.png" })).toHaveAttribute("src", "blob:recovered-image");
  expect(within(dialog).queryByText(/linked image could not be loaded/)).not.toBeInTheDocument();
});

test("keeps edit explicit and ignores double clicks on interactive task controls", () => {
  renderBoard({ jiraTaskLinks: [jiraTaskLink] });
  const card = screen.getByRole("article", { name: task.title });

  const edit = within(card).getByRole("button", { name: "Full view" });
  fireEvent.doubleClick(edit);
  expect(screen.queryByRole("dialog", { name: "Review and edit task" })).not.toBeInTheDocument();
  fireEvent.click(edit);
  expect(screen.getByRole("dialog", { name: "Review and edit task" })).toBeInTheDocument();
});

test("confirms safe Jira removal without implying that Jira will be deleted", async () => {
  const onRemove = vi.fn().mockResolvedValue(undefined);
  renderBoard({ jiraTaskLinks: [jiraTaskLink], onRemove });

  fireEvent.doubleClick(screen.getByRole("article", { name: task.title }));
  const dialog = screen.getByRole("dialog", { name: "Review and edit task" });
  const remove = within(dialog).getByRole("button", { name: "Remove from Hive" });
  expect(remove).toHaveClass("secondary-button", "danger-text");
  fireEvent.click(remove);

  expect(within(dialog).getByText("The Jira issue will not be deleted or changed. Its source link and Swarm audit history stay retained.")).toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: "Remove from Hive" }));
  await waitFor(() => expect(onRemove).toHaveBeenCalledWith(task));
});

test("reads and posts Jira discussion without leaving the task", async () => {
  const onFetchJiraComments = vi.fn().mockResolvedValue([{
    id: "comment-1", author_name: "Bea", body: "Ready for review",
    created_at: "2026-08-13T13:00:00Z", updated_at: "2026-08-13T13:00:00Z",
  }]);
  const onAddJiraComment = vi.fn().mockResolvedValue({ state: "delivered" });
  renderBoard({
    jiraTaskLinks: [{
      issue_id: "20001", issue_key: "WEB-42", issue_url: "https://jira.example.test/browse/WEB-42", binding_id: "binding-1",
      project_key: "WEB", project_name: "Website Services", task_id: task.id,
      jira_status_id: "1", jira_status_name: "To Do", jira_assignee_account_id: "account-1", jira_assignee_name: "Bradford",
      remote_updated_at: "2026-08-13T13:00:00Z", last_synced_at: 1, outbound_state: null,
    }],
    onFetchJiraComments,
    onAddJiraComment,
  });

  fireEvent.click(screen.getByRole("button", { name: "Discussion" }));
  const discussion = await screen.findByRole("region", { name: "Jira discussion for WEB-42" });
  expect(await within(discussion).findByText("Ready for review")).toBeInTheDocument();
  fireEvent.change(within(discussion).getByLabelText("Add an update"), { target: { value: "Shipped cleanly" } });
  fireEvent.click(within(discussion).getByRole("button", { name: "Share to Jira" }));
  await waitFor(() => expect(onAddJiraComment).toHaveBeenCalledWith(task.id, "Shipped cleanly", false));
  expect(within(discussion).getByText("Shared to Jira.")).toBeInTheDocument();
  expect(onFetchJiraComments).toHaveBeenCalledTimes(2);
});

test("opens the assigned running worker directly from her task", () => {
  const onOpenWorker = vi.fn();
  const runningWorker = { ...worker, active_session_id: "session-1", running: true };
  renderBoard({
    tasks: [{ ...task, assigned_worker_id: worker.id, assigned_session_id: "session-1" }],
    sessions: [{ session_id: "session-1", running: true }],
    workers: [runningWorker],
    onOpenWorker,
  });

  fireEvent.click(screen.getByRole("button", { name: "Daisy" }));
  expect(onOpenWorker).toHaveBeenCalledWith("session-1");
});

test("opens task details from a focusable title without changing work", () => {
  const { props } = renderBoard();
  const title = within(screen.getByRole("heading", { name: task.title })).getByRole("button", { name: task.title });
  expect(title.tabIndex).toBe(0);
  title.focus();
  fireEvent.click(title);
  const dialog = screen.getByRole("dialog", { name: "Review and edit task" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(title).toHaveFocus();
  expect(props.onUpdate).not.toHaveBeenCalled();
  expect(props.onTransition).not.toHaveBeenCalled();
  expect(props.onAssign).not.toHaveBeenCalled();
  expect(props.onStartWorker).not.toHaveBeenCalled();
});

test("edits task details and retains a failed form for retry", async () => {
  const onUpdate = vi.fn().mockRejectedValue(new Error("offline"));
  renderBoard({ onUpdate });

  fireEvent.click(screen.getByRole("button", { name: "Full view" }));
  const dialog = screen.getByRole("dialog", { name: "Review and edit task" });
  fireEvent.change(within(dialog).getByLabelText("Title"), { target: { value: "Make every reload stable" } });
  fireEvent.change(within(dialog).getByLabelText("Priority"), { target: { value: "urgent" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));

  await waitFor(() => expect(onUpdate).toHaveBeenCalledWith(task, {
    title: "Make every reload stable",
    description: task.description,
    operator_instruction: task.operator_instruction,
    priority: "urgent",
  }));
  expect(screen.getByRole("dialog", { name: "Review and edit task" })).toBeInTheDocument();
});

test("loads task history only when the operator opens it", async () => {
  const onFetchActivity = vi.fn().mockResolvedValue({
    events: [
      { sequence: 1, task_id: task.id, kind: "created", from_state: null, to_state: "draft", note: "", occurred_at: 1_700_000_000 },
      { sequence: 2, task_id: task.id, kind: "state_changed", from_state: "draft", to_state: "ready", note: "Ready for Petal.", occurred_at: 1_700_000_060 },
    ],
    truncated: true,
  });
  renderBoard({ onFetchActivity });

  expect(onFetchActivity).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Show history" }));

  await waitFor(() => expect(onFetchActivity).toHaveBeenCalledWith(task.id, expect.any(AbortSignal), undefined));
  expect(screen.getByRole("region", { name: "Task history" })).toHaveTextContent("Task created");
  expect(screen.getByRole("region", { name: "Task history" })).toHaveTextContent("Draft → Ready");
  expect(screen.getByRole("region", { name: "Task history" })).toHaveTextContent("Showing the latest activity.");
});

test("older history retries its cursor, returns to latest, and reopens at latest", async () => {
  const page = (sequence: number, note: string, truncated = false): TaskActivityPage => ({
    events: [{ sequence, task_id: task.id, kind: "details_updated", from_state: null,
      to_state: null, note, occurred_at: 1_700_000_000, actor_kind: "system", actor_id: null }], truncated,
  });
  const onFetchActivity = vi.fn().mockResolvedValueOnce(page(31, "Newest handoff", true))
    .mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValueOnce(page(1, "Original handoff"))
    .mockResolvedValueOnce(page(32, "New arrival", true))
    .mockResolvedValueOnce(page(1, "Original handoff"))
    .mockResolvedValueOnce(page(33, "Latest on reopen"));
  const { props } = renderBoard({ onFetchActivity });
  const toggle = (name: string) => {
    fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
    fireEvent.click(screen.getByRole("menuitem", { name }));
  };
  toggle("Show history");
  await screen.findByText("Newest handoff");
  fireEvent.click(screen.getByRole("button", { name: "Older activity" }));
  await screen.findByText("History is unavailable.");
  expect(screen.getByRole("button", { name: "Latest activity" })).toBeEnabled();
  fireEvent.click(within(screen.getByRole("region", { name: "Task history" })).getByRole("button", { name: "Retry" }));
  await screen.findByText("Original handoff");
  expect(onFetchActivity).toHaveBeenNthCalledWith(2, task.id, expect.any(AbortSignal), 31);
  expect(onFetchActivity).toHaveBeenNthCalledWith(3, task.id, expect.any(AbortSignal), 31);
  expect(screen.queryByText("Newest handoff")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Older activity" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Latest activity" }));
  await screen.findByText("New arrival");
  fireEvent.click(screen.getByRole("button", { name: "Older activity" }));
  await screen.findByText("Original handoff");
  toggle("Hide history");
  toggle("Show history");
  await screen.findByText("Latest on reopen");
  expect(onFetchActivity).toHaveBeenLastCalledWith(task.id, expect.any(AbortSignal), undefined);
  expect(props.onUpdate).not.toHaveBeenCalled();
  expect(props.onTransition).not.toHaveBeenCalled();
});

test("a late older-history reply cannot replace latest after returning", async () => {
  const event = { sequence: 31, task_id: task.id, kind: "details_updated" as const,
    from_state: null, to_state: null, note: "Latest handoff", occurred_at: 1,
    actor_kind: "system" as const, actor_id: null };
  let finish!: (page: TaskActivityPage) => void;
  let olderSignal: AbortSignal | undefined;
  const onFetchActivity = vi.fn((_id: string, signal?: AbortSignal, before?: number) => {
    if (before !== undefined) { olderSignal = signal; return new Promise<TaskActivityPage>((resolve) => { finish = resolve; }); }
    return Promise.resolve({ events: [event], truncated: true });
  });
  renderBoard({ onFetchActivity });
  fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Show history" }));
  await screen.findByText("Latest handoff");
  fireEvent.click(screen.getByRole("button", { name: "Older activity" }));
  await waitFor(() => expect(olderSignal).toBeDefined());
  fireEvent.click(screen.getByRole("button", { name: "Latest activity" }));
  await screen.findByText("Latest handoff");
  expect(olderSignal?.aborted).toBe(true);
  await act(async () => finish({ events: [{ ...event, sequence: 1, note: "Late old handoff" }], truncated: false }));
  expect(screen.queryByText("Late old handoff")).not.toBeInTheDocument();
});

test("reopened history cannot be overwritten by the previous read", async () => {
  const reads: { signal?: AbortSignal; resolve: (page: TaskActivityPage) => void }[] = [];
  const onFetchActivity = vi.fn((_id: string, signal?: AbortSignal) => new Promise<TaskActivityPage>((resolve) => reads.push({ signal, resolve })));
  renderBoard({ onFetchActivity });
  const toggle = (name: string) => {
    fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
    fireEvent.click(screen.getByRole("menuitem", { name }));
  };
  toggle("Show history");
  await waitFor(() => expect(reads).toHaveLength(1));
  toggle("Hide history");
  toggle("Show history");
  await waitFor(() => expect(reads).toHaveLength(2));
  const page = (note: string): TaskActivityPage => ({ events: [{ sequence: 1,
    task_id: task.id, kind: "details_updated", from_state: null, to_state: null,
    note, occurred_at: 1_700_000_000, actor_kind: "system", actor_id: null }], truncated: false });
  await act(async () => reads[1].resolve(page("Current handoff")));
  expect(screen.getByRole("region", { name: "Task history" })).toHaveTextContent("Current handoff");
  await act(async () => reads[0].resolve(page("Obsolete handoff")));
  expect(screen.getByRole("region", { name: "Task history" })).toHaveTextContent("Current handoff");
  expect(screen.getByRole("region", { name: "Task history" })).not.toHaveTextContent("Obsolete handoff");
  expect(reads[0].signal?.aborted).toBe(true);
  cleanup();
  expect(reads[1].signal?.aborted).toBe(false); // The successful request already finished.
});

test("failed history remains retryable without changing the task", async () => {
  const onFetchActivity = vi.fn().mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValueOnce({ events: [], truncated: false });
  const { props } = renderBoard({ onFetchActivity });
  fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Show history" }));
  await screen.findByText("History is unavailable.");
  fireEvent.click(within(screen.getByRole("region", { name: "Task history" })).getByRole("button", { name: "Retry" }));
  await screen.findByText("No history recorded.");
  expect(onFetchActivity).toHaveBeenCalledTimes(2);
  expect(props.onUpdate).not.toHaveBeenCalled();
  expect(props.onTransition).not.toHaveBeenCalled();
});

test("leaving the task board cancels an unfinished history read", async () => {
  let signal: AbortSignal | undefined;
  let finish!: (page: TaskActivityPage) => void;
  const onFetchActivity = vi.fn((_id: string, ownerSignal?: AbortSignal) => {
    signal = ownerSignal;
    return new Promise<TaskActivityPage>((resolve) => { finish = resolve; });
  });
  const { unmount } = renderBoard({ onFetchActivity });
  fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Show history" }));
  await waitFor(() => expect(onFetchActivity).toHaveBeenCalledTimes(1));
  unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => finish({ events: [], truncated: false }));
});

test("a worker, source or project filter turns reordering off, though every row still shows", () => {
  // Both tasks match every filter below, so each row is on screen and the
  // only thing a filter changes is whether the queue may be reordered.
  const first = { ...task, state: "draft" as const, assigned_worker_id: worker.id };
  const second = { ...first, id: "task-2", title: "Second task", position: 1 };
  const links = [jiraTaskLink, { ...jiraTaskLink, issue_id: "20002", issue_key: "WEB-43", task_id: second.id }];
  const drafts = { ...DEFAULT_TASK_VIEW, tab: "draft" as const, sort: "queue" as const, open: first.id };
  const unfiltered = renderBoard({ tasks: [first, second], jiraTaskLinks: links, view: drafts });
  expect(rowOf(first)).toHaveAttribute("draggable", "true");
  expect(screen.getByRole("article", { name: first.title })).toHaveAttribute("draggable", "true");
  unfiltered.unmount();
  for (const filter of [{ worker: worker.id }, { source: "jira" as const }, { project: "WEB" }]) {
    const { unmount } = renderBoard({ tasks: [first, second], jiraTaskLinks: links, view: { ...drafts, ...filter } });
    const card = screen.getByRole("article", { name: first.title });
    expect(rowOf(second)).toBeInTheDocument();
    expect(rowOf(first)).toHaveAttribute("draggable", "false");
    expect(card).toHaveAttribute("draggable", "false");
    fireEvent.contextMenu(card);
    expect(screen.getByRole("menuitem", { name: "Move later" })).toBeDisabled();
    unmount();
  }
});

test("the search box promises only what search matches", () => {
  // The matcher checks title, description, Jira key and project name; it
  // never matched an email address, so the box no longer offers one.
  renderBoard();
  expect(screen.getByLabelText("Find a task")).toHaveAttribute("placeholder", "Find a task by title, description, Jira key, or project");
});

test("a search points at the state its task is in, and the filters clear in one press", () => {
  const onViewChange = vi.fn();
  const ready = { ...task, state: "ready" as const, title: "Mend the fence" };
  const draft = { ...task, id: "task-2", state: "draft" as const, title: "Paint the shed" };
  const { rerender, props } = renderBoard({ tasks: [ready, draft], view: { ...DEFAULT_TASK_VIEW, tab: "ready" }, onViewChange });
  const work = within(screen.getByRole("region", { name: "Open work" }));
  expect(work.queryByRole("button", { name: "Clear filters" })).not.toBeInTheDocument();
  fireEvent.change(work.getByLabelText("Find a task"), { target: { value: "shed" } });
  expect(onViewChange).toHaveBeenCalledWith({ text: "shed" });

  rerender(<Board {...props} view={{ ...DEFAULT_TASK_VIEW, tab: "ready", text: "shed" }} />);
  fireEvent.click(work.getByRole("button", { name: "Draft (1)" }));
  expect(onViewChange).toHaveBeenLastCalledWith({ tab: "draft", open: null });
  fireEvent.click(work.getByRole("button", { name: "Clear filters" }));
  expect(onViewChange).toHaveBeenLastCalledWith(expect.objectContaining({ text: "", repository: "all", worker: "all", part: "all" }));
});

test("moves open tasks with keyboard-accessible ordering controls", () => {
  // Drafts in queue order. Ready work has its own order (ADR 0262), below.
  const ready = { ...task, state: "draft" as const };
  const second = { ...ready, id: "task-2", title: "Second task", position: 1 };
  const onReorder = vi.fn().mockResolvedValue(undefined);
  renderBoard({ tasks: [second, ready], onReorder, view: { ...DEFAULT_TASK_VIEW, tab: "draft", sort: "queue", open: ready.id } });

  fireEvent.contextMenu(screen.getByRole("article", { name: ready.title }));
  expect(screen.getByRole("menu", { name: `${ready.title} actions` })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("menuitem", { name: "Move later" }));

  expect(onReorder).toHaveBeenCalledWith([second.id, ready.id]);
  expect(screen.queryByRole("menu", { name: `${ready.title} actions` })).not.toBeInTheDocument();

  onReorder.mockClear();
  const dataTransfer = { effectAllowed: "none", setData: vi.fn() };
  fireEvent.dragStart(rowOf(second), { dataTransfer });
  fireEvent.dragOver(rowOf(ready), { dataTransfer });
  expect(rowOf(ready)).toHaveClass("drop-target");
  fireEvent.drop(rowOf(ready), { dataTransfer });
  expect(onReorder).toHaveBeenCalledWith([second.id, ready.id]);
});

/** A Ready task the server ranked: its place on the board and in its queue. */
const ranked = (id: string, title: string, place: number, queuePlace: number, overrides: Partial<Task> = {}): Task => ({
  ...task, id, title, state: "ready", assigned_worker_id: worker.id, position: 90 - place,
  ready_order: { place, queue_place: queuePlace, tier: "normal", frees: 0, placed_by: null, reason: "normal priority" },
  ...overrides,
});

test("Ready work is listed by its place, and moves only within its own queue (ADR 0262)", () => {
  const first = ranked("first", "First", 1, 1);
  const other = ranked("other", "Another queue", 2, 1, { assigned_worker_id: null });
  const second = ranked("second", "Second", 3, 2);
  // Waits on something, so it has no place and cannot be moved.
  const held = ranked("held", "Held", 4, 3, { ready_order: null, position: 0 });
  const onPlace = vi.fn().mockResolvedValue(undefined);
  const onReorder = vi.fn().mockResolvedValue(undefined);
  // A move names the task it goes above, so a filter does not stop it.
  renderBoard({ tasks: [held, second, other, first], onPlace, onReorder, view: { ...DEFAULT_TASK_VIEW, priority: task.priority } });
  expect(rowTitles()).toEqual(["First", "Another queue", "Second", "Held"]);
  expect(rowOf(held)).toHaveAttribute("draggable", "false");

  const dataTransfer = { effectAllowed: "none", setData: vi.fn() };
  fireEvent.dragStart(rowOf(second), { dataTransfer });
  fireEvent.dragOver(rowOf(other), { dataTransfer });
  expect(rowOf(other)).not.toHaveClass("drop-target");
  fireEvent.drop(rowOf(other), { dataTransfer });
  expect(onPlace).not.toHaveBeenCalled();
  fireEvent.dragOver(rowOf(first), { dataTransfer });
  expect(rowOf(first)).toHaveClass("drop-target");
  fireEvent.drop(rowOf(first), { dataTransfer });
  expect(onPlace).toHaveBeenCalledExactlyOnceWith("second", "first");
  expect(onReorder).not.toHaveBeenCalled();
});

test("a Ready card moves by one, goes first, and gives its place back to the ranking", () => {
  const first = ranked("first", "First", 1, 1);
  const second = ranked("second", "Second", 2, 2, { ready_order: { place: 2, queue_place: 2, tier: "placed", frees: 0, placed_by: "queen", reason: "placed by Queen" } });
  const onPlace = vi.fn().mockResolvedValue(undefined);
  const onClearPlace = vi.fn().mockResolvedValue(undefined);
  renderBoard({ tasks: [first, second], onPlace, onClearPlace, view: { ...DEFAULT_TASK_VIEW, open: "second" } });
  const choose = (name: string) => {
    fireEvent.contextMenu(screen.getByRole("article", { name: "Second" }));
    fireEvent.click(screen.getByRole("menuitem", { name }));
  };
  choose("Move earlier");
  expect(onPlace).toHaveBeenLastCalledWith("second", "first");
  choose("Put first in its queue");
  expect(onPlace).toHaveBeenLastCalledWith("second");
  choose("Let Swarm decide its place");
  expect(onClearPlace).toHaveBeenCalledExactlyOnceWith("second");
  fireEvent.contextMenu(screen.getByRole("article", { name: "Second" }));
  expect(screen.getByRole("menuitem", { name: "Move later" })).toBeDisabled();
});

test("a tab whose own order is not the queue's does not reorder until queue order is chosen", () => {
  // Drafts read newest first, so a move among them has no meaning there.
  const second = { ...task, id: "task-2", title: "Second task", position: 1, created_at: 2 };
  const onReorder = vi.fn().mockResolvedValue(undefined);
  const { props, rerender } = renderBoard({ tasks: [second, task], onReorder, view: { ...DEFAULT_TASK_VIEW, tab: "draft" } });
  expect(rowTitles()).toEqual(["Second task", task.title]);
  expect(rowOf(task)).toHaveAttribute("draggable", "false");
  rerender(<Board {...props} view={{ ...DEFAULT_TASK_VIEW, tab: "draft", sort: "queue" }} />);
  expect(rowTitles()).toEqual([task.title, "Second task"]);
  expect(rowOf(task)).toHaveAttribute("draggable", "true");
});

test("blocked work has a Blocked tab and a Scheduled tab, and a move in Ready keeps their places (ADR 0210, 0211)", () => {
  const first = ranked("first", "First", 1, 1);
  const waits = { ...task, id: "waits", title: "Needs the operator", state: "blocked" as const, lane: "blocked" as const, next_move_owner: "operator" as const, position: 1,
    wait: { kind: "operator_action" as const, needs: "sign in to the portal", party: null, resume_at: null, done_at: null, cleared: false } };
  const review = { ...task, id: "review", title: "Store review", state: "blocked" as const, lane: "scheduled" as const, next_move_owner: "blocked" as const, position: 2,
    wait: { kind: "outside" as const, needs: "the build approved", party: "App Review", resume_at: 1_800_000_000, done_at: null, cleared: false } };
  const last = ranked("last", "Last", 2, 2);
  const onReorder = vi.fn().mockResolvedValue(undefined);
  const onPlace = vi.fn().mockResolvedValue(undefined);
  const onOpenNeedsYou = vi.fn();
  renderBoard({ tasks: [first, waits, review, last], onReorder, onPlace, onOpenNeedsYou });
  const tab = (name: string) => screen.getByRole("tab", { name });

  expect(tab("Ready 2 tasks")).toHaveAttribute("aria-selected", "true");
  expect(tab("Blocked 1 task")).toBeInTheDocument();
  expect(tab("Scheduled 1 task")).toBeInTheDocument();
  expect(rowTitles()).toEqual(["First", "Last"]);

  // Ready moves among itself; blocked work keeps its queue places.
  fireEvent.contextMenu(screen.getByRole("article", { name: "First" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Move later" }));
  // Later is the next one going above it.
  expect(onPlace).toHaveBeenCalledExactlyOnceWith("last", "first");
  expect(onReorder).not.toHaveBeenCalled();

  // A wait on the operator says so on its row, and opens Needs you.
  fireEvent.click(tab("Blocked 1 task"));
  expect(rowTitles()).toEqual([waits.title]);
  fireEvent.click(within(rowOf(waits)).getByRole("button", { name: "Waiting on you" }));
  expect(onOpenNeedsYou).toHaveBeenCalledTimes(1);
  const blocked = openCard(waits);
  expect(blocked.getByText("Blocked")).toHaveClass("task-state");
  expect(blocked.getByText("You: sign in to the portal")).toBeVisible();

  // A scheduled row says who it waits on and when it is checked again.
  fireEvent.click(tab("Scheduled 1 task"));
  expect(within(rowOf(review)).getByText(/^Waiting on App Review, rechecks /)).toBeVisible();
  expect(within(rowOf(review)).queryByRole("button", { name: "Waiting on you" })).not.toBeInTheDocument();
  openCard(review);
  const scheduled = screen.getByRole("article", { name: review.title });
  expect(within(scheduled).getByText("Scheduled")).toHaveClass("task-state", "scheduled");
  expect(scheduled).toHaveClass("lane-scheduled");
  expect(within(scheduled).getByText(/^App Review: the build approved, back /)).toBeVisible();
  // Scheduled reads soonest back first, not in queue order, so it does not reorder.
  fireEvent.contextMenu(scheduled);
  expect(screen.getByRole("menuitem", { name: "Move earlier" })).toBeDisabled();
  expect(screen.getByRole("menuitem", { name: "Move later" })).toBeDisabled();
});
test.each([
  ["queued", "Briefing queued · delivery has not started"],
  ["dispatching", "Sending this task's briefing to the worker"],
  ["delivered", "The worker has this task's briefing"],
  ["uncertain", "Briefing delivery unconfirmed — the task record remains authoritative"],
] as const)("renders the %s task briefing state", (dispatchState, label) => {
  renderBoard({
    tasks: [{ ...task, assigned_session_id: "session-1", dispatch_state: dispatchState }],
    sessions: [{ session_id: "session-1", running: true }],
  });

  expect(screen.getByRole("status")).toHaveTextContent(label);
});
test.each([
  ["queued", "Awaiting briefing"],
  ["dispatching", "Sending briefing"],
  ["uncertain", "Delivery unconfirmed"],
  ["delivered", "In progress"],
  [null, "In progress"],
] as const)("active task metadata distinguishes %s delivery from execution", (dispatch_state, label) => {
  renderBoard({ tasks: [{ ...task, state: "active", assigned_worker_id: worker.id, dispatch_state }] });
  const details = within(screen.getByRole("region", { name: "Swarm details" }));
  expect(details.getByText(label)).toBeVisible();
  if (label !== "In progress") expect(details.queryByText("In progress")).not.toBeInTheDocument();
});

test("task metadata resumes its ordinary status after delivery and respects later blocking", () => {
  // The open card follows its task into the Blocked tab, so it stays on screen.
  const pending = { ...task, state: "active" as const, assigned_worker_id: worker.id, dispatch_state: "queued" as const };
  const { props, rerender } = renderBoard({ tasks: [pending] });
  expect(screen.getByText("Awaiting briefing")).toBeVisible();
  rerender(<Board {...props} tasks={[{ ...pending, dispatch_state: "delivered" }]} />);
  expect(screen.queryByText("Awaiting briefing")).not.toBeInTheDocument();
  expect(within(screen.getByRole("region", { name: "Swarm details" })).getByText("In progress")).toBeVisible();
  rerender(<Board {...props} tasks={[{ ...pending, state: "blocked", dispatch_state: "uncertain" }]} />);
  expect(within(screen.getByRole("region", { name: "Swarm details" })).getByText("Blocked")).toBeVisible();
});

test("the task view stays open over its task when a move takes the task to another tab (ADR 0239)", () => {
  const scheduled = { ...task, state: "blocked" as const, assigned_worker_id: worker.id, lane: "scheduled" as const, blocked_until: 4_000_000_000,
    wait: { kind: "date" as const, needs: "", party: null, resume_at: 4_000_000_000, done_at: null, cleared: false } };
  const { props, rerender } = renderBoard({ tasks: [scheduled], onMove: vi.fn(), onChangeWait: vi.fn() });
  const card = openCard(scheduled);
  fireEvent.click(card.getByRole("button", { name: "Full view" }));
  fireEvent.change(screen.getByLabelText("Work brief"), { target: { value: "An edit not yet saved" } });

  rerender(<Board {...props} tasks={[{ ...scheduled, state: "ready", lane: undefined, wait: null, blocked_until: null }]} />);
  const dialog = within(screen.getByRole("dialog", { name: "Review and edit task" }));
  expect(dialog.getByLabelText("Task summary")).toHaveTextContent("Assigned");
  expect(dialog.getByLabelText("Work brief")).toHaveValue("An edit not yet saved");
  expect(screen.getByRole("tab", { name: /^Ready / })).toHaveAttribute("aria-selected", "true");
});

test("shows the shared queue hold reason and drops stale delivery or ownership evidence", () => {
  const queued = { ...task, state: "ready" as const, assigned_worker_id: worker.id, dispatch_state: "queued" as const };
  const heldBriefings = [{ task_id: task.id, title: task.title, worker_id: worker.id,
    worker_name: worker.name, queued_at: 1, reason: "waiting_its_turn", blocked_by: "Contract checks" }];
  const { props, rerender } = renderBoard({ tasks: [queued], heldBriefings });
  expect(screen.getByText("Briefing held: behind Contract checks")).toBeVisible();
  expect(screen.queryByText(/quiet moment/)).not.toBeInTheDocument();

  rerender(<Board {...props} tasks={[{ ...queued, dispatch_state: "delivered" }]} />);
  expect(screen.queryByText(/Briefing held:/)).not.toBeInTheDocument();
  expect(screen.getByText("The worker has this task's briefing")).toBeVisible();

  rerender(<Board {...props} tasks={[{ ...queued, assigned_worker_id: "another-worker" }]} />);
  expect(screen.queryByText(/Briefing held:/)).not.toBeInTheDocument();
  expect(screen.getByText("Briefing queued · delivery has not started")).toBeVisible();

  rerender(<Board {...props} heldBriefings={[]} />);
  expect(screen.queryByText(/Briefing held:/)).not.toBeInTheDocument();
  expect(screen.getByText("Briefing queued · delivery has not started")).toBeVisible();
});

test("shows Queen handoff state and its durable history note", async () => {
  const onFetchActivity = vi.fn().mockResolvedValue({
    events: [{
      sequence: 3, task_id: task.id, kind: "state_changed", from_state: "active",
      to_state: "review", note: "Android voice and shortcuts verified.", occurred_at: 1_700_000_120,
    }],
    truncated: false,
  });
  renderBoard({
    tasks: [{ ...task, state: "review", assigned_session_id: "session-1", outcome_delivery_state: "delivered" }],
    sessions: [{ session_id: "session-1", running: true }],
    onFetchActivity,
  });

  // Says what was delivered and which way it went. "Queen notified" on a
  // Blocked row read as a statement about the block.
  expect(screen.getByRole("status")).toHaveTextContent("Queen has this task's handoff");
  fireEvent.click(screen.getByRole("button", { name: `Actions for ${task.title}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Show history" }));
  await waitFor(() => expect(screen.getByText("Android voice and shortcuts verified.")).toBeInTheDocument());
});

test("keeps an unsent Jira update when discussion is hidden and reopened", async () => {
  renderBoard({
    jiraTaskLinks: [jiraTaskLink],
    onFetchJiraComments: vi.fn().mockResolvedValue([]),
  });

  fireEvent.click(screen.getByRole("button", { name: "Discussion" }));
  const update = await screen.findByLabelText("Add an update");
  fireEvent.change(update, { target: { value: "Waiting for the reporter to confirm." } });
  fireEvent.click(screen.getByRole("button", { name: "Hide discussion" }));
  expect(screen.queryByRole("textbox", { name: "Add an update" })).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Discussion" }));
  expect(screen.getByRole("textbox", { name: "Add an update" })).toHaveValue("Waiting for the reporter to confirm.");
});

function keeperIdentity(): HiveIdentity {
  return {
    operator: { id: "operator-1", display_name: "Bea" },
    hive: { id: "hive-1", name: "Lead Hive", operator_id: "operator-1", apiary_id: "apiary-1" },
    apiary_context: {
      mode: "federated",
      apiary: { id: "apiary-1", name: "Grand Garden", keeper_operator_id: "operator-1", shared_work_backend: "jira" },
      local_role: "keeper",
    },
  };
}

function memberIdentity(): HiveIdentity {
  return {
    operator: { id: "operator-2", display_name: "Cora" },
    hive: { id: "hive-2", name: "Clover Hive", operator_id: "operator-2", apiary_id: "apiary-1" },
    apiary_context: {
      mode: "federated",
      apiary: { id: "apiary-1", name: "Grand Garden", keeper_operator_id: "operator-1", shared_work_backend: "jira" },
      local_role: "member",
    },
  };
}

function apiaryTask() {
  return { id: "task-shared", apiary_id: "apiary-1", source: "swarm", title: "Prepare shared brief", description: "Coordinate the release", priority: "high", state: "ready", home_node_id: null, home_hive_id: null, revision: 1, created_at: 1, updated_at: 1 };
}

function ok(payload: unknown) {
  return { ok: true, status: 200, json: async () => payload };
}

test("does not call work completed when nothing has shown it to be live", async () => {
  // Operator ruling 2026-08-20: completion still works, but a task with no
  // evidence reads as finished-and-unverified. Committed and deployed are not
  // synonyms, and work that has nothing to deploy is not blocked.
  //
  // 2026-08-25: it is also not filed with completed work. It gets its own
  // section, above the fold, because Completed is where work goes to stop being
  // looked at and this is the one closed state that still needs somebody.
  renderBoard({ tasks: [{ ...task, state: "completed", closed_on_evidence: false }] });

  expect(await screen.findByText("Finished · unverified")).toBeInTheDocument();
  const section = screen.getByRole("region", { name: "Waiting on evidence" });
  expect(within(section).getByText(task.title)).toBeInTheDocument();
  // Not inside the collapsed Completed work panel.
  expect(screen.queryByText("Completed work")).not.toBeInTheDocument();
});

test("calls it completed once something has", async () => {
  renderBoard({ tasks: [{ ...task, state: "completed", closed_on_evidence: true }] });
  fireEvent.click(screen.getByText("Completed work"));

  expect(await screen.findByText("Completed")).toBeInTheDocument();
  expect(screen.queryByText("Finished · unverified")).not.toBeInTheDocument();
  expect(screen.queryByRole("region", { name: "Waiting on evidence" })).not.toBeInTheDocument();
});

test("work closed on an approved nothing-to-deploy claim is finished, not unverified", async () => {
  // The measurement that made this necessary: on the reporting Hive the badge
  // appeared on 68 rows and 30 of them were closed on an exemption Queen had
  // approved. Reading deployment_recorded alone libelled every one of them.
  renderBoard({
    tasks: [{ ...task, state: "completed", deployment_recorded: false, closed_on_evidence: true }],
  });
  fireEvent.click(screen.getByText("Completed work"));

  expect(await screen.findByText("Completed")).toBeInTheDocument();
  expect(screen.queryByText("Finished · unverified")).not.toBeInTheDocument();
});

test("a task's age is readable without opening it", async () => {
  // The operator found five-day-old stuck drafts by opening ninety tasks one at
  // a time, because a row said title, worker, state and open work, and nothing
  // about how long any of it had been sitting there.
  const fiveDaysAgo = Math.floor(Date.now() / 1000) - 5 * 24 * 60 * 60;
  const stale = { ...task, id: "stale", title: "Waiting since Tuesday", created_at: fiveDaysAgo };
  renderBoard({ tasks: [stale] });

  const card = await screen.findByLabelText("Waiting since Tuesday");
  const swarmDetails = within(card).getByRole("region", { name: "Swarm details" });
  // The date is what shows, per the operator: "the Age is useless, we need a
  // created date". The elapsed time moved into the tooltip rather than away.
  expect(within(swarmDetails).getByText("Created")).toBeInTheDocument();
  expect(within(swarmDetails).queryByText("Age")).not.toBeInTheDocument();
  const created = within(swarmDetails).getByTitle(/^Created /);
  expect(created).toHaveAttribute("title", expect.stringContaining("5d ago"));

  // And the source column no longer spends the board's widest slot on a word
  // that is the same on every Swarm-native row.
  expect(within(swarmDetails).queryByText("Swarm")).not.toBeInTheDocument();
});

test("collapsed completed work is not rendered until the panel is opened", async () => {
  // Completed work is most of a long-lived Hive: 462 of 560 tasks on the
  // operator's board sat inside this collapsed panel. Collapsed costs no layout
  // and no paint, so building those cards anyway was invisible — but React
  // reconciled every one on every board render, and each card runs a find()
  // over the Jira links and a filter() over the email sources as it goes.
  // Measured on that board shape: 13,073 DOM nodes before, 2,891 after.
  const settled = {
    ...task, id: "task-settled", title: "Settled work nobody is looking at",
    state: "completed", closed_on_evidence: true,
  } as unknown as Task;
  renderBoard({ tasks: [task, settled] });

  expect(screen.queryByText("Settled work nobody is looking at")).toBeNull();

  const panel = screen.getByText("Completed work");
  fireEvent.click(panel);

  await waitFor(() => {
    expect(screen.getByText("Settled work nobody is looking at")).toBeTruthy();
  });
});

/**
 * The operator had to open the full view to change anything about a task,
 * and five steps to move a Scheduled task's date (ADR 0239 amendment). The
 * opened row now edits its own fields, and the full view is one click away.
 */
test("an opened row edits its own fields in place, and saves only what changed", async () => {
  const onUpdate = vi.fn().mockResolvedValue(undefined);
  renderBoard({ onUpdate });
  const card = openCard(task);
  const fields = within(card.getByRole("form", { name: `Edit ${task.title}` }));
  expect(fields.getByLabelText("Title")).toHaveValue(task.title);
  expect(fields.getByLabelText("Work brief")).toHaveValue(task.description);
  expect(fields.getByLabelText("Priority")).toHaveValue("high");
  // Nothing to save until something differs from the task.
  expect(fields.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();

  fireEvent.change(fields.getByLabelText("Priority"), { target: { value: "urgent" } });
  fireEvent.change(fields.getByLabelText("How to approach this"), { target: { value: "Interview me first" } });
  fireEvent.click(fields.getByRole("button", { name: "Save changes" }));

  await waitFor(() => expect(onUpdate).toHaveBeenCalledWith(task, {
    title: task.title, description: task.description, priority: "urgent", operator_instruction: "Interview me first",
  }));
  await waitFor(() => expect(fields.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument());
});

test("an opened row discards an edit, and a failed save keeps it for another try", async () => {
  const onUpdate = vi.fn().mockRejectedValue(new Error("offline"));
  renderBoard({ onUpdate });
  const fields = within(openCard(task).getByRole("form", { name: `Edit ${task.title}` }));

  fireEvent.change(fields.getByLabelText("Title"), { target: { value: "Make every reload stable" } });
  fireEvent.click(fields.getByRole("button", { name: "Save changes" }));
  expect(await fields.findByRole("alert")).toHaveTextContent("Changes were not saved");
  expect(fields.getByLabelText("Title")).toHaveValue("Make every reload stable");

  fireEvent.click(fields.getByRole("button", { name: "Discard" }));
  expect(fields.getByLabelText("Title")).toHaveValue(task.title);
  expect(fields.queryByRole("alert")).not.toBeInTheDocument();
});

test("an opened Scheduled row changes its date in one step, through the same wait change", async () => {
  const at = 4_000_000_000;
  const scheduled = { ...task, state: "blocked" as const, assigned_worker_id: worker.id, lane: "scheduled" as const, blocked_until: at,
    wait: { kind: "date" as const, needs: "", party: null, resume_at: at, done_at: null, cleared: false } };
  const reason = "A date must be between one hour and 30 days from now.";
  const onChangeWait = vi.fn()
    .mockRejectedValueOnce(new RuntimeRequestError(400, `Runtime request returned 400: ${reason}`, "invalid_task_wait", reason))
    .mockResolvedValue(undefined);
  renderBoard({ tasks: [scheduled], onMove: vi.fn(), onChangeWait });
  const card = openCard(scheduled);
  const dateForm = within(card.getByRole("form", { name: `Change the date of ${scheduled.title}` }));
  const date = dateForm.getByLabelText("Comes back on");
  expect(date).toHaveValue(localInput(at));
  // The date is said once, in its field, not again as a line of text.
  expect(card.queryByText(/^A date, back/)).not.toBeInTheDocument();
  expect(dateForm.getByRole("button", { name: "Change date" })).toBeDisabled();

  const moved = localInput(at + 3 * 86_400);
  fireEvent.change(date, { target: { value: moved } });
  fireEvent.click(dateForm.getByRole("button", { name: "Change date" }));
  // The store's refusal is shown in its own words, with the date still typed.
  expect(await dateForm.findByRole("alert")).toHaveTextContent(reason);
  expect(date).toHaveValue(moved);

  fireEvent.click(dateForm.getByRole("button", { name: "Change date" }));
  await waitFor(() => expect(onChangeWait).toHaveBeenLastCalledWith(scheduled, `Blocked until: ${rfc3339(moved)}`));
  await waitFor(() => expect(dateForm.queryByRole("alert")).not.toBeInTheDocument());
});

test("an opened row changes its status in place, and its fields step aside meanwhile", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({
    moves: { draft: ["ready", "blocked", "abandoned"] }, wait_seconds: { min: 3_600, max: 30 * 86_400 },
  }), { status: 200, headers: { "Content-Type": "application/json" } })));
  renderBoard({ onMove: vi.fn(), onChangeWait: vi.fn() });
  const card = openCard(task);
  fireEvent.click(card.getByRole("button", { name: "Change status" }));
  const form = within(await card.findByRole("form", { name: `Change the status of ${task.title}` }));
  expect(form.getAllByRole("option").map((option) => option.textContent)).toEqual([
    "Choose a change", "Move to Ready", "Move to Blocked", "Move to Abandoned",
  ]);
  expect(card.queryByRole("form", { name: `Edit ${task.title}` })).not.toBeInTheDocument();
  fireEvent.click(form.getByRole("button", { name: "Cancel" }));
  expect(card.getByRole("form", { name: `Edit ${task.title}` })).toBeInTheDocument();
});

test("only the opened row edits in place: the full view is the one editor while it is open", () => {
  renderBoard({ onMove: vi.fn(), onChangeWait: vi.fn() });
  const card = openCard(task);
  fireEvent.click(card.getByRole("button", { name: "Full view" }));
  expect(screen.getByRole("dialog", { name: "Review and edit task" })).toBeInTheDocument();
  expect(card.queryByRole("form", { name: `Edit ${task.title}` })).not.toBeInTheDocument();
  expect(screen.getAllByLabelText("Title")).toHaveLength(1);
});

test("a worker's Ready list marks its own work among the work its repository shares", () => {
  const shop = { repository: "/workspace/swarm/.git", label: "swarm" };
  const daisy: Worker = { ...worker, shared_repository: shop };
  const ready = (id: string, title: string, place: number, patch: Partial<Task>): Task => ({
    ...task, id, title, state: "ready", ready_order: { place, queue_place: place, tier: "normal", frees: 0, placed_by: null, reason: "normal priority" }, ...patch,
  });
  const tasks = [
    ready("own", "Finish the reload", 2, { assigned_worker_id: worker.id }),
    ready("shared", "Add paging", 1, { shared: { ...shop, workers: [{ id: worker.id, name: "Daisy" }] } }),
  ];
  renderBoard({ tasks, workers: [daisy], view: { ...DEFAULT_TASK_VIEW, worker: worker.id } });
  const rows = within(screen.getByRole("tabpanel")).getAllByRole("listitem");
  expect(rows.map((row) => row.getAttribute("data-task-id"))).toEqual(["shared", "own"]);
  expect(within(rows[0]).getByText("Shared")).toBeInTheDocument();
  // Two queues in one list, so a place says which it is in.
  expect(within(rows[0]).getByText(/^1st in the shared queue/)).toBeInTheDocument();
  expect(within(rows[1]).getByText(/^2nd in its queue/)).toBeInTheDocument();
  expect(within(rows[1]).getByText("Daisy’s own")).toBeInTheDocument();
  cleanup();

  // On the whole board every worker's work is listed, so nothing is marked.
  renderBoard({ tasks, workers: [daisy], view: DEFAULT_TASK_VIEW });
  expect(screen.queryByText("Daisy’s own")).not.toBeInTheDocument();
});
