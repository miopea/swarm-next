import { afterEach, expect, test, vi } from "vitest";
import { changeTaskPrerequisite } from "./tasks";

import {
  answerTaskWait,
  assignTask,
  clearTaskPlace,
  createTask,
  fetchRecentTaskActivity,
  fetchRemovedTasks,
  fetchTaskActivity,
  fetchTasks,
  placeTask,
  reorderTasks,
  removeTask,
  restoreTask,
  transitionTask,
  updateTask,
  type Task,
} from "../api";

const task: Task = {
  id: "task/one",
  hive_id: "hive-1",
  title: "Polish worker states",
  description: "Keep the operator view clear",
  operator_instruction: "", priority: "normal",
  workspace: "/projects/swarm-next",
  state: "ready",
  assigned_worker_id: null,
  assigned_session_id: null,
  position: 1,
  created_at: 1,
  updated_at: 1,
};

const activity = {
  events: [{
    sequence: 1,
    task_id: task.id,
    kind: "created",
    from_state: null,
    to_state: "ready",
    note: "",
    occurred_at: 1,
    actor_kind: "operator",
    actor_id: "operator-1",
  }],
  truncated: false,
};

afterEach(() => vi.unstubAllGlobals());

test("prerequisite changes encode identity and send only the explicit operation and reason", async () => {
  const fetch = vi.fn().mockResolvedValue(new Response(JSON.stringify(task)));
  vi.stubGlobal("fetch", fetch);
  const input = { prerequisite_id: "contract", operation: "remove" as const, reason: "No longer needed" };
  const controller = new AbortController();
  await expect(changeTaskPrerequisite("operator", task.id, input, controller.signal)).resolves.toEqual(task);
  expect(fetch).toHaveBeenCalledWith("/api/v1/tasks/task%2Fone/prerequisites", expect.objectContaining({ method: "POST", body: JSON.stringify(input), cache: "no-store", signal: controller.signal }));
});

test("task activity forwards its owner's cancellation signal", async () => {
  const controller = new AbortController();
  const fetch = vi.fn().mockResolvedValue(new Response(JSON.stringify(activity)));
  vi.stubGlobal("fetch", fetch);
  await fetchTaskActivity("operator", "task/one", 30, controller.signal);
  expect(fetch).toHaveBeenCalledWith("/api/v1/tasks/task%2Fone/activity?limit=30", expect.objectContaining({ signal: controller.signal }));
});

test("recent activity forwards its owner's cancellation signal", async () => {
  const controller = new AbortController();
  const fetch = vi.fn().mockResolvedValue(new Response(JSON.stringify(activity)));
  vi.stubGlobal("fetch", fetch);
  await fetchRecentTaskActivity("operator", 100, controller.signal);
  expect(fetch).toHaveBeenCalledWith("/api/v1/tasks/activity?limit=100", expect.objectContaining({ signal: controller.signal }));
});

test("older task history uses an exclusive cursor without expanding its page", async () => {
  const controller = new AbortController();
  const fetch = vi.fn().mockResolvedValue(new Response(JSON.stringify(activity)));
  vi.stubGlobal("fetch", fetch);
  await fetchTaskActivity("operator", "task/one", 30, controller.signal, 123);
  expect(fetch).toHaveBeenCalledWith("/api/v1/tasks/task%2Fone/activity?limit=30&before=123", expect.objectContaining({ signal: controller.signal }));
});

test("owns core task reads, activity, ordering, editing, transitions, and assignment", async () => {
  const responses = [[task], activity, activity, [task], task, task, task, task];
  const fetch = vi.fn().mockImplementation(() => Promise.resolve(
    new Response(JSON.stringify(responses.shift()), { status: 200, headers: { "content-type": "application/json" } }),
  ));
  vi.stubGlobal("fetch", fetch);

  await expect(fetchTasks("operator")).resolves.toEqual([task]);
  await expect(fetchTaskActivity("operator", "task/one", 12)).resolves.toEqual(activity);
  await expect(fetchRecentTaskActivity("operator", 45)).resolves.toEqual(activity);
  await expect(reorderTasks("operator", ["task/one", "task-two"])).resolves.toEqual([task]);
  await expect(createTask("operator", {
    title: task.title,
    description: task.description,
    priority: task.priority,
    workspace: task.workspace,
  })).resolves.toEqual(task);
  await expect(updateTask("operator", "task/one", { title: "Clear worker states", priority: "high" })).resolves.toEqual(task);
  await expect(transitionTask("operator", "task/one", "active", "Started deliberately")).resolves.toEqual(task);
  await expect(assignTask("operator", "task/one", null)).resolves.toEqual(task);

  expect(fetch).toHaveBeenNthCalledWith(2, "/api/v1/tasks/task%2Fone/activity?limit=12", expect.any(Object));
  expect(fetch).toHaveBeenNthCalledWith(3, "/api/v1/tasks/activity?limit=45", expect.any(Object));
  expect(fetch).toHaveBeenNthCalledWith(4, "/api/v1/tasks/order", expect.objectContaining({
    method: "PUT",
    body: JSON.stringify({ task_ids: ["task/one", "task-two"] }),
  }));
  expect(fetch).toHaveBeenNthCalledWith(6, "/api/v1/tasks/task%2Fone", expect.objectContaining({
    method: "PATCH",
    body: JSON.stringify({ title: "Clear worker states", priority: "high" }),
  }));
  expect(fetch).toHaveBeenNthCalledWith(7, "/api/v1/tasks/task%2Fone/state", expect.objectContaining({
    method: "PATCH",
    body: JSON.stringify({ state: "active", note: "Started deliberately" }),
  }));
  expect(fetch).toHaveBeenNthCalledWith(8, "/api/v1/tasks/task%2Fone/assignment", expect.objectContaining({
    method: "PUT",
    body: JSON.stringify({ worker_id: null }),
  }));
});

test("an answer to a wait goes to its own route as JSON, and a refusal carries the API's reason", async () => {
  const fetch = vi.fn()
    .mockResolvedValueOnce(new Response(JSON.stringify(task)))
    .mockResolvedValueOnce(new Response(JSON.stringify({ code: "invalid_operator_wait_answer", message: "an answer must be between 1 and 4000 characters" }), { status: 422 }));
  vi.stubGlobal("fetch", fetch);

  await expect(answerTaskWait("operator", "task/one", "Drive a browser yourself")).resolves.toEqual(task);
  expect(fetch).toHaveBeenCalledWith("/api/v1/tasks/task%2Fone/wait-answer", expect.objectContaining({ method: "POST", body: JSON.stringify({ answer: "Drive a browser yourself" }) }));
  const headers = new Headers((fetch.mock.calls[0]?.[1] as RequestInit).headers);
  expect(headers.get("Content-Type")).toBe("application/json");
  await expect(answerTaskWait("operator", "task/one", " ")).rejects.toThrow("an answer must be between 1 and 4000 characters");
});

test("removes a task from the Hive without a request body", async () => {
  const fetch = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
  vi.stubGlobal("fetch", fetch);

  await expect(removeTask("operator", "task/one")).resolves.toBeUndefined();
  expect(fetch).toHaveBeenCalledWith("/api/v1/tasks/task%2Fone", expect.objectContaining({ method: "DELETE" }));
});

test("lists and restores removed local work through explicit recovery endpoints", async () => {
  const removed = { ...task, removed_at: 2 };
  const fetch = vi.fn()
    .mockResolvedValueOnce(new Response(JSON.stringify([removed]), { status: 200 }))
    .mockResolvedValueOnce(new Response(JSON.stringify(task), { status: 200 }));
  vi.stubGlobal("fetch", fetch);

  await expect(fetchRemovedTasks("operator")).resolves.toEqual([removed]);
  await expect(restoreTask("operator", "task/one")).resolves.toEqual(task);
  expect(fetch).toHaveBeenNthCalledWith(1, "/api/v1/tasks/removed", expect.any(Object));
  expect(fetch).toHaveBeenNthCalledWith(2, "/api/v1/tasks/task%2Fone/restore", expect.objectContaining({ method: "POST" }));
});

test("a Ready task is placed above another, first, or given back to the ranking (ADR 0262)", async () => {
  const fetch = vi.fn().mockImplementation(async () => new Response("[]", { status: 200 }));
  vi.stubGlobal("fetch", fetch);
  await placeTask("operator", "task/one", "task-two");
  await placeTask("operator", "task/one");
  await clearTaskPlace("operator", "task/one");
  const url = "/api/v1/tasks/task%2Fone/place";
  expect(fetch).toHaveBeenNthCalledWith(1, url, expect.objectContaining({ method: "PUT", body: JSON.stringify({ before: "task-two" }) }));
  expect(fetch).toHaveBeenNthCalledWith(2, url, expect.objectContaining({ method: "PUT", body: "{}" }));
  expect(fetch).toHaveBeenNthCalledWith(3, url, expect.objectContaining({ method: "DELETE" }));
});
