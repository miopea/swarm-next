import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { Task, TaskImportance, TaskUpdateInput } from "../api";
import TaskFieldsForm from "./TaskFieldsForm";
import { dueDay } from "./taskImportance";

afterEach(cleanup);

const task: Task = {
  id: "task-1", hive_id: "hive-1", title: "Pin the launch post", workspace: "/projects/shop", state: "ready",
  description: "", operator_instruction: "", priority: "normal", assigned_worker_id: null, assigned_session_id: null,
  position: 0, created_at: 1, updated_at: 1,
};

function renderForm(importance: TaskImportance | null, onSave = vi.fn(async (_input: TaskUpdateInput) => undefined)) {
  render(<TaskFieldsForm task={{ ...task, importance }} busy={false} onSave={onSave} />);
  return onSave;
}

test("the operator sets a due date and who it affects, and takes a date off", async () => {
  const saved = renderForm(null);
  fireEvent.change(screen.getByLabelText("Due date"), { target: { value: "2026-12-15" } });
  fireEvent.change(screen.getByLabelText("Who it affects"), { target: { value: "broken_now" } });
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(saved).toHaveBeenCalledWith(expect.objectContaining({ due_on: "2026-12-15", impact: "broken_now" })));
  cleanup();

  const cleared = renderForm({ due_on: "2026-12-15", impact: "dated_launch" });
  fireEvent.change(screen.getByLabelText("Due date"), { target: { value: "" } });
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(cleared).toHaveBeenCalled());
  const [sent] = cleared.mock.calls[0];
  expect(sent.due_on).toBeNull();
  expect(sent).not.toHaveProperty("impact");
});

// Sending either fact answers a proposal about it, so editing the title must not.
test("an edit of another field leaves the due date, the impact and the proposal out", async () => {
  const onSave = renderForm({ due_on: "2026-12-15", proposed: { impact: "broken_now", reason: "It opens empty", by: "Petal", at: 1 } });
  fireEvent.change(screen.getByLabelText("Title"), { target: { value: "Pin it" } });
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(onSave).toHaveBeenCalledWith({ title: "Pin it", description: "", priority: "normal", operator_instruction: "" }));
});

test("a proposal says who, what and why, and one press uses it or turns it down", async () => {
  const importance: TaskImportance = { due_on: "2026-12-20", proposed: { due_on: "2026-12-15", impact: "broken_now", reason: "The plan says Tuesday", by: "Petal", at: 1 } };
  const onSave = renderForm(importance);
  const proposal = screen.getByRole("group", { name: "Proposed due date or impact" });
  expect(proposal).toHaveTextContent(`Petal proposed: due ${dueDay("2026-12-15")}, broken for people now. The plan says Tuesday`);
  fireEvent.click(screen.getByRole("button", { name: "Use it" }));
  await waitFor(() => expect(onSave).toHaveBeenLastCalledWith({ due_on: "2026-12-15", impact: "broken_now" }));
  fireEvent.click(screen.getByRole("button", { name: "Turn it down" }));
  await waitFor(() => expect(onSave).toHaveBeenLastCalledWith({ due_on: "2026-12-20", impact: null }));
});

test("a proposal's answer that was not saved says so and keeps the proposal", async () => {
  const onSave = vi.fn(async (_input: TaskUpdateInput) => { throw new Error("offline"); });
  render(<TaskFieldsForm task={{ ...task, importance: { proposed: { due_on: "2026-12-15", reason: "The plan", by: null, at: 1 } } }} busy={false} onSave={onSave} />);
  expect(screen.getByText(/^You proposed: due/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Use it" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("That was not saved.");
  expect(screen.getByRole("button", { name: "Use it" })).toBeInTheDocument();
});

test("a due day names the year only when it is another one", () => {
  const now = new Date(2026, 11, 12);
  expect(dueDay("2026-12-15", now)).not.toContain("2026");
  expect(dueDay("2027-01-05", now)).toContain("2027");
});
