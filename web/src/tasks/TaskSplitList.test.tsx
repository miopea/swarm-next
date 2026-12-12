import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { Task } from "../api/tasks";
import TaskSplitList from "./TaskSplitList";

afterEach(cleanup);

test("a closed task links each task that carries on its work (ADR 0227, 0266)", () => {
  const task = {
    state: "completed",
    split_into: [
      { task_id: "page", title: "The export page", state: "awaiting_release" },
      { task_id: "email", title: "The export email", state: "ready" },
    ],
  } as Task;
  const onOpenTask = vi.fn();
  render(<TaskSplitList task={task} onOpenTask={onOpenTask} />);
  expect(screen.getByText("Carried on in 2 tasks")).toBeVisible();
  expect(screen.getByText("awaiting release")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "The export email" }));
  expect(onOpenTask).toHaveBeenCalledExactlyOnceWith("email");
});

test("a task that was not split shows nothing", () => {
  const { container } = render(<TaskSplitList task={{ state: "completed" } as Task} />);
  expect(container).toBeEmptyDOMElement();
});
