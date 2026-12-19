import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";

import type { Task, TaskCheck } from "../api";
import TaskChecks, { OpenChecks } from "./TaskChecks";
import { checkStands, checksCount } from "./taskChecks";

const check: TaskCheck = {
  id: "check", checks_task_id: "storm", checks_task_title: "Stop the refusal storm", what: "the refusal count",
  after_seconds: 86_400, environment: "production", pass_when: "fewer than 5 an hour",
};
const names = new Map([["petal", "Petal"]]);
const nameOf = (id: string) => names.get(id);
const now = 1_790_000_000_000;

test("a check says where it stands", () => {
  const due = { ...check, started_at: 1_789_000_000, due_at: 1_789_990_000 };
  expect(checkStands(check, nameOf, now)).toBe("Waits for its production deployment");
  expect(checkStands({ ...due, due_at: 1_790_100_000 }, nameOf, now)).toMatch(/^Due .*\d/);
  expect(checkStands(due, nameOf, now)).toBe("Due now, for the next free worker");
  expect(checkStands({ ...due, with_worker: "petal" }, nameOf, now)).toBe("Petal is reading it");
  expect(checkStands({ ...due, with_worker: "gone" }, nameOf, now)).toBe("A worker is reading it");
  const closed = { ...due, closed_at: 1_789_995_000 };
  expect(checkStands({ ...closed, result: "pass" }, nameOf, now)).toMatch(/^Passed /);
  expect(checkStands({ ...closed, result: "fail" }, nameOf, now)).toMatch(/^Failed /);
  expect(checkStands({ ...closed, result: "task" }, nameOf, now)).toMatch(/became a task/);
  expect(checkStands({ ...closed, result: "dropped" }, nameOf, now)).toMatch(/^Not read /);
  expect([checksCount(1), checksCount(2)]).toEqual(["1 check", "2 checks"]);
});

test("a finished task shows what its check read and the task a fail filed", () => {
  const onOpenTask = vi.fn();
  const failed: TaskCheck = { ...check, due_at: 1, closed_at: 2, result: "fail", reading: "9 in the 14:00 hour", follow_up_task_id: "fix" };
  render(<TaskChecks task={{ checks: [failed] } as Task} workerNames={names} onOpenTask={onOpenTask} />);
  expect(screen.getByText("Read: 9 in the 14:00 hour")).toBeInTheDocument();
  expect(screen.getByText("Passes when: fewer than 5 an hour")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Open the task it filed" }));
  expect(onOpenTask).toHaveBeenCalledWith("fix");
});

test("a task with no check shows nothing of them", () => {
  const { container } = render(<TaskChecks task={{} as Task} workerNames={names} />);
  expect(container).toBeEmptyDOMElement();
});

test("the open checks each open the finished task they are kept with", () => {
  const onOpenTask = vi.fn();
  render(<OpenChecks checks={[check]} workerNames={names} onOpenTask={onOpenTask} />);
  expect(screen.getByText("Waits for its production deployment")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Stop the refusal storm" }));
  expect(onOpenTask).toHaveBeenCalledWith("storm");
});
