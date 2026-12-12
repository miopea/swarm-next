import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";

import { DEFAULT_TASK_VIEW, readTaskView, useTaskView, withTaskView, type TaskView } from "./taskView";

afterEach(() => {
  window.history.replaceState(null, "", "/");
});

const everything: TaskView = {
  tab: "scheduled",
  text: "checkout & cart",
  source: "jira",
  sort: "returns",
  project: "WEB",
  worker: "worker-1",
  repository: "/projects/app/.git",
  priority: "urgent",
  recent: true,
  shared: true,
  waitingOnYou: true,
  part: "built",
  open: "task-1",
};

test("a plain address is the plain board, and the plain board keeps a plain address", () => {
  expect(readTaskView("")).toEqual(DEFAULT_TASK_VIEW);
  expect(withTaskView("https://hive.test/", DEFAULT_TASK_VIEW)).toBe("https://hive.test/");
});

test("every part of the view survives the address", () => {
  const href = withTaskView("https://hive.test/", everything);
  expect(readTaskView(new URL(href).search)).toEqual(everything);
  expect(new URL(href).searchParams.get("repo")).toBe("/projects/app/.git");
  expect(new URL(href).searchParams.get("you")).toBe("1");
});

test("the view leaves the address's other parameters alone", () => {
  const href = withTaskView("https://hive.test/?v=1.29.4&tab=review", { ...DEFAULT_TASK_VIEW, sort: "newest" });
  const parameters = new URL(href).searchParams;
  expect(parameters.get("v")).toBe("1.29.4");
  // A part set back to its default leaves the address.
  expect(parameters.has("tab")).toBe(false);
  expect(parameters.get("sort")).toBe("newest");
});

test("an address naming nothing the board knows reads as the default", () => {
  const view = readTaskView("?tab=done&sort=status&source=fax&priority=critical&new=yes&task=");
  expect(view).toEqual(DEFAULT_TASK_VIEW);
});

test("a reload shows the view the operator left", () => {
  const first = renderHook(() => useTaskView());
  act(() => first.result.current[1]({ tab: "review", sort: "in_state", priority: "high", open: "task-7" }));
  act(() => first.result.current[1]({ waitingOnYou: true }));
  expect(Object.fromEntries(new URLSearchParams(window.location.search))).toEqual({ tab: "review", sort: "in_state", priority: "high", you: "1", task: "task-7" });
  first.unmount();

  const reloaded = renderHook(() => useTaskView());
  expect(reloaded.result.current[0]).toEqual({ ...DEFAULT_TASK_VIEW, tab: "review", sort: "in_state", priority: "high", waitingOnYou: true, open: "task-7" });
});

test("changing the view replaces the history entry rather than adding one", () => {
  const before = window.history.length;
  const { result } = renderHook(() => useTaskView());
  act(() => result.current[1]({ tab: "draft" }));
  act(() => result.current[1]({ tab: "active" }));
  expect(window.history.length).toBe(before);
  expect(window.location.search).toBe("?tab=active");
});
