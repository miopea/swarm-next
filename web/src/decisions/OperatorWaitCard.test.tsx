import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import OperatorWaitCard, { OperatorWaitItem } from "./OperatorWaitCard";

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
  render(<OperatorWaitItem wait={wait} onDone={onDone} onOpenTask={onOpenTask} />);
  expect(screen.getByRole("heading", { name: "Sign in to the Entra portal and approve M2" })).toBeInTheDocument();
  expect(document.querySelector(".eyebrow")).toHaveTextContent("RCG Networks · Waiting on you");
  expect(screen.getByText("Task: SOA Phase E")).toBeInTheDocument();
  // The task is paused; its worker is not, so nothing may say it waits.
  expect(screen.getByText(/paused, not its worker/)).toBeInTheDocument();
  expect(screen.queryByText(/is waiting on you/)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(onDone).toHaveBeenCalledWith("task-phase-e");
  fireEvent.click(screen.getByRole("button", { name: "Open the task" }));
  expect(onOpenTask).toHaveBeenCalledWith("task-phase-e");
});

test("names who asked, says whose task it is when that differs, and goes to that worker", () => {
  const onOpenWorker = vi.fn();
  const asked = { ...wait, asked_by: { worker_id: "worker-queen", name: "Queen" } };
  const { rerender } = render(<OperatorWaitItem wait={asked} onDone={vi.fn()} onOpenWorker={onOpenWorker} />);
  expect(document.querySelector(".eyebrow")).toHaveTextContent("Queen · Waiting on you");
  expect(screen.getByText("Task: SOA Phase E, held by RCG Networks")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Open Queen" }));
  expect(onOpenWorker).toHaveBeenCalledWith("worker-queen");
  // Opening a sleeping worker starts it, so the button says so.
  rerender(<OperatorWaitItem wait={{ ...asked, worker_name: null }} onDone={vi.fn()} onOpenWorker={onOpenWorker} askerSleeps />);
  expect(screen.getByRole("button", { name: "Wake Queen" })).toBeInTheDocument();
  expect(screen.getByText("Task: SOA Phase E")).toBeInTheDocument();
  // A worker that is gone has no terminal to go to.
  rerender(<OperatorWaitItem wait={asked} onDone={vi.fn()} />);
  expect(screen.queryByRole("button", { name: /Queen/ })).not.toBeInTheDocument();
});

test("carries what the worker wrote beyond the wait's own lines, and nothing when it wrote none (ADR 0255)", () => {
  const { rerender } = render(
    <OperatorWaitItem
      wait={{ ...wait, details: "M1 is approved.\nIn the portal, open Hybrid sync and press Approve." }}
      onDone={vi.fn()}
    />,
  );
  const details = screen.getByText(/In the portal, open Hybrid sync and press Approve/);
  expect(details).toHaveClass("operator-wait-details");
  expect(details).toHaveTextContent("M1 is approved.");
  rerender(<OperatorWaitItem wait={wait} onDone={vi.fn()} />);
  expect(document.querySelector(".operator-wait-details")).toBeNull();
});

test("Done waits while busy", () => {
  render(<OperatorWaitItem wait={wait} busy onDone={vi.fn()} />);
  expect(screen.getByRole("button", { name: "Done" })).toBeDisabled();
});

test("answers in the operator's own words instead of Done, and the box closes once it is sent", async () => {
  const onDone = vi.fn();
  const onAnswer = vi.fn().mockResolvedValue(undefined);
  render(<OperatorWaitItem wait={wait} onDone={onDone} onAnswer={onAnswer} />);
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
  expect(onAnswer).toHaveBeenCalledWith("task-phase-e", "Drive a browser yourself and tell me what you find", []);
  expect(onDone).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Answer instead" })).toHaveAttribute("aria-expanded", "false");
});

test("a failed send keeps the operator's words and says why, and Cancel closes the box", async () => {
  let reject: (error: Error) => void = () => undefined;
  const onAnswer = vi.fn(() => new Promise<void>((_resolve, rejectSend) => { reject = rejectSend; }));
  render(<OperatorWaitItem wait={wait} onDone={vi.fn()} onAnswer={onAnswer} />);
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

test("a pasted screenshot goes with the answer, and a failed send keeps it (ADR 0335)", async () => {
  const onAnswer = vi.fn().mockRejectedValueOnce(new Error("Runtime request returned 503")).mockResolvedValueOnce(undefined);
  render(<OperatorWaitItem wait={wait} onDone={vi.fn()} onAnswer={onAnswer} />);
  fireEvent.click(screen.getByRole("button", { name: "Answer instead" }));
  const field = screen.getByRole("textbox", { name: "Tell the worker what to do instead" });
  fireEvent.paste(field, { clipboardData: { files: [new File(["fictional"], "shot.png", { type: "image/png" })], getData: () => "" } });
  expect(await screen.findByRole("img", { name: "Screenshot 1: shot.png" })).toBeInTheDocument();
  // The worker is told in words, as with a decision's answer.
  expect(screen.getByRole("button", { name: "Send this instead" })).toBeDisabled();
  fireEvent.change(field, { target: { value: "It says this" } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Not sent, and your words and screenshots are still here.");
  expect(screen.getByRole("img", { name: "Screenshot 1: shot.png" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Answer in your own words" })).not.toBeInTheDocument());
  expect(onAnswer).toHaveBeenLastCalledWith("task-phase-e", "It says this", [{ media_type: "image/png", data: btoa("fictional") }]);
  // Sent, so the next answer starts empty.
  fireEvent.click(screen.getByRole("button", { name: "Answer instead" }));
  expect(screen.queryByRole("img")).not.toBeInTheDocument();
});

test("offers only Done where nothing takes an answer", () => {
  render(<OperatorWaitItem wait={wait} onDone={vi.fn()} />);
  expect(screen.queryByRole("button", { name: "Answer instead" })).not.toBeInTheDocument();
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
  render(<OperatorWaitItem wait={silent} onDone={onDone} onAnswer={onAnswer} now={(1_000_000 + 9 * 86_400) * 1000} />);
  expect(document.querySelector(".eyebrow")).toHaveTextContent("Field Notes · No answer from App Review");
  expect(screen.getByRole("heading", { name: "No answer in 3 Rechecks over 9 days: the build approved" })).toBeInTheDocument();
  expect(screen.getByText(/the task waits for its next Recheck/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Done, I chased them" }));
  expect(onDone).toHaveBeenCalledWith("task-store");
  fireEvent.click(screen.getByRole("button", { name: "Answer for them" }));
  fireEvent.change(screen.getByLabelText("What App Review said"), { target: { value: "Approved by email." } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  await waitFor(() => expect(onAnswer).toHaveBeenCalledWith("task-store", "Approved by email.", []));
});

test("a draft or review past Queen's limit names her, owes nothing, and only opens the task (ADR 0249)", () => {
  const onOpenTask = vi.fn();
  const late = {
    task_id: "task-choir",
    task_title: "Spell the choir page",
    worker_name: "Orchard Web",
    needs: "Queen has left this review untouched past her limit, 2026-12-11 16:05 America/New_York (ADR 0249). Ask her at her prompt, or move it yourself.",
    waiting_since: 1_000,
    queen_late: { state: "review" as const, due_at: 1_000 + 7_200 },
  };
  render(<OperatorWaitCard waits={[wait, late]} onOpenTask={onOpenTask} now={(1_000 + 3 * 3_600) * 1_000} />);
  expect(screen.getByRole("heading", { name: "Queen has left 1 task untouched" })).toBeInTheDocument();
  expect(screen.getByText("Review untouched for 3 hours:")).toBeInTheDocument();
  expect(screen.getByText(/Orchard Web · Queen has left this review untouched past her limit/)).toBeInTheDocument();
  // What the operator must do is an item in the list, not part of this notice.
  expect(screen.queryByText(/Sign in to the Entra portal/)).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Done" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Open the task" }));
  expect(onOpenTask).toHaveBeenCalledWith("task-choir");
});

test("with no late work there is no notice", () => {
  const { container } = render(<OperatorWaitCard waits={[wait]} />);
  expect(container).toBeEmptyDOMElement();
});
