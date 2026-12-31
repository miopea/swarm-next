import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { DecisionRequest, Task, Worker } from "../api";
import DecisionInbox from "./DecisionInbox";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

test("keeps its accessible name on Activity without repeating the page introduction", async () => {
  render(<DecisionInbox decisions={[]} workers={[]} tasks={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getByRole("region", { name: "What needs you" })).toBeInTheDocument();
  expect(screen.queryByText("One calm queue")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "Activity" }));
  expect(screen.getByRole("region", { name: "What needs you" })).toBeInTheDocument();
});

const pending: DecisionRequest = {
  id: "decision-1",
  hive_id: "hive-1",
  requesting_worker_id: "worker-1",
  task_id: "task-1",
  kind: "input",
  urgency: "time_sensitive",
  title: "Choose the durable route",
  reason: "Two valid paths remain",
  risk: "The wrong choice adds migration work",
  evidence: "Both prototypes pass",
  summary: "Whether to take the durable route now or the minimal one and migrate later.",
  suggested_action: "Use the durable path",
  allowed_actions: ["durable_path", "minimal_path"],
  deadline: null,
  state: "pending",
  resolution_action: null,
  resolution_note: "",
  resolved_by_operator_id: null,
  created_at: 1,
  updated_at: 1,
  resolved_at: null,
  delivery_state: null,
};

const resolved: DecisionRequest = {
  ...pending,
  id: "decision-2",
  task_id: null,
  title: "Approve release",
  urgency: "normal",
  state: "resolved",
  resolution_action: "ship",
  resolution_note: "Checks are green",
  delivery_state: "delivered",
  resolved_by_operator_id: "operator-1",
  resolved_at: 2,
};

test("interview choices and notes survive Activity but never a changed question", () => {
  const question = { header: "Scope", question: "Which scope?", options: ["One", "All"] };
  const decision = { ...pending, questions: [question] };
  const onAnswer = vi.fn();
  const props = { decisions: [decision], tasks: [], workers: [], busy: false, onResolve: vi.fn(), onAnswer };
  const view = render(<DecisionInbox {...props} />);
  fireEvent.click(screen.getByRole("button", { name: "Something else" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Your answer" }), { target: { value: "Only the reviewed rows" } });
  fireEvent.click(screen.getByText("Add an optional note"));
  fireEvent.change(screen.getByRole("textbox", { name: "Anything else the worker should know" }), { target: { value: "Keep the rest unchanged" } });
  fireEvent.click(screen.getByRole("tab", { name: "Activity" }));
  expect(screen.queryByRole("textbox", { name: "Your answer" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: /Needs you/ }));
  expect(screen.getByRole("textbox", { name: "Your answer" })).toHaveValue("Only the reviewed rows");
  expect(screen.getByRole("textbox", { name: "Anything else the worker should know" })).toHaveValue("Keep the rest unchanged");
  expect(screen.getByRole("button", { name: "Send answers" })).toBeEnabled();
  expect(onAnswer).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("tab", { name: "Activity" }));
  view.rerender(<DecisionInbox {...props} decisions={[{ ...decision, questions: [{ ...question, question: "A different scope?" }] }]} />);
  fireEvent.click(screen.getByRole("tab", { name: /Needs you/ }));
  expect(screen.queryByRole("textbox", { name: "Your answer" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Send answers" })).toBeDisabled();
  expect(screen.queryByDisplayValue("Keep the rest unchanged")).not.toBeInTheDocument();
});

const queued = { ...resolved, id: "decision-3", title: "Queued release", delivery_state: "queued" } as DecisionRequest;

test("an order card shows what was said beside the wording a press saves, unopened", () => {
  const order = { said: "you can approve teh undo", saved: "Queen may approve the undo of a release I approved." };
  const card = { ...pending, title: "Record an order", suggested_action: "Record this order", allowed_actions: ["Record this order"], order };
  const props = { tasks: [], workers: [], busy: false, onResolve: vi.fn() };
  const view = render(<DecisionInbox {...props} decisions={[card]} />);
  expect(screen.getByText(order.said).closest("details")).toBeNull();
  expect(screen.getByText("What you said")).toBeInTheDocument();
  expect(screen.getByText("What will be saved as the order").parentElement).toHaveTextContent(order.saved);
  view.rerender(<DecisionInbox {...props} decisions={[{ ...card, order: { said: order.saved, saved: order.saved } }]} />);
  expect(screen.getByText("What you said, saved word for word")).toBeInTheDocument();
  view.rerender(<DecisionInbox {...props} decisions={[{ ...card, order: { saved: order.saved } }]} />);
  expect(screen.queryByText(/What you said/)).not.toBeInTheDocument();
  expect(screen.getByText("What will be saved as the order")).toBeInTheDocument();
});

test("withdrawn requests leave attention and history never presents them as approval", () => {
  const request: DecisionRequest = { ...pending, state: "withdrawn", withdrawal_reason: "The defect was repaired." };
  render(<DecisionInbox decisions={[request]} workers={[]} tasks={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.queryByText(request.title)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  expect(screen.getByText(request.title)).toBeInTheDocument();
  expect(screen.getByText(/The defect was repaired/)).toBeInTheDocument();
  expect(screen.getByText("No operator decision or approval was recorded.")).toBeInTheDocument();
  expect(screen.queryByText("Recorded before delivery tracking")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Durable path" })).not.toBeInTheDocument();
});
const dispatching = { ...resolved, id: "decision-4", title: "Sending release", delivery_state: "dispatching" } as DecisionRequest;
const uncertain = { ...resolved, id: "decision-5", title: "Uncertain release", delivery_state: "uncertain" } as DecisionRequest;
const task = { id: "task-1", title: "Stabilize reloads" } as Task;
const worker = { id: "worker-1", name: "Petal" } as Worker;

test("clarification waits outside actionable count, returns with a reply, and never chooses an answer", async () => {
  const onResolve = vi.fn().mockResolvedValue(undefined);
  const saved = { id: "round-1", decision_id: pending.id, operator_id: "operator",
    question: "Why this route?", asked_at: 10, reply: null, replied_at: null,
    replying_worker_id: null, replying_session_id: null, delivery_state: "queued" } as import("../api").DecisionClarification;
  const read = vi.fn().mockResolvedValue([saved]);
  const ask = vi.fn().mockResolvedValue(saved);
  const props = { workers: [worker], tasks: [task], busy: false, onResolve,
    onFetchClarifications: read, onAskClarification: ask };
  const { rerender } = render(<DecisionInbox {...props} decisions={[pending]} />);
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Ask a question" }));
  fireEvent.change(screen.getByLabelText("What would you like clarified?"), { target: { value: saved.question } });
  fireEvent.click(screen.getByRole("button", { name: "Send question" }));
  await waitFor(() => expect(ask).toHaveBeenCalledTimes(1));
  expect(ask.mock.calls[0][0].id).toBe(pending.id);
  expect(ask.mock.calls[0][2]).toBe(saved.question);
  const waiting: DecisionRequest = { ...pending, clarification: { round_count: 1,
    waiting_clarification_id: saved.id, delivery_state: "queued", latest_reply_at: null, next_move: "requester" } };
  rerender(<DecisionInbox {...props} decisions={[waiting]} />);
  expect(screen.getByRole("tab", { name: "Needs you 0" })).toBeInTheDocument();
  expect(screen.getByText(/waiting for a reply, not an answer from you/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Durable path/ })).toBeEnabled();
  expect(onResolve).not.toHaveBeenCalled();
  const replied = { ...saved, reply: "It avoids a second migration.", replied_at: 11,
    replying_worker_id: "worker-1", replying_session_id: "session" };
  read.mockResolvedValue([replied]);
  rerender(<DecisionInbox {...props} decisions={[{ ...waiting, clarification: {
    ...waiting.clarification!, waiting_clarification_id: null, delivery_state: null,
    latest_reply_at: 11, next_move: "operator" } }]} />);
  expect(screen.getByRole("tab", { name: "Needs you 1" })).toBeInTheDocument();
  expect((await screen.findAllByText(replied.reply))[0]).toBeVisible();
  expect(screen.getByRole("button", { name: "Ask a question" })).toBeInTheDocument();
  expect(onResolve).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: /Durable path/ }));
  await waitFor(() => expect(onResolve).toHaveBeenCalledTimes(1));
});

test.each([
  "Enable FEAST_SIGNUP_ENABLED on staging now",
  "use feature_flag=false until the check passes",
  "FEAST_SIGNUP_ENABLED",
  "Run npm run verify_contract before proceeding",
])("preserves authored action identifiers in recommendation, submission and history: %s", async (action) => {
  const onResolve = vi.fn().mockResolvedValue(undefined);
  const request = { ...pending, allowed_actions: [action], suggested_action: action };
  const props = { tasks: [task], workers: [worker], busy: false, onResolve };
  const view = render(<DecisionInbox {...props} decisions={[request]} />);
  const button = screen.getByRole("button", { name: action });
  expect(button).toHaveClass("primary-action");
  expect(screen.getAllByText(action, { exact: true })).toHaveLength(1);
  expect(button).toHaveAccessibleDescription("Petal recommends");
  fireEvent.click(button);
  await waitFor(() => expect(onResolve).toHaveBeenCalledWith(request, action, "", "inbox_action"));
  view.rerender(<DecisionInbox {...props} decisions={[{ ...request, state: "resolved", resolution_action: action }]} />);
  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  expect(screen.getAllByText(action, { exact: true }).some(node => node.tagName === "STRONG")).toBe(true);
});

test("answers precede supporting evidence while risk remains ahead of the action", () => {
  render(<DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  const action = screen.getByRole("button", { name: "Durable path" });
  const evidence = screen.getByText("Why, and what it rests on");
  expect(screen.getByText(pending.risk).compareDocumentPosition(action) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(action.compareDocumentPosition(evidence) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(evidence.closest("details")).not.toHaveAttribute("open");
});

test("matching advice is shown once on the action without an empty risk divider", () => {
  const request = { ...pending, risk: "", allowed_actions: ["durable_path"], suggested_action: "durable_path" };
  const { container } = render(<DecisionInbox decisions={[request]} tasks={[]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getAllByText("Durable path", { exact: true })).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Durable path" })).toHaveAccessibleDescription("Petal recommends");
  expect(container.querySelector(".decision-ask")).toBeNull();
  expect(container.querySelector(".decision-card > .decision-context")).toBeNull();
  expect(screen.getByRole("button", { name: "Say something else" })).toBeVisible();
});

test("case-sensitive advice never highlights a different authored action", () => {
  render(<DecisionInbox decisions={[{ ...pending, suggested_action: "Set MODE=ReadOnly", allowed_actions: ["Set MODE=readonly"] }]} tasks={[]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getByText("Set MODE=ReadOnly")).toBeVisible();
  expect(screen.getByRole("button", { name: "Set MODE=readonly" })).not.toHaveClass("primary-action");
});

test("resolved history labels advice as historical rather than a new request", () => {
  render(<DecisionInbox decisions={[{ ...resolved, urgency: "time_sensitive" }]} tasks={[]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  expect(screen.getByText("Answered")).toBeVisible();
  expect(screen.getByText("Petal recommended")).toBeVisible();
  expect(screen.queryByText("When ready")).not.toBeInTheDocument();
  expect(screen.queryByText("Time-sensitive")).not.toBeInTheDocument();
  expect(screen.queryByText("Petal recommends")).not.toBeInTheDocument();
});

test("one shared decision lists its other tasks without duplicating the answer or permission", () => {
  const open = vi.fn();
  const shared = { id: "task-2", title: "Verify the fictional mobile flow" } as Task;
  render(<DecisionInbox decisions={[{ ...pending, linked_tasks: [{ task_id: shared.id, decision_id: pending.id, reason: "Needs the same session", created_at: 10 }] }]} tasks={[task, shared]} workers={[worker]} busy={false} onResolve={vi.fn()} onOpenTask={open} />);
  fireEvent.click(screen.getByText("Why, and what it rests on"));
  expect(screen.getByText("Also waiting on this answer")).toBeInTheDocument();
  expect(screen.getByText("This does not extend command approval to these tasks.")).toBeInTheDocument();
  expect(screen.getAllByRole("button", { name: "Durable path" })).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: shared.title }));
  expect(open).toHaveBeenCalledWith(shared.id);
});

test("explicit no preference does not invent, recommend, or submit an answer", () => {
  const onResolve = vi.fn();
  const props = { tasks: [], workers: [worker], busy: false, onResolve };
  const view = render(<DecisionInbox {...props} decisions={[{ ...pending, suggested_action: "" }]} />);
  expect(screen.getByText("No preference")).toBeVisible();
  expect(screen.queryByText(/Petal recommends/)).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "No preference" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Durable path" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Minimal path" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Say something else" })).toBeEnabled();
  expect(onResolve).not.toHaveBeenCalled();
  view.rerender(<DecisionInbox {...props} decisions={[{ ...pending, suggested_action: "durable_path" }]} />);
  expect(screen.queryByText("No preference")).not.toBeInTheDocument();
  expect(screen.getByText("Petal recommends")).toBeVisible();
});

test("long recommendations expand without changing the custom answer", () => {
  const recommendation = "Choose the durable route after verifying the migration. ".repeat(20).trim();
  render(<DecisionInbox decisions={[{ ...pending, suggested_action: recommendation }]} tasks={[]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  const custom = screen.getByRole("button", { name: "Say something else" });
  expect(custom).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(custom);
  expect(custom).toHaveAttribute("aria-expanded", "true");
  const answer = screen.getByLabelText("Tell the worker what to do instead");
  fireEvent.change(answer, { target: { value: "Investigate another approach first" } });
  expect(screen.getByText(recommendation)).toHaveClass("clamped");
  fireEvent.click(screen.getByRole("button", { name: "Show all of the recommendation" }));
  expect(screen.getByText(recommendation)).not.toHaveClass("clamped");
  expect(answer).toHaveValue("Investigate another approach first");
  expect(document.getElementById(custom.getAttribute("aria-controls")!)).toBe(screen.getByRole("group", { name: "Answer in your own words" }));
});

test("optional notes start folded without hiding the risk or choices", () => {
  const { rerender } = render(<DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  const note = screen.getByLabelText("Optional note");
  expect(note.closest("details")).not.toHaveAttribute("open");
  expect(screen.getByText(pending.risk)).toBeVisible();
  expect(screen.getByRole("button", { name: "Durable path" })).toBeVisible();
  fireEvent.change(note, { target: { value: "Keep my condition" } });
  expect(screen.getByText("Edit your note")).toBeInTheDocument();
  rerender(<DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={true} onResolve={vi.fn()} />);
  expect(screen.getByLabelText("Optional note")).toBeDisabled();
  expect(screen.getByLabelText("Optional note")).toHaveValue("Keep my condition");
});

test("names the repository the decision is about, and the ask, without opening the argument", () => {
  // The reported card: Queen raising an approval about another repository. Her
  // own workspace is the Queen directory, so the requester is the wrong source
  // for "which repo is this" — the linked task is the right one.
  const queen = { id: "queen-1", name: "Queen", workspace: "/home/bee/workspaces/queen" } as Worker;
  const platformTask = { id: "task-9", title: "CI never builds packages/app-logger", workspace: "/home/bee/projects/rcg-platform" } as Task;
  const approval = {
    ...pending,
    id: "decision-9",
    requesting_worker_id: "queen-1",
    task_id: "task-9",
    kind: "approval",
    title: "Merge PR #419?",
    suggested_action: "Merge PR #419",
  } as DecisionRequest;

  render(<DecisionInbox decisions={[approval]} tasks={[platformTask]} workers={[queen]} busy={false} onResolve={vi.fn()} />);

  expect(screen.getByText("rcg-platform")).toBeInTheDocument();
  expect(screen.getByTitle("/home/bee/projects/rcg-platform")).toBeInTheDocument();
  expect(screen.queryByText("queen")).not.toBeInTheDocument();

  // The ask is on the card, not the last row of a list under a folded details.
  const ask = screen.getByText(/recommends$/).closest(".decision-ask");
  expect(ask).toHaveTextContent("Merge PR #419");
  expect(ask?.closest("details")).toBeNull();
});

test("falls back to the requesting worker's repository when no task is linked", () => {
  const petal = { id: "worker-1", name: "Petal", workspace: "/home/bee/projects/rcg-admin/" } as Worker;
  const untied = { ...pending, id: "decision-10", task_id: null } as DecisionRequest;

  render(<DecisionInbox decisions={[untied]} tasks={[]} workers={[petal]} busy={false} onResolve={vi.fn()} />);

  expect(screen.getByText("rcg-admin")).toBeInTheDocument();
});

test("keeps resolved history quiet until the operator asks for it", () => {
  render(
    <DecisionInbox
      decisions={[pending, resolved, queued, dispatching, uncertain]}
      tasks={[task]}
      workers={[worker]}
      busy={false}
      onResolve={vi.fn()}
    />,
  );

  expect(screen.getByText("Choose the durable route")).toBeInTheDocument();
  expect(screen.getByText("Petal · Input")).toBeInTheDocument();
  expect(screen.getByText("Stabilize reloads")).toBeInTheDocument();
  expect(screen.queryByText("Approve release")).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  expect(screen.getByText("Approve release")).toBeInTheDocument();
  expect(screen.getAllByText(/Checks are green/)).toHaveLength(4);
  expect(screen.getByText("Delivered to worker")).toBeInTheDocument();
  expect(screen.getByText("Waiting for a quiet moment")).toBeInTheDocument();
  expect(screen.getByText("Sending now")).toBeInTheDocument();
  expect(screen.getByText("Delivery uncertain · worker can retrieve it")).toBeInTheDocument();
});

test("returns the selected action with the operator note", () => {
  const onResolve = vi.fn().mockResolvedValue(undefined);
  render(
    <DecisionInbox
      decisions={[pending]}
      tasks={[task]}
      workers={[worker]}
      busy={false}
      onResolve={onResolve}
    />,
  );

  fireEvent.change(screen.getByLabelText("Optional note"), {
    target: { value: "Use the migration-safe option" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Durable path" }));

  expect(onResolve).toHaveBeenCalledWith(
    pending,
    "durable_path",
    "Use the migration-safe option",
    "inbox_action",
  );
});

test("opens the task that gave a decision its context", () => {
  const onOpenTask = vi.fn();
  render(
    <DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onOpenTask={onOpenTask} onResolve={vi.fn()} />,
  );

  fireEvent.click(screen.getByRole("button", { name: task.title }));
  expect(onOpenTask).toHaveBeenCalledWith(task.id);
});

test.each([false, true])("reveals and focuses a resolved decision with reduced motion=%s", async (reduce) => {
  vi.stubGlobal("matchMedia", vi.fn().mockImplementation((query: string) => ({ matches: query === "(prefers-reduced-motion: reduce)" && reduce, addEventListener: vi.fn(), removeEventListener: vi.fn() })));
  const scrollIntoView = vi.fn();
  Element.prototype.scrollIntoView = scrollIntoView;
  render(
    <DecisionInbox
      decisions={[resolved]}
      tasks={[task]}
      workers={[worker]}
      busy={false}
      focusDecisionId={resolved.id}
      focusRequest={1}
      onResolve={vi.fn()}
    />,
  );

  const card = await screen.findByRole("article", { name: "" });
  await waitFor(() => expect(card).toHaveFocus());
  expect(screen.getByRole("tab", { name: "History" })).toHaveAttribute("aria-selected", "true");
  expect(scrollIntoView).toHaveBeenCalledWith({ behavior: reduce ? "instant" : "smooth", block: "center" });
});

test.each(["resolved", "withdrawn"] as const)("search navigation opens %s history without answer controls", async (state) => {
  const onResolve = vi.fn();
  render(<DecisionInbox decisions={[{ ...pending, state }]} tasks={[]} workers={[]} busy={false}
    focusDecisionId={pending.id} focusRequest={1} onResolve={onResolve} />);
  await waitFor(() => expect(screen.getByRole("article")).toHaveFocus());
  expect(screen.getByRole("tab", { name: "History" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByText(state === "resolved" ? "Answered" : "Withdrawn", { selector: ".decision-urgency" })).toBeVisible();
  expect(screen.queryByRole("button", { name: /Something else/ })).not.toBeInTheDocument();
  expect(onResolve).not.toHaveBeenCalled();
});

test("decision navigation leaves Activity and focuses once after the request arrives", async () => {
  const scrollIntoView = vi.fn();
  Element.prototype.scrollIntoView = scrollIntoView;
  const props = { tasks: [], workers: [], busy: false, onResolve: vi.fn() };
  const { rerender } = render(<DecisionInbox {...props} decisions={[]} />);
  fireEvent.click(screen.getByRole("tab", { name: "Activity" }));
  rerender(<DecisionInbox {...props} decisions={[]} focusDecisionId={pending.id} focusRequest={1} />);
  expect(screen.getByRole("tab", { name: "Needs you 0" })).toHaveAttribute("aria-selected", "true");
  rerender(<DecisionInbox {...props} decisions={[pending]} focusDecisionId={pending.id} focusRequest={1} />);
  await waitFor(() => expect(screen.getByRole("article")).toHaveFocus());
  expect(scrollIntoView).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("tab", { name: "Activity" }));
  rerender(<DecisionInbox {...props} decisions={[{ ...pending }]} focusDecisionId={pending.id} focusRequest={1} />);
  expect(screen.getByRole("tab", { name: "Activity" })).toHaveAttribute("aria-selected", "true");
  expect(scrollIntoView).toHaveBeenCalledTimes(1);
  rerender(<DecisionInbox {...props} decisions={[pending]} focusDecisionId={pending.id} focusRequest={2} />);
  // Preserved forms can retain jsdom's activeElement while hidden; wait for the
  // new navigation frame itself, not an already-true focus assertion.
  await waitFor(() => {
    expect(scrollIntoView).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("article")).toHaveFocus();
  });
});

test("attention tabs support manual keyboard activation without starting reads on focus", () => {
  const onFetchActivity = vi.fn().mockResolvedValue({ entries: [], next_before: null });
  render(<DecisionInbox decisions={[]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} onFetchActivity={onFetchActivity} />);
  const attention = screen.getByRole("tab", { name: "Needs you 0" });
  const parked = screen.getByRole("tab", { name: /^Parked/ });
  const activity = screen.getByRole("tab", { name: "Activity" });
  attention.focus();
  // Parked and History sit between the two, so reaching Activity by arrow is
  // three presses. The property under test is unchanged: focus moves, nothing reads.
  fireEvent.keyDown(attention, { key: "ArrowRight" });
  expect(parked).toHaveFocus();
  fireEvent.keyDown(parked, { key: "ArrowRight" });
  const history = screen.getByRole("tab", { name: "History" });
  expect(history).toHaveFocus();
  fireEvent.keyDown(history, { key: "ArrowRight" });
  expect(activity).toHaveFocus();
  expect(attention).toHaveAttribute("aria-selected", "true");
  expect(activity).toHaveAttribute("tabindex", "-1");
  expect(onFetchActivity).not.toHaveBeenCalled();
  fireEvent.keyDown(activity, { key: "Home" });
  expect(attention).toHaveFocus();
  fireEvent.keyDown(attention, { key: "End" });
  expect(activity).toHaveFocus();
  fireEvent.click(activity);
  expect(activity).toHaveAttribute("tabindex", "0");
  expect(attention).toHaveAttribute("tabindex", "-1");
  expect(screen.getByRole("tabpanel", { name: "Activity" })).toHaveAttribute("id", activity.getAttribute("aria-controls"));
});

test("requires confirmation before dismissing without a proposed action", () => {
  const onResolve = vi.fn().mockResolvedValue(undefined);
  render(
    <DecisionInbox
      decisions={[pending]}
      tasks={[task]}
      workers={[worker]}
      busy={false}
      onResolve={onResolve}
    />,
  );

  fireEvent.change(screen.getByLabelText("Optional note"), {
    target: { value: "The queue changed; review current work again." },
  });
  fireEvent.click(screen.getByRole("button", { name: "Dismiss request" }));
  expect(onResolve).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Confirm dismiss" }));
  expect(onResolve).toHaveBeenCalledWith(
    pending,
    "dismissed",
    "The queue changed; review current work again.",
    "inbox_dismiss",
  );
});

test("counts and displays first-class attention that does not originate as a worker decision", () => {
  render(
    <DecisionInbox
      decisions={[]}
      tasks={[]}
      workers={[]}
      busy={false}
      additionalPendingCount={1}
      attentionCards={<article>Queen needs you</article>}
      onResolve={vi.fn()}
    />,
  );

  expect(screen.getByRole("tab", { name: "Needs you 1" })).toBeInTheDocument();
  expect(screen.getByText("Queen needs you")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Nothing needs your attention" })).not.toBeInTheDocument();
});

test("does not move the card under the operator every time the inbox refreshes", async () => {
  // The operator reported resolving a decision with an action they did not
  // choose. The card was being scrolled and refocused on every change to the
  // decision list, not only when navigation asked for it — so on a busy Hive
  // the card moves between reading an action and clicking it.
  const scrollIntoView = vi.fn();
  Element.prototype.scrollIntoView = scrollIntoView;
  const view = render(
    <DecisionInbox
      decisions={[pending]}
      tasks={[task]}
      workers={[worker]}
      busy={false}
      focusDecisionId={pending.id}
      focusRequest={1}
      onResolve={vi.fn()}
    />,
  );
  // The scroll is scheduled on an animation frame, so the assertion has to
  // outlive one or it measures nothing.
  await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
  scrollIntoView.mockClear();

  // Same focus request, new data — an ordinary live refresh.
  view.rerender(
    <DecisionInbox
      decisions={[pending, resolved]}
      tasks={[task]}
      workers={[worker]}
      busy={false}
      focusDecisionId={pending.id}
      focusRequest={1}
      onResolve={vi.fn()}
    />,
  );

  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  expect(scrollIntoView).not.toHaveBeenCalled();
});

test("names which control the operator used, so a disputed answer can be traced", async () => {
  // A decision was recorded with an action the operator says they did not
  // choose, and nothing captured where the answer arrived from.
  const onResolve = vi.fn().mockResolvedValue(undefined);
  render(
    <DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={onResolve} />,
  );

  fireEvent.click(screen.getByRole("button", { name: "Durable path" }));
  expect(onResolve).toHaveBeenCalledWith(pending, "durable_path", "", "inbox_action");

  await waitFor(() => expect(screen.getByRole("button", { name: "Dismiss request" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Dismiss request" }));
  fireEvent.click(screen.getByRole("button", { name: "Confirm dismiss" }));
  expect(onResolve).toHaveBeenCalledWith(pending, "dismissed", "", "inbox_dismiss");
});

test("offers actions as buttons that cannot submit anything", () => {
  // A button with no type is a submit button. The dismiss control beside these
  // already says so explicitly; the action buttons did not.
  render(
    <DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />,
  );

  for (const label of ["Durable path", "Minimal path"]) {
    expect(screen.getByRole("button", { name: label })).toHaveAttribute("type", "button");
  }
});

test("cannot resolve a decision from the keyboard without choosing an action", async () => {
  // Asked directly: can Enter, Tab, or a focused control resolve a decision
  // without a deliberate press on that specific action? Navigation focuses the
  // card, which is not a control, so Enter there does nothing.
  const onResolve = vi.fn().mockResolvedValue(undefined);
  Element.prototype.scrollIntoView = vi.fn();
  render(
    <DecisionInbox
      decisions={[pending]}
      tasks={[task]}
      workers={[worker]}
      busy={false}
      focusDecisionId={pending.id}
      focusRequest={1}
      onResolve={onResolve}
    />,
  );

  await waitFor(() => expect(document.activeElement).toBe(
    document.querySelector(`[data-decision-id="${pending.id}"]`),
  ));
  fireEvent.keyDown(document.activeElement!, { key: "Enter" });
  fireEvent.keyUp(document.activeElement!, { key: "Enter" });
  expect(onResolve).not.toHaveBeenCalled();

  // Reaching an action still takes an explicit press on that action.
  fireEvent.click(screen.getByRole("button", { name: "Minimal path" }));
  expect(onResolve).toHaveBeenCalledWith(pending, "minimal_path", "", "inbox_action");
});

test("answers an interview instead of offering buttons the asker had to guess", () => {
  // A record carrying questions has no allowed_actions: the asker did not know
  // what to offer, which is why it asked.
  const onAnswer = vi.fn().mockResolvedValue(undefined);
  const interview: DecisionRequest = {
    ...pending,
    id: "decision-interview",
    title: "How wide should the mapping fix go?",
    allowed_actions: [],
    questions: [
      { header: "Scope", question: "How wide?", options: ["This project", "Every project"] },
    ],
  };
  render(
    <DecisionInbox decisions={[interview]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} onAnswer={onAnswer} />,
  );

  expect(screen.getByText("How wide?")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Every project" }));
  fireEvent.click(screen.getByRole("button", { name: "Send answers" }));

  expect(onAnswer).toHaveBeenCalledWith(interview, { Scope: ["Every project"] }, "");
});

test("declining an interview requires a reason the worker can act on", () => {
  // The recorded failure: dismissed with an empty note, so "hold for now" and
  // "stop asking me" were stored identically.
  const onResolve = vi.fn().mockResolvedValue(undefined);
  const interview: DecisionRequest = {
    ...pending,
    id: "decision-interview-2",
    allowed_actions: [],
    questions: [{ header: "Scope", question: "How wide?", options: ["One", "All"] }],
  };
  render(
    <DecisionInbox decisions={[interview]} tasks={[task]} workers={[worker]} busy={false} onResolve={onResolve} onAnswer={vi.fn()} />,
  );

  const decline = screen.getByRole("button", { name: "Decline with a reason" });
  expect(decline).toBeDisabled();

  fireEvent.change(screen.getByLabelText("Reason"), { target: { value: "Holding until the mapping is fixed." } });
  expect(decline).toBeEnabled();
  fireEvent.click(decline);
  expect(onResolve).toHaveBeenCalledWith(interview, "dismissed", "Holding until the mapping is fixed.", "inbox_dismiss");
});

test("lets the operator answer a ruling with something none of the buttons offered", () => {
  // Observed: a request offered three actions and the operator wanted a fourth
  // thing entirely. Pressing the closest button or dismissing were the only
  // ways out, and both lose the answer.
  const onAnswer = vi.fn().mockResolvedValue(undefined);
  render(
    <DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} onAnswer={onAnswer} />,
  );

  fireEvent.click(screen.getByRole("button", { name: "Say something else" }));
  fireEvent.change(screen.getByLabelText("Tell the worker what to do instead"), {
    target: { value: "Add it to the Play Store yourself, using the browser extension" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));

  expect(onAnswer).toHaveBeenCalledWith(
    pending,
    { Answer: ["Add it to the Play Store yourself, using the browser extension"] },
    "",
  );
});

test("will not send an empty answer in place of a button", () => {
  render(
    <DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} onAnswer={vi.fn()} />,
  );

  fireEvent.click(screen.getByRole("button", { name: "Say something else" }));
  expect(screen.getByRole("button", { name: "Send this instead" })).toBeDisabled();
});

test("leads with what is being decided and folds the argument behind it", () => {
  // Raised as: the assessment is way too long and gives no concise analysis of
  // what is being decided. On the live inbox one request ran to roughly five
  // thousand characters of reason, risk and evidence.
  render(
    <DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />,
  );

  expect(screen.getByText(/Whether to take the durable route now/)).toBeInTheDocument();
  // The argument is present and not in the way.
  const argument = screen.getByText("Why, and what it rests on");
  expect(argument).toBeInTheDocument();
  expect(argument.closest("details")).not.toHaveAttribute("open");
  expect(screen.getByText(pending.evidence).closest("details")).toBe(argument.closest("details"));
  expect(screen.getByText(pending.risk).closest("details")).toBeNull();
});

test("a failed custom answer remains visible and can be retried without choosing a quick action", async () => {
  const onAnswer = vi.fn().mockRejectedValueOnce(new Error("Connection interrupted; answer not saved")).mockResolvedValueOnce(undefined);
  const onResolve = vi.fn();
  render(<DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={onResolve} onAnswer={onAnswer} />);
  fireEvent.click(screen.getByRole("button", { name: "Say something else" }));
  fireEvent.change(screen.getByLabelText("Tell the worker what to do instead"), { target: { value: "Do neither; investigate the third route first." } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Connection interrupted");
  expect(screen.getByLabelText("Tell the worker what to do instead")).toHaveValue("Do neither; investigate the third route first.");
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  await waitFor(() => expect(screen.queryByLabelText("Tell the worker what to do instead")).not.toBeInTheDocument());
  expect(onAnswer).toHaveBeenCalledTimes(2);
  expect(onResolve).not.toHaveBeenCalled();
});

test("pending custom answers disable competing decisions and never grant an exact command", async () => {
  let finish!: () => void;
  const onAnswer = vi.fn(() => new Promise<void>(resolve => { finish = resolve; }));
  const onResolve = vi.fn();
  render(<DecisionInbox decisions={[{ ...pending, requested_command: "demo-only-command" }]} tasks={[task]} workers={[worker]} busy={false} onResolve={onResolve} onAnswer={onAnswer} />);
  fireEvent.click(screen.getByRole("button", { name: "Say something else" }));
  fireEvent.change(screen.getByLabelText("Tell the worker what to do instead"), { target: { value: "Do not run this command. Explain the alternative." } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  expect(screen.getByRole("button", { name: "Send this instead" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Durable path" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Dismiss request" })).toBeDisabled();
  expect(screen.getByLabelText("Tell the worker what to do instead")).toBeDisabled();
  expect(onResolve).not.toHaveBeenCalled();
  finish();
  await waitFor(() => expect(screen.queryByLabelText("Tell the worker what to do instead")).not.toBeInTheDocument());
  expect(onAnswer).toHaveBeenCalledOnce();
});

test("a view without answer transport reports a failure instead of silently consuming custom text", async () => {
  render(<DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  fireEvent.click(screen.getByRole("button", { name: "Say something else" }));
  fireEvent.change(screen.getByLabelText("Tell the worker what to do instead"), { target: { value: "Keep my answer" } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Answers cannot be sent from this view");
  expect(screen.getByLabelText("Tell the worker what to do instead")).toHaveValue("Keep my answer");
});

test("a late failed send cannot resurrect an answer resolved by a newer snapshot", async () => {
  let rejectSend!: (reason: Error) => void;
  const onAnswer = vi.fn(() => new Promise<void>((_resolve, reject) => { rejectSend = reject; }));
  const props = { tasks: [task], workers: [worker], busy: false, onResolve: vi.fn(), onAnswer };
  const view = render(<DecisionInbox {...props} decisions={[pending]} />);
  fireEvent.click(screen.getByRole("button", { name: "Say something else" }));
  fireEvent.change(screen.getByLabelText("Tell the worker what to do instead"), { target: { value: "Prepare a preview first" } });
  fireEvent.click(screen.getByRole("button", { name: "Send this instead" }));
  view.rerender(<DecisionInbox {...props} decisions={[{ ...pending, state: "resolved", resolution_action: "answered", resolution_note: "Prepare a preview first", delivery_state: "queued" }]} />);
  rejectSend(new Error("The old response was lost"));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Tell the worker what to do instead" })).not.toBeInTheDocument());
  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(screen.getByText("Waiting for a quiet moment")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Say something else" })).not.toBeInTheDocument();
  expect(onAnswer).toHaveBeenCalledOnce();
});

test("long summaries expand without hiding the ask or losing source text", () => {
  const summary = "A long explanation of the decision. ".repeat(20);
  render(<DecisionInbox decisions={[{ ...pending, summary }]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getByText(pending.suggested_action, { exact: false })).toBeInTheDocument();
  expect(screen.getByText(summary.trim())).toHaveClass("clamped");
  fireEvent.click(screen.getByRole("button", { name: "Show all of the summary" }));
  expect(screen.getByText(summary.trim())).not.toHaveClass("clamped");
});

test("risk preview stays visible and expands without losing the decision or draft", () => {
  const risk = "Changing this field affects existing records. ".repeat(12).trim();
  render(<DecisionInbox decisions={[{ ...pending, risk }]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />);
  const preview = screen.getByText(risk);
  expect(preview.closest(".decision-risk")).not.toBeNull();
  expect(preview.closest("details")).toBeNull();
  expect(preview).toHaveClass("clamped");
  fireEvent.change(screen.getByLabelText("Optional note"), { target: { value: "Preserve existing values" } });
  fireEvent.click(screen.getByRole("button", { name: "Show all of the risk" }));
  expect(preview).not.toHaveClass("clamped");
  expect(screen.getByRole("button", { name: "Durable path" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Show less of the risk" }));
  expect(preview).toHaveClass("clamped");
  expect(screen.getByLabelText("Optional note")).toHaveValue("Preserve existing values");
});

test("action emphasis follows the stated suggestion rather than array order", () => {
  const props = { tasks: [task], workers: [worker], busy: false, onResolve: vi.fn() };
  const view = render(<DecisionInbox {...props} decisions={[{ ...pending, suggested_action: "minimal_path" }]} />);
  expect(screen.getByRole("button", { name: "Minimal path" })).toHaveClass("primary-action");
  expect(screen.getByRole("button", { name: "Durable path" })).not.toHaveClass("primary-action");
  view.rerender(<DecisionInbox {...props} decisions={[{ ...pending, suggested_action: "Ask a follow-up first" }]} />);
  expect(screen.getByRole("button", { name: "Minimal path" })).not.toHaveClass("primary-action");
  expect(screen.getByRole("button", { name: "Durable path" })).not.toHaveClass("primary-action");
});

test("pending notes survive refresh but a resolved request releases its draft", () => {
  const props = { tasks: [task], workers: [worker], busy: false, onResolve: vi.fn() };
  const view = render(<DecisionInbox {...props} decisions={[pending]} />);
  fireEvent.change(screen.getByLabelText("Optional note"), { target: { value: "Keep my context" } });
  view.rerender(<DecisionInbox {...props} decisions={[{ ...pending, updated_at: 5 }]} />);
  expect(screen.getByLabelText("Optional note")).toHaveValue("Keep my context");
  view.rerender(<DecisionInbox {...props} decisions={[{ ...pending, state: "resolved" }]} />);
  expect(screen.queryByLabelText("Optional note")).not.toBeInTheDocument();
  view.rerender(<DecisionInbox {...props} decisions={[pending]} />);
  expect(screen.getByLabelText("Optional note")).toHaveValue("");
});

test("does not push a card the operator is reaching for down the page", () => {
  // The remaining half of the same defect. Scroll and focus were fixed; the
  // list itself still reflowed. The server orders pending decisions newest
  // first, so a decision arriving during an ordinary refresh is inserted ABOVE
  // the ones already on screen and shoves every card below it down by a whole
  // card. An operator mid-reach for an action has that action move, and the
  // click lands on whatever slid into its place — which is exactly the report
  // that opened this task.
  const arriving = { ...pending, id: "decision-9", title: "Arrived while reading", created_at: 9, updated_at: 9 };
  const { rerender } = render(
    <DecisionInbox decisions={[pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />,
  );
  expect(order()).toEqual([pending.id]);

  // The server's order, newest first, as it would arrive from a poll.
  rerender(
    <DecisionInbox decisions={[arriving, pending]} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />,
  );

  // The card that was already on screen has not moved; the new one is below it.
  expect(order()).toEqual([pending.id, arriving.id]);
});

function order() {
  return Array.from(document.querySelectorAll("[data-decision-id]")).map(
    (card) => card.getAttribute("data-decision-id"),
  );
}

/** The list's items in order, a card by its id and a wait as `wait:<task>`. */
function items() {
  return Array.from(document.querySelectorAll(".decision-list > article")).map(
    (item) => item.getAttribute("data-decision-id") ?? `wait:${item.getAttribute("data-wait-task-id")}`,
  );
}

/**
 * ⚠️ ONE LIST (ADR 0255). What a blocked task waits on the operator to do was a
 * block of its own above the cards; the operator chose one list, one item per
 * task. Already waiting when the page opens: time-sensitive first, then the
 * longest waiting. Arriving later: at the bottom, so nothing being read moves.
 */
test("waits are items among the cards, ordered by urgency and then by how long each has waited", () => {
  const older = { ...pending, id: "decision-old", urgency: "normal" as const, created_at: 100 };
  const newer = { ...pending, id: "decision-new", urgency: "normal" as const, created_at: 900 };
  const urgent = { ...pending, id: "decision-urgent", created_at: 950 };
  const owed = { task_id: "task-owed", task_title: "Phase E", worker_name: "Network", needs: "Approve M2", waiting_since: 500 };
  const late = { ...owed, task_id: "task-late", queen_late: { state: "draft" as const, due_at: 1 } };
  const renderWait = vi.fn((wait: { needs: string }) => <p>{wait.needs}</p>);
  const { rerender } = render(
    <DecisionInbox decisions={[urgent, newer, older]} waits={[owed, late]} renderWait={renderWait} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />,
  );
  expect(items()).toEqual(["decision-urgent", "decision-old", "wait:task-owed", "decision-new"]);
  expect(screen.getByText("Approve M2")).toBeInTheDocument();
  // Queen's late work owes the operator nothing, so it is no item here.
  expect(renderWait).not.toHaveBeenCalledWith(expect.objectContaining({ task_id: "task-late" }));

  const arriving = { ...owed, task_id: "task-arriving", waiting_since: 1 };
  rerender(
    <DecisionInbox decisions={[urgent, newer, older]} waits={[arriving, owed]} renderWait={renderWait} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />,
  );
  expect(items()).toEqual(["decision-urgent", "decision-old", "wait:task-owed", "decision-new", "wait:task-arriving"]);

  // Done on the wait, or its card answered: it leaves, and nothing else moves.
  rerender(
    <DecisionInbox decisions={[urgent, newer, older]} waits={[arriving]} renderWait={renderWait} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />,
  );
  expect(items()).toEqual(["decision-urgent", "decision-old", "decision-new", "wait:task-arriving"]);
});

/**
 * ⚠️ A SECOND ASK JOINS THE FIRST (ADR 0255). The task was waiting on the
 * operator when Queen filed a card on it. One item: the card, carrying what
 * the task waits for and what its worker wrote.
 */
test("a wait that joined a card shows on that card, not as an item of its own", () => {
  const joined = {
    task_id: "task-1",
    task_title: "Stabilize reloads",
    worker_name: "Petal",
    needs: "Regenerate the five clients",
    details: "In the console, open Clients and press Regenerate on each.",
    waiting_since: 1,
    asked_on: pending.id,
  };
  const renderWait = vi.fn(() => <p>an item of its own</p>);
  render(
    <DecisionInbox decisions={[pending]} waits={[joined]} renderWait={renderWait} tasks={[task]} workers={[worker]} busy={false} onResolve={vi.fn()} />,
  );
  expect(items()).toEqual([pending.id]);
  expect(renderWait).not.toHaveBeenCalled();
  const card = document.querySelector(`[data-decision-id="${pending.id}"]`) as HTMLElement;
  expect(card).toHaveTextContent("Petal's task also waits on you for");
  expect(card).toHaveTextContent("Regenerate the five clients");
  expect(card).toHaveTextContent("In the console, open Clients and press Regenerate on each.");
  expect(card).toHaveTextContent("Answering this card answers it too, and sends Stabilize reloads back to its worker.");
});

/**
 * Item 48's second door, on the operator's ruling. Three summary cards sit
 * above the list and each appears on live state, so any of them mounting shoved
 * every decision down by a card — between the operator reading an action and
 * pressing it, which is the same harm the inserted-decision fix addressed.
 */
test("a card appearing does not move the decision list", () => {
  const decisions = [pending, { ...pending, id: "decision-9" }];
  const { rerender, container } = render(
    <DecisionInbox
      decisions={decisions}
      tasks={[]}
      workers={[]}
      busy={false}
      attentionCards={null}
      onResolve={vi.fn()}
    />,
  );
  const region = container.querySelector(".decision-attention-cards");
  expect(region).toHaveClass("reserved");

  // The same region, now holding a card. Its height is fixed, so the list
  // below it has not moved.
  rerender(
    <DecisionInbox
      decisions={decisions}
      tasks={[]}
      workers={[]}
      busy={false}
      attentionCards={<div className="queen-attention-card">Queen needs a look</div>}
      onResolve={vi.fn()}
    />,
  );
  expect(container.querySelector(".decision-attention-cards")).toHaveClass("reserved");
  expect(screen.getByText("Queen needs a look")).toBeInTheDocument();
});

/** With nothing waiting there is nothing below to shove, and blank space above
 *  "Nothing needs your attention" would be the oddity the other layout was
 *  rejected for. */
test("reserves nothing when the queue is empty", () => {
  const { container } = render(
    <DecisionInbox decisions={[]} tasks={[]} workers={[]} busy={false} attentionCards={null} onResolve={vi.fn()} />,
  );
  expect(container.querySelector(".decision-attention-cards")).not.toHaveClass("reserved");
  expect(screen.getByText("Nothing needs your attention")).toBeInTheDocument();
});

test("a decision that would grant a command shows the operator that command", () => {
  // THE SAFETY PROPERTY OF THE WHOLE GRANT MECHANISM. The one button lets
  // the worker run this text in its running session (ADR 0129). Approving
  // "Allow the command shown in this request" with no command shown is
  // approving something you cannot read, which is worse than the block it
  // removes — so the command renders, in full, beside the button.
  const command =
    "curl -sS -X POST 'https://example.crm.dynamics.com/api/data/v9.2/EntityDefinitions(LogicalName='\"'\"'contact'\"'\"')/Attributes'";
  const granting: DecisionRequest = {
    ...pending,
    id: "decision-grant",
    kind: "approval",
    questions: [],
    requested_command: command,
    allowed_actions: ["Allow the command shown in this request"],
  };
  render(<DecisionInbox decisions={[granting]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);

  expect(screen.getByText("Command this would allow")).toBeInTheDocument();
  // The WHOLE command, not a truncation: an operator approving the first half
  // of a command has not read what they are allowing.
  expect(screen.getByText(command)).toBeInTheDocument();
  expect(
    screen.getByText(/Grants permission for this exact command, once, for this worker only, in\s+the session that asked/),
  ).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Allow the command shown in this request" })).toBeInTheDocument();
  expect(screen.queryByText("Script it runs")).not.toBeInTheDocument();
});

test("a command that runs a script shows the script and the hash it was approved at", () => {
  // ADR 0129: the grant binds to these bytes, so the operator reads which
  // file and which version of it they are allowing.
  const granting: DecisionRequest = {
    ...pending,
    id: "decision-script",
    kind: "approval",
    questions: [],
    requested_command: "/srv/app/release.sh --slot staging",
    requested_script: { path: "/srv/app/release.sh", sha256: "7c88abc2f5b12572370a09eb9619bed4e7581fdfbe721fbecb68de19eea7cf73" },
    allowed_actions: ["Allow the command shown in this request"],
  };
  render(<DecisionInbox decisions={[granting]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);

  expect(screen.getByText("Script it runs")).toBeInTheDocument();
  expect(screen.getByText("/srv/app/release.sh")).toBeInTheDocument();
  expect(screen.getByText("7c88abc2f5b12572370a09eb9619bed4e7581fdfbe721fbecb68de19eea7cf73")).toBeInTheDocument();
  expect(screen.getByText(/expires when the task leaves the board or the script changes/)).toBeInTheDocument();
});

test("the operator opens a command card's script and reads the text the card pins", async () => {
  // ADR 0187: the card read only a path and a hash. The text is read when
  // the card is opened, and a script Swarm kept no copy of says why.
  const granting: DecisionRequest = {
    ...pending,
    id: "decision-script",
    kind: "approval",
    questions: [],
    requested_command: "/srv/app/release.sh --slot staging",
    requested_script: { path: "/srv/app/release.sh", sha256: "7c88abc2f5b12572370a09eb9619bed4e7581fdfbe721fbecb68de19eea7cf73" },
    allowed_actions: ["Allow the command shown in this request"],
  };
  const withheld: DecisionRequest = { ...granting, id: "decision-withheld" };
  const fetchScript = vi.fn(async (decisionId: string) => decisionId === "decision-script"
    ? { path: "/srv/app/release.sh", sha256: "7c88", text: "#!/bin/sh\nexec ./deploy --slot \"$1\"\n" }
    : { path: "/srv/app/release.sh", sha256: "7c88", withheld: "Line 2 looks like a GitHub token, so no copy was kept and the value is not shown." });
  render(<DecisionInbox decisions={[granting, withheld]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} onFetchScript={fetchScript} />);

  expect(fetchScript).not.toHaveBeenCalled();
  const [first, second] = screen.getAllByText("Read the script");
  fireEvent.click(first);
  expect(await screen.findByText(/exec \.\/deploy --slot "\$1"/)).toBeInTheDocument();
  expect(screen.getByText(/2 lines, as Swarm read them when this was filed/)).toBeInTheDocument();
  expect(fetchScript).toHaveBeenCalledWith("decision-script", expect.any(AbortSignal));
  fireEvent.click(second);
  expect(await screen.findByText(/Line 2 looks like a GitHub token/)).toBeInTheDocument();
  expect(screen.getAllByText(/Allow is refused if it already has/)).toHaveLength(2);
});

test("a command card's script that cannot be loaded says so and keeps the path", async () => {
  const granting: DecisionRequest = {
    ...pending,
    id: "decision-script",
    kind: "approval",
    questions: [],
    requested_command: "/srv/app/release.sh --slot staging",
    requested_script: { path: "/srv/app/release.sh", sha256: "7c88abc2f5b12572370a09eb9619bed4e7581fdfbe721fbecb68de19eea7cf73" },
    allowed_actions: ["Allow the command shown in this request"],
  };
  const fetchScript = vi.fn(async () => { throw new Error("offline"); });
  render(<DecisionInbox decisions={[granting]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} onFetchScript={fetchScript} />);
  fireEvent.click(screen.getByText("Read the script"));
  expect(await screen.findByText("The script could not be loaded here. Read it at its path.")).toBeInTheDocument();
  expect(screen.getByText("/srv/app/release.sh")).toBeInTheDocument();
});

test("a command Swarm filed after a refusal says Swarm asked, not the worker", () => {
  // ADR 0130: only Swarm sets command_refusal, so this line is the one a
  // worker's own request, however it is worded, cannot show.
  const refused: DecisionRequest = {
    ...pending,
    id: "decision-refused",
    kind: "approval",
    questions: [],
    requested_command: "cd /srv/app && ./swap --slot staging",
    command_refusal: { reason: "[Production Deploy]", follows_decision_id: "decision-approval" },
    allowed_actions: ["Allow the command shown in this request"],
  };
  const { unmount } = render(<DecisionInbox decisions={[refused]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);

  expect(screen.getByText("Command auto mode refused")).toBeInTheDocument();
  expect(screen.queryByText("Command this would allow")).not.toBeInTheDocument();
  expect(
    screen.getByText(/Swarm filed this, not the worker, when Claude's auto mode refused it \[Production Deploy\] after your approval on this task\./),
  ).toBeInTheDocument();
  expect(screen.getByText("cd /srv/app && ./swap --slot staging")).toBeInTheDocument();
  unmount();

  render(<DecisionInbox decisions={[{ ...refused, command_refusal: null }]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getByText("Command this would allow")).toBeInTheDocument();
  expect(screen.queryByText(/Swarm filed this, not the worker/)).not.toBeInTheDocument();
});

test("a command card Queen may grant is not in Needs you until she hands it on", () => {
  // ADR 0159, amending ADR 0158: the worker said none of the operator's
  // reasons applies, so the card is Queen's. It is in her queue, not theirs:
  // neither counted nor listed here with an Allow.
  const withQueen: DecisionRequest = {
    ...pending,
    id: "decision-queen",
    kind: "approval",
    questions: [],
    requested_command: "gh pr merge 12 --squash",
    allowed_actions: ["Allow the command shown in this request"],
    operator_reasons: [],
    awaiting_queen: true,
  };
  const { rerender } = render(<DecisionInbox decisions={[withQueen]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getByRole("tab", { name: "Needs you 0" })).toBeInTheDocument();
  expect(screen.queryByText("gh pr merge 12 --squash")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Allow the command shown in this request" })).not.toBeInTheDocument();

  const handedOn = { ...withQueen, awaiting_queen: false, queen_handoff_reason: "It merges past a required check." };
  rerender(<DecisionInbox decisions={[handedOn]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getByRole("tab", { name: "Needs you 1" })).toBeInTheDocument();
  expect(screen.getByText("Queen handed this to you: It merges past a required check.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Allow the command shown in this request" })).toBeInTheDocument();
});

test("a grant Queen made is labelled as hers in history", () => {
  const granted: DecisionRequest = {
    ...resolved,
    id: "decision-queen-granted",
    requested_command: "gh pr merge 12 --squash",
    resolution_action: "Allow the command shown in this request",
    resolved_by_operator_id: null,
    granted_by_queen: "queen-1",
  };
  render(<DecisionInbox decisions={[granted]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  expect(screen.getByText(/Granted by Queen:/)).toBeInTheDocument();
});

test("an ordinary decision shows no command block", () => {
  // A grant panel on a decision that grants nothing is noise, and noise is how
  // an operator learns to skip past the one card where it mattered.
  render(<DecisionInbox decisions={[pending]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.queryByText("Command this would allow")).not.toBeInTheDocument();
});

/**
 * ORDER IS THE RANKING. The operator's screenshot, 2026-08-28, showed the
 * "Briefings waiting their turn" panel — whose own copy says "Nothing is wrong
 * with these" — sitting ABOVE a Queen request asking four questions that block
 * work. Everything in attentionCards renders above the list and therefore
 * claims to outrank it; a panel that is not asking anything must not.
 */
test("panels that are not asking anything render below the requests", () => {
  const { container } = render(
    <DecisionInbox
      decisions={[pending]}
      tasks={[]}
      workers={[]}
      busy={false}
      attentionCards={<p data-testid="urgent">Someone is waiting</p>}
      trailingCards={<p data-testid="benign">Nothing is wrong with these</p>}
      onResolve={vi.fn()}
    />,
  );

  const urgent = container.querySelector('[data-testid="urgent"]');
  const list = container.querySelector(".decision-list");
  const benign = container.querySelector('[data-testid="benign"]');
  expect(urgent).not.toBeNull();
  expect(list).not.toBeNull();
  expect(benign).not.toBeNull();

  // DOCUMENT_POSITION_FOLLOWING: the node passed in comes later in the document.
  if (!urgent || !list || !benign) throw new Error("the three regions must all render");
  expect(urgent.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(list.compareDocumentPosition(benign) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

/**
 * A refused terminal answer says so on the card the operator is looking at.
 *
 * ⚠️ THE WHOLE COMPLAINT IS "I ANSWERED AND NOTHING HAPPENED". Someone reaching
 * this card believes the question is already settled; if the refusal is not on
 * it, their experience is identical to the bug — and worse, the code now
 * believes it is working.
 */
test("tells the operator when an answer typed in a terminal could not be used", () => {
  render(<DecisionInbox decisions={[{
    ...pending,
    refused_native_answer: { reason: "ambiguous", seen_at: 100 },
  }]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);

  expect(screen.getByText(/An answer was typed in this worker's terminal/)).toBeInTheDocument();
  expect(screen.getByText(/cannot tell which one you answered/)).toBeInTheDocument();
});

test("says nothing about refused answers when none was refused", () => {
  render(<DecisionInbox decisions={[pending]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);

  expect(screen.queryByText(/An answer was typed in this worker's terminal/)).not.toBeInTheDocument();
});

/**
 * A resolved question keeps its notice to itself.
 *
 * The notice is an instruction to act. On a question that is already settled it
 * would be an alarm about finished work, which is the failure mode on the other
 * side of this feature.
 */
test("does not carry a refusal notice onto a question that is already resolved", () => {
  // A refusal can be recorded while the question is pending and outlive it:
  // the operator answers here instead, and the row stays. On the Activity tab
  // that notice would tell them to act on something already settled.
  render(<DecisionInbox decisions={[{
    ...resolved,
    refused_native_answer: { reason: "unverified", seen_at: 100 },
  }]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  // Resolved work is in History, so the card has to be ON SCREEN for
  // this to be asserting anything at all. Without this the test passed against a
  // component that renders the notice unconditionally.
  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  expect(screen.getByText("Approve release")).toBeInTheDocument();

  expect(screen.queryByText(/An answer was typed in this worker's terminal/)).not.toBeInTheDocument();
});

/**
 * ⚠️ SAID BEFORE THEY ANSWER, NOT AFTER.
 *
 * The operator answered decision 01a0939d in a worker's terminal and it never
 * cleared: it had no questions, so no capture could ever have matched it, and
 * nothing told them either way. "It never went away." The refusal notice above
 * explains a mistake after the fact; this prevents it.
 *
 * Only when TRUE. An item that cannot be answered in a terminal says nothing,
 * because the control room already works and a second instruction on every
 * item is the noise this feature exists to avoid.
 */
test("offers the terminal only on items a terminal answer can settle", () => {
  render(<DecisionInbox decisions={[{
    ...pending,
    terminal_answerable: true,
  }]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);

  expect(screen.getByText(/You can answer this in .*terminal, or here/)).toBeInTheDocument();
});

test("says nothing about the terminal on an item it cannot settle", () => {
  render(<DecisionInbox decisions={[{ ...pending, terminal_answerable: false }]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.queryByText(/You can answer this in/)).not.toBeInTheDocument();

  // Absent is the same as false: an older Hive that does not send the field
  // must not be read as an invitation.
  render(<DecisionInbox decisions={[pending]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  expect(screen.queryByText(/You can answer this in/)).not.toBeInTheDocument();
});

const parkedTask = {
  id: "task-parked",
  title: "Deferred until the migration lands",
  workspace: "/home/op/projects/swarm-next",
  updated_at: Math.floor(Date.now() / 1000) - 60 * 60 * 30,
  park: "operator_deferral",
} as Task;
const waitingTask = {
  id: "task-waiting",
  title: "Blocked on the vendor answer",
  workspace: "/home/op/projects/bfg-ops-console",
  updated_at: Math.floor(Date.now() / 1000) - 60 * 60 * 3,
  park: "external_condition",
} as Task;

test("waiting on the world is reachable from the tab bar and counts only that", () => {
  render(<DecisionInbox decisions={[]} workers={[]} tasks={[parkedTask, waitingTask]} busy={false} onResolve={vi.fn()} />);
  const parked = screen.getByRole("tab", { name: /^Parked/ });
  expect(parked).toHaveTextContent("1");
  fireEvent.click(parked);
  expect(screen.getByText(/You do not have to do anything/)).toBeInTheDocument();
  expect(screen.getByText("Blocked on the vendor answer")).toBeInTheDocument();
  // Each row offers an action rather than only reading as a list.
  expect(screen.getAllByRole("button", { name: "Open task" })).toHaveLength(1);
});

test("an operator-owed park is not in Parked: it is a Needs you item with Done", () => {
  // ADR 0119. A park the operator owes is something only they can do, so it
  // belongs where they act, not in a list of things nobody can move.
  render(<DecisionInbox decisions={[]} workers={[]} tasks={[parkedTask]} busy={false} onResolve={vi.fn()} />);
  fireEvent.click(screen.getByRole("tab", { name: /^Parked/ }));
  expect(screen.queryByText("Deferred until the migration lands")).not.toBeInTheDocument();
  expect(screen.queryByText("Parked by you")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "I've done this" })).not.toBeInTheDocument();
});

test("an outside wait says who it waits on and when it comes back", () => {
  const outside = {
    id: "task-outside",
    title: "Spectrum outage",
    workspace: "/w/rcg-network",
    updated_at: Math.floor(Date.now() / 1000) - 60,
    wait: { kind: "outside", needs: "X4 back to Available", party: "Spectrum", resume_at: 1_792_500_000, done_at: null, cleared: false },
  } as Task;
  render(<DecisionInbox decisions={[]} workers={[]} tasks={[outside]} busy={false} onResolve={vi.fn()} />);
  fireEvent.click(screen.getByRole("tab", { name: /^Parked/ }));
  expect(screen.getByText("X4 back to Available")).toBeInTheDocument();
  expect(screen.getByText("rcg-network · waiting for Spectrum")).toBeInTheDocument();
  expect(screen.getByText("Today")).toBeInTheDocument();
});

test("a block with no recorded park reason is not listed as parked", () => {
  const prerequisiteBlock = { id: "task-prereq", title: "Waiting on another task", workspace: "/w/x", updated_at: 1 } as Task;
  render(<DecisionInbox decisions={[]} workers={[]} tasks={[prerequisiteBlock]} busy={false} onResolve={vi.fn()} />);
  expect(screen.getByRole("tab", { name: /^Parked/ })).toHaveTextContent("0");
  fireEvent.click(screen.getByRole("tab", { name: /^Parked/ }));
  expect(screen.getByText("Nothing is parked.")).toBeInTheDocument();
});

test("arrow keys reach every tab, including the third one", () => {
  // ⚠️ THE SILENT DEFECT THIS GUARDS. moveTabFocus toggled between exactly two
  // refs, so a third tab rendered and responded to a mouse while being
  // unreachable by keyboard — working, and inaccessible.
  render(<DecisionInbox decisions={[]} workers={[]} tasks={[parkedTask]} busy={false} onResolve={vi.fn()} />);
  const needs = screen.getByRole("tab", { name: /^Needs you/ });
  const parked = screen.getByRole("tab", { name: /^Parked/ });
  const activity = screen.getByRole("tab", { name: "Activity" });

  needs.focus();
  fireEvent.keyDown(needs, { key: "ArrowRight" });
  expect(parked).toHaveFocus();
  fireEvent.keyDown(parked, { key: "ArrowRight" });
  const history = screen.getByRole("tab", { name: "History" });
  expect(history).toHaveFocus();
  fireEvent.keyDown(history, { key: "ArrowRight" });
  expect(activity).toHaveFocus();
  fireEvent.keyDown(activity, { key: "ArrowRight" });
  expect(needs).toHaveFocus();
  fireEvent.keyDown(needs, { key: "ArrowLeft" });
  expect(activity).toHaveFocus();
  fireEvent.keyDown(activity, { key: "Home" });
  expect(needs).toHaveFocus();
  fireEvent.keyDown(needs, { key: "End" });
  expect(activity).toHaveFocus();
});

test("a long handoff note is summarised to one sentence, not dumped whole", () => {
  // ⚠️ THE DEFECT THIS GUARDS. Blocked notes are worker-to-Queen handoffs of
  // several hundred words in markdown; the first version of this panel rendered
  // one whole and the operator got an unscannable wall.
  const wordy = {
    id: "task-wordy",
    title: "Parked with a long note",
    workspace: "/w/x",
    updated_at: Math.floor(Date.now() / 1000) - 3600,
    park: "external_condition",
    blocked_note: "**BLOCKED ON THE OPERATOR'S DEFERRAL**, recorded on another ticket. " + "Then a great deal more detail follows that nobody wants on this screen. ".repeat(20),
  } as Task;
  render(<DecisionInbox decisions={[]} workers={[]} tasks={[wordy]} busy={false} onResolve={vi.fn()} />);
  fireEvent.click(screen.getByRole("tab", { name: /^Parked/ }));
  expect(screen.getByText(/BLOCKED ON THE OPERATOR'S DEFERRAL/)).toBeInTheDocument();
  expect(screen.queryByText(/nobody wants on this screen. Then a great deal more/)).not.toBeInTheDocument();
  // Markdown emphasis is stripped rather than shown raw.
  expect(screen.queryByText(/\*\*BLOCKED/)).not.toBeInTheDocument();
});

test("parked work is grouped by when it comes back, and its filters pick out what matters to the operator", () => {
  const now = Math.floor(Date.now() / 1000);
  const parked = (id: string, title: string, days: number, extra: object = {}, party = "a vendor") => ({
    id, title, workspace: "/w/orchard", updated_at: now - 60, priority: "normal", assigned_worker_id: "worker-1",
    wait: { kind: "outside", needs: "an answer", party, resume_at: now + days * 86_400, done_at: null, cleared: false }, ...extra,
  }) as unknown as Task;
  const petal = { id: "worker-1", name: "Petal", workspace: "/w/orchard" } as Worker;
  render(<DecisionInbox decisions={[]} workers={[petal]} busy={false} onResolve={vi.fn()} tasks={[
    parked("later", "Renew the key", 200),
    parked("week", "[orchard] Read the report", 3, { priority: "high" }),
    parked("soon", "Check the payout", 0.5, {}, "the operator's email"),
  ]} />);
  fireEvent.click(screen.getByRole("tab", { name: /^Parked/ }));

  expect(screen.getAllByRole("heading", { level: 4 }).map((heading) => heading.textContent)).toEqual(["Next 24 hours 1", "Next 7 days 1", "Later 1"]);
  expect(screen.getAllByText("Petal · waiting for a vendor")).toHaveLength(2);
  fireEvent.click(screen.getByRole("button", { name: "High priority 1" }));
  expect(screen.getByText("Read the report")).toBeInTheDocument();
  expect(screen.queryByText("Check the payout")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Mentions you 1" }));
  expect(screen.getByText("Check the payout")).toBeInTheDocument();
  expect(screen.queryByText("Renew the key")).not.toBeInTheDocument();
});

test("a card opened by a link is reported once shown, so answering it does not open History later", async () => {
  Element.prototype.scrollIntoView = vi.fn();
  const onFocused = vi.fn();
  const props = { tasks: [], workers: [], busy: false, onResolve: vi.fn(), onFocused };
  const { rerender } = render(<DecisionInbox {...props} decisions={[pending]} focusDecisionId={pending.id} focusRequest={1} />);
  await waitFor(() => expect(onFocused).toHaveBeenCalledTimes(1));
  rerender(<DecisionInbox {...props} decisions={[{ ...pending, state: "resolved" }]} />);
  expect(screen.getByRole("tab", { name: /^Needs you/ })).toHaveAttribute("aria-selected", "true");
  expect(onFocused).toHaveBeenCalledTimes(1);
});

const titles = () => screen.getAllByRole("heading", { level: 4 }).map((heading) => heading.textContent);

test("finds a waiting request on Needs you and an answered one in History, each by its own search (ADR 0301)", () => {
  const petal = { id: "worker-1", name: "Petal", workspace: "/home/bee/projects/orchard" } as Worker;
  render(<DecisionInbox decisions={[pending, resolved]} tasks={[]} workers={[petal]} busy={false} onResolve={vi.fn()} />);
  const find = screen.getByRole("searchbox", { name: "Find a request" });

  fireEvent.change(find, { target: { value: "DURABLE" } });
  expect(titles()).toEqual(["Choose the durable route"]);
  expect(screen.getByRole("status", { name: "" })).toHaveTextContent("1 request matches");
  fireEvent.change(find, { target: { value: "no request says this" } });
  expect(screen.getByRole("heading", { name: "No matching requests" })).toBeInTheDocument();
  expect(screen.queryAllByRole("heading", { level: 4 })).toEqual([]);

  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  // History's own search starts empty: the other tab's words do not hide it.
  expect(titles()).toEqual(["Approve release"]);
  const findHistory = screen.getByRole("searchbox", { name: "Find in history" });
  fireEvent.change(findHistory, { target: { value: "checks are green" } });
  expect(titles()).toEqual(["Approve release"]);
  fireEvent.change(findHistory, { target: { value: "no request says this" } });
  expect(screen.getByText("Nothing in history contains that.")).toBeInTheDocument();
});

test("searches all history on the server for answers the page does not hold (ADR 0301)", async () => {
  const older = { ...resolved, id: "decision-old", title: "Rotate the orchard key", resolved_at: 1, created_at: 0 };
  const newer = { ...resolved, id: "decision-new", title: "Orchard window", resolved_at: 5 };
  const onSearchHistory = vi.fn().mockResolvedValue([pending, older]);
  render(<DecisionInbox decisions={[pending, newer]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} onSearchHistory={onSearchHistory} />);
  fireEvent.click(screen.getByRole("tab", { name: "History" }));
  fireEvent.change(screen.getByRole("searchbox", { name: "Find in history" }), { target: { value: " Orchard " } });

  // What the page holds shows at once, while all history is searched.
  expect(titles()).toEqual(["Orchard window"]);
  expect(screen.getByText("Searching all history…")).toBeInTheDocument();
  expect(await screen.findByRole("heading", { name: "Rotate the orchard key" })).toBeInTheDocument();
  expect(onSearchHistory).toHaveBeenCalledTimes(1);
  expect(onSearchHistory).toHaveBeenCalledWith("Orchard", expect.any(AbortSignal));
  // Newest answer first, the pending card the server also sent listed once.
  expect(titles()).toEqual(["Orchard window", "Rotate the orchard key"]);
  expect(screen.getByText("2 requests match")).toBeInTheDocument();
});

test("a filter never moves a pending card: cleared, the list is in its first order", () => {
  const first = { ...pending, id: "decision-a", title: "Waiting longest", created_at: 1 };
  const second = { ...pending, id: "decision-b", title: "Waiting since later", created_at: 2 };
  render(<DecisionInbox decisions={[second, first]} tasks={[]} workers={[]} busy={false} onResolve={vi.fn()} />);
  expect(titles()).toEqual(["Waiting longest", "Waiting since later"]);
  const find = screen.getByRole("searchbox", { name: "Find a request" });
  fireEvent.change(find, { target: { value: "since later" } });
  expect(titles()).toEqual(["Waiting since later"]);
  fireEvent.change(find, { target: { value: "" } });
  expect(titles()).toEqual(["Waiting longest", "Waiting since later"]);
});
