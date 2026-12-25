import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { OutgoingDraft } from "../api";
import OutgoingDraftCards from "./OutgoingDraftCard";

afterEach(cleanup);

const email: OutgoingDraft = {
  id: "draft-1", worker_name: "Garden", thread: null, state: "waiting", error: null, revision: 1, drafted_at: 1_792_700_000,
  content: { kind: "email", to: ["robin@example.test"], cc: [], subject: "Watering", body: "Water it." },
};
const comment: OutgoingDraft = { ...email, id: "draft-2", content: { kind: "jira_comment", issue_key: "HELP-204", body: "Fixed." } };
const mailboxes = [{ id: "account-1", address: "operator@example.test" }];

test("an email goes out to the edited addresses in the edited words", () => {
  const onPress = vi.fn();
  render(<OutgoingDraftCards drafts={[email]} mailboxes={mailboxes} onPress={onPress} onDrop={vi.fn()} />);
  expect(screen.getByText("From operator@example.test")).toBeInTheDocument();
  fireEvent.change(screen.getByRole("textbox", { name: "To" }), { target: { value: "robin@example.test; wren@example.test" } });
  fireEvent.change(screen.getByRole("textbox", { name: "Message" }), { target: { value: "Edited." } });
  const content = { ...email.content, to: ["robin@example.test", "wren@example.test"], body: "Edited." };
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(onPress).toHaveBeenLastCalledWith(email, "send", content, "account-1");
  fireEvent.click(screen.getByRole("button", { name: "Save as Outlook draft" }));
  expect(onPress).toHaveBeenLastCalledWith(email, "save_draft", content, "account-1");
});

test("an email with nobody to go to, or no mailbox, cannot be sent", () => {
  const { rerender } = render(<OutgoingDraftCards drafts={[email]} mailboxes={mailboxes} onPress={vi.fn()} />);
  fireEvent.change(screen.getByRole("textbox", { name: "To" }), { target: { value: " " } });
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  fireEvent.change(screen.getByRole("textbox", { name: "To" }), { target: { value: "robin@example.test" } });
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
  rerender(<OutgoingDraftCards drafts={[email]} mailboxes={[]} onPress={vi.fn()} />);
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
});

test("a Jira post offers no Outlook draft and can be dropped", () => {
  const onDrop = vi.fn();
  render(<OutgoingDraftCards drafts={[comment]} onPress={vi.fn()} onDrop={onDrop} />);
  expect(screen.getByRole("button", { name: "Post comment" })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Save as Outlook draft" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Don’t post" }));
  expect(onDrop).toHaveBeenCalledWith("draft-2");
});

test("a ticket says who it is assigned to, and can go to nobody", () => {
  const onPress = vi.fn();
  const robin = { account_id: "r1", name: "Robin Vale" };
  const content = { kind: "jira_issue" as const, project_key: "HELP", issue_type: "Task", summary: "Map", body: "Blank.", assignee: robin };
  const ticket: OutgoingDraft = { ...email, id: "draft-3", content };
  const { rerender } = render(<OutgoingDraftCards drafts={[ticket]} onPress={onPress} />);
  const person = screen.getByRole("combobox", { name: "Assigned to" });
  expect(person).toHaveDisplayValue("Robin Vale");
  fireEvent.click(screen.getByRole("button", { name: "Create ticket" }));
  expect(onPress).toHaveBeenLastCalledWith(ticket, "send", content, null);
  fireEvent.change(person, { target: { value: "nobody" } });
  fireEvent.click(screen.getByRole("button", { name: "Create ticket" }));
  expect(onPress).toHaveBeenLastCalledWith(ticket, "send", { ...content, assignee: undefined }, null);

  rerender(<OutgoingDraftCards drafts={[{ ...ticket, id: "draft-4", content: { ...content, assignee: undefined } }]} onPress={onPress} />);
  expect(screen.getByText("Not assigned to anyone.")).toBeInTheDocument();
});

test("a result that is not known warns before a second press", () => {
  render(<OutgoingDraftCards drafts={[{ ...comment, state: "uncertain", error: "Jira did not confirm it, so it may have been posted" }]} onPress={vi.fn()} />);
  expect(screen.getByRole("alert")).toHaveTextContent("Check Jira before you press again");
  expect(screen.getByRole("button", { name: "Post comment again" })).toBeEnabled();
});

test("a mailbox that cannot save drafts offers the reconnect", () => {
  const onReconnect = vi.fn();
  render(<OutgoingDraftCards drafts={[{ ...email, state: "refused", error: "draft_permission_missing" }]} mailboxes={mailboxes} onPress={vi.fn()} onReconnect={onReconnect} />);
  fireEvent.click(screen.getByRole("button", { name: "Reconnect for drafts" }));
  expect(onReconnect).toHaveBeenCalled();
});

test("a rewritten draft replaces the operator's view, and an edit survives a refusal", () => {
  const { rerender } = render(<OutgoingDraftCards drafts={[comment]} onPress={vi.fn()} />);
  const box = () => screen.getByRole("textbox", { name: "Comment" });
  fireEvent.change(box(), { target: { value: "Mine." } });
  rerender(<OutgoingDraftCards drafts={[{ ...comment, state: "refused", error: "No.", revision: 3 }]} onPress={vi.fn()} />);
  expect(box()).toHaveValue("Mine.");
  rerender(<OutgoingDraftCards drafts={[{ ...comment, revision: 4, drafted_at: comment.drafted_at + 60, content: { kind: "jira_comment", issue_key: "HELP-204", body: "Rewritten." } }]} onPress={vi.fn()} />);
  expect(box()).toHaveValue("Rewritten.");
});

test("a task for a switchboard agent goes to whom it says, in the edited words", () => {
  const onPress = vi.fn();
  const content = { kind: "switchboard_task" as const, to: "openai", body: "Draw the map.", task_id: "task-1" };
  const task: OutgoingDraft = { ...email, id: "draft-5", worker_name: "Queen", for_task: "Map the garden", content };
  const { rerender } = render(<OutgoingDraftCards drafts={[task]} onPress={onPress} onDrop={vi.fn()} />);
  expect(screen.getByRole("heading", { name: "Ask openai to do this" })).toBeInTheDocument();
  expect(screen.getByText(/It is for “Map the garden”/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Don’t send" })).toBeEnabled();
  fireEvent.change(screen.getByRole("textbox", { name: "What to do" }), { target: { value: "Draw it in blue." } });
  fireEvent.click(screen.getByRole("button", { name: "Send task" }));
  expect(onPress).toHaveBeenLastCalledWith(task, "send", { ...content, body: "Draw it in blue." }, null);
  fireEvent.change(screen.getByRole("textbox", { name: "To" }), { target: { value: " " } });
  expect(screen.getByRole("button", { name: "Send task" })).toBeDisabled();

  rerender(<OutgoingDraftCards drafts={[{ ...task, id: "draft-6", state: "uncertain", error: "It may have been sent" }]} onPress={onPress} />);
  expect(screen.getByRole("alert")).toHaveTextContent("cannot send it twice");
  rerender(<OutgoingDraftCards drafts={[]} results={[{ id: "r", state: "sent", error: null, key: null, link: "https://switchboard.example.test/tasks/1", content }]} />);
  expect(screen.getByRole("heading", { name: "Task sent to openai" })).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "Open on the switchboard" })).toBeInTheDocument();
});

test("a created ticket is named and linked", () => {
  render(<OutgoingDraftCards drafts={[]} results={[{ id: "r", state: "sent", error: null, key: "HELP-205", link: "https://jira.example.test/browse/HELP-205", content: { kind: "jira_issue", project_key: "HELP", issue_type: "Task", summary: "Map", body: "Blank." } }]} />);
  expect(screen.getByRole("heading", { name: "Created HELP-205" })).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "Open in Jira" })).toHaveAttribute("href", "https://jira.example.test/browse/HELP-205");
});
