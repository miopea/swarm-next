import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import OperatorWaitCard from "./OperatorWaitCard";

const wait = {
  task_id: "task-phase-e",
  task_title: "SOA Phase E",
  worker_name: "RCG Networks",
  needs: "Sign in to the Entra portal and approve M2",
  waiting_since: 1,
};

test("says what the operator must do and whose task it is, and Done sends it back", () => {
  const onDone = vi.fn();
  const onOpenTask = vi.fn();
  render(<OperatorWaitCard waits={[wait]} onDone={onDone} onOpenTask={onOpenTask} />);
  expect(screen.getByRole("heading", { name: "1 task needs you to do something" })).toBeInTheDocument();
  expect(screen.getByText("Needed from you:")).toBeInTheDocument();
  expect(screen.getByText(/Sign in to the Entra portal and approve M2/)).toBeInTheDocument();
  expect(screen.getByText("RCG Networks · SOA Phase E")).toBeInTheDocument();
  // The task is paused; its worker is not, so nothing may say it waits.
  expect(screen.getByText(/paused, not their workers/)).toBeInTheDocument();
  expect(screen.queryByText(/is waiting on you/)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(onDone).toHaveBeenCalledWith("task-phase-e");
  fireEvent.click(screen.getByRole("button", { name: "Open the task" }));
  expect(onOpenTask).toHaveBeenCalledWith("task-phase-e");
});

test("renders nothing when nothing is owed, and Done waits while busy", () => {
  const { container, rerender } = render(<OperatorWaitCard waits={[]} onDone={vi.fn()} />);
  expect(container).toBeEmptyDOMElement();
  rerender(<OperatorWaitCard waits={[wait]} busy onDone={vi.fn()} />);
  expect(screen.getByRole("button", { name: "Done" })).toBeDisabled();
});

test("answers in the operator's own words instead of Done, and the box closes once it is sent", async () => {
  const onDone = vi.fn();
  const onAnswer = vi.fn().mockResolvedValue(undefined);
  render(<OperatorWaitCard waits={[wait]} onDone={onDone} onAnswer={onAnswer} />);
  expect(screen.getByText(/answer in your own words/)).toBeInTheDocument();
  const answerInstead = screen.getByRole("button", { name: "Answer instead" });
  expect(answerInstead).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(answerInstead);
  expect(answerInstead).toHaveAttribute("aria-expanded", "true");
  const box = screen.getByRole("group", { name: "Answer in your own words" });
  expect(answerInstead).toHaveAttribute("aria-controls", box.id);
  const field = screen.getByRole("textbox", { name: "Tell the worker what to do instead" });
  expect(field).toHaveFocus();
  expect(field).toHaveAttribute("maxLength", "4000");
  const send = screen.getByRole("button", { name: "Send this instead" });
  expect(send).toBeDisabled();
  fireEvent.change(field, { target: { value: "   " } });
  expect(send).toBeDisabled();
  fireEvent.change(field, { target: { value: "  Drive a browser yourself and tell me what you find  " } });
  fireEvent.click(send);
  await waitFor(() => expect(screen.queryByRole("group", { name: "Answer in your own words" })).not.toBeInTheDocument());
  expect(onAnswer).toHaveBeenCalledWith("task-phase-e", "Drive a browser yourself and tell me what you find");
  expect(onDone).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Answer instead" })).toHaveAttribute("aria-expanded", "false");
});

test("a failed send keeps the operator's words and says why, and Cancel closes the box", async () => {
  let reject: (error: Error) => void = () => undefined;
  const onAnswer = vi.fn(() => new Promise<void>((_resolve, rejectSend) => { reject = rejectSend; }));
  render(<OperatorWaitCard waits={[wait]} onDone={vi.fn()} onAnswer={onAnswer} />);
  fireEvent.click(screen.getByRole("button", { name: "Answer instead" }));
  const field = screen.getByRole("textbox", { name: "Tell the worker what to do instead" });
  fireEvent.change(field, { target: { value: "Ask Queen instead" } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  // While it is on its way nothing else may answer the same wait.
  expect(screen.getByRole("button", { name: "Sending…" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Done" })).toBeDisabled();
  expect(field).toBeDisabled();
  reject(new Error("Runtime request returned 503"));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Not sent, and your words are still here. Runtime request returned 503");
  expect(screen.getByRole("textbox", { name: "Tell the worker what to do instead" })).toHaveValue("Ask Queen instead");
  expect(screen.getByRole("button", { name: "Send this instead" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Done" })).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("group", { name: "Answer in your own words" })).not.toBeInTheDocument();
  // The draft outlives Cancel, so reopening does not lose what was typed.
  fireEvent.click(screen.getByRole("button", { name: "Answer instead" }));
  expect(screen.getByRole("textbox", { name: "Tell the worker what to do instead" })).toHaveValue("Ask Queen instead");
});

test("offers only Done where nothing takes an answer", () => {
  render(<OperatorWaitCard waits={[wait]} onDone={vi.fn()} />);
  expect(screen.queryByRole("button", { name: "Answer instead" })).not.toBeInTheDocument();
  expect(screen.queryByText(/answer in your own words/)).not.toBeInTheDocument();
});

test("a wait three Rechecks found unanswered says who is silent, for how long, and what Done does (ADR 0221)", async () => {
  const onDone = vi.fn();
  const onAnswer = vi.fn().mockResolvedValue(undefined);
  const silent = {
    task_id: "task-store",
    task_title: "Ship the store build",
    worker_name: "Field Notes",
    needs: "the build approved",
    waiting_since: 1_000_000,
    silence: { party: "App Review", rechecks: 3 },
  };
  render(<OperatorWaitCard waits={[silent]} onDone={onDone} onAnswer={onAnswer} now={(1_000_000 + 9 * 86_400) * 1000} />);
  expect(screen.getByText("No answer from App Review")).toBeInTheDocument();
  expect(screen.getByText(/in 3 Rechecks over 9 days: the build approved/)).toBeInTheDocument();
  expect(screen.getByText(/the task waits for its next Recheck/)).toBeInTheDocument();
  expect(screen.queryByText("Needed from you:")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Done, I chased them" }));
  expect(onDone).toHaveBeenCalledWith("task-store");
  fireEvent.click(screen.getByRole("button", { name: "Answer for them" }));
  fireEvent.change(screen.getByLabelText("What App Review said"), { target: { value: "Approved by email." } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  await waitFor(() => expect(onAnswer).toHaveBeenCalledWith("task-store", "Approved by email."));
});

test("a draft or review past Queen's limit names her, owes nothing, and only opens the task (ADR 0249)", () => {
  const onDone = vi.fn();
  const onOpenTask = vi.fn();
  const late = {
    task_id: "task-choir",
    task_title: "Spell the choir page",
    worker_name: "Orchard Web",
    needs: "Queen has left this review untouched past her limit, 2026-12-11 16:05 America/New_York (ADR 0249). Ask her at her prompt, or move it yourself.",
    waiting_since: 1_000,
    queen_late: { state: "review" as const, due_at: 1_000 + 7_200 },
  };
  render(<OperatorWaitCard waits={[wait, late]} onDone={onDone} onOpenTask={onOpenTask} now={(1_000 + 3 * 3_600) * 1_000} />);
  expect(screen.getByRole("heading", { name: "1 task needs you to do something" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Queen has left 1 task untouched" })).toBeInTheDocument();
  expect(screen.getByText("Review untouched for 3 hours:")).toBeInTheDocument();
  expect(screen.getByText(/Orchard Web · Queen has left this review untouched past her limit/)).toBeInTheDocument();
  expect(screen.getAllByRole("button", { name: "Done" })).toHaveLength(1);
  const opens = screen.getAllByRole("button", { name: "Open the task" });
  expect(opens).toHaveLength(2);
  fireEvent.click(opens[1]);
  expect(onOpenTask).toHaveBeenCalledWith("task-choir");
  expect(onDone).not.toHaveBeenCalled();
});

test("with only Queen's late work there is nothing to do, so no Done list shows", () => {
  render(
    <OperatorWaitCard
      waits={[{ ...wait, queen_late: { state: "draft", due_at: 7_201 } }]}
      onDone={vi.fn()}
      now={(1 + 3 * 3_600) * 1_000}
    />,
  );
  expect(screen.queryByRole("heading", { name: /needs you to do something/ })).not.toBeInTheDocument();
  expect(screen.getByText("Draft untouched for 3 hours:")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Done" })).not.toBeInTheDocument();
});
