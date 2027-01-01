import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import type { JiraAudience, OutgoingContent, OutgoingDraft } from "../api";
import JiraDiscussion from "./JiraDiscussion";
import OutgoingDraftCards from "./OutgoingDraftCard";

afterEach(() => cleanup());

const audience = (answer: JiraAudience) => vi.fn().mockResolvedValue(answer);

function draft(content: OutgoingContent): OutgoingDraft {
  return { id: "d1", worker_name: "Ledger", content, thread: null, state: "waiting", error: null, revision: 1, drafted_at: 1 };
}

test("a service desk discussion says who sees a comment, and posts a staff-only note as one", async () => {
  const onAdd = vi.fn().mockResolvedValue({ state: "delivered" });
  const onFetch = vi.fn().mockResolvedValue([
    { id: "1", author_name: "Wren", body: "Locked out.", created_at: "2026-08-18T12:00:00Z", updated_at: "2026-08-18T12:00:00Z", staff_only: true },
  ]);
  render(<JiraDiscussion taskId="t1" issueKey="HELP-7" onFetch={onFetch} onAdd={onAdd} onReadAudience={audience("requester")} />);

  expect(await screen.findByText(/The person who raised it does, and so does everyone/)).toBeInTheDocument();
  expect(await screen.findByText("Staff only")).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Add an update"), { target: { value: "Reset it." } });
  fireEvent.click(screen.getByLabelText("Staff-only note"));
  expect(screen.getByText(/The person who raised it does not/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Post staff-only note" }));
  await waitFor(() => expect(onAdd).toHaveBeenCalledWith("t1", "Reset it.", true));
});

test("a note Jira did not say it kept to staff is not called pending or posted", async () => {
  const onAdd = vi.fn().mockResolvedValue({ state: "conflict", error: "staff_note_not_confirmed" });
  render(<JiraDiscussion taskId="t1" issueKey="HELP-7" onFetch={vi.fn().mockResolvedValue([])} onAdd={onAdd} onReadAudience={audience("requester")} />);
  fireEvent.click(await screen.findByLabelText("Staff-only note"));
  fireEvent.change(screen.getByLabelText("Add an update"), { target: { value: "Reset it." } });
  fireEvent.click(screen.getByRole("button", { name: "Post staff-only note" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("the person who raised it may see it");
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

test("a project without staff-only notes offers none", async () => {
  render(<JiraDiscussion taskId="t1" issueKey="WEB-7" onFetch={vi.fn().mockResolvedValue([])} onAdd={vi.fn()} onReadAudience={audience("project")} />);
  expect(await screen.findByText(/everyone who can open the ticket in Jira/)).toBeInTheDocument();
  expect(screen.queryByLabelText("Staff-only note")).not.toBeInTheDocument();
});

test("when Jira cannot say, the card assumes the requester sees it", async () => {
  render(<OutgoingDraftCards drafts={[draft({ kind: "jira_comment", issue_key: "HELP-7", body: "Hello." })]} onReadAudience={vi.fn().mockRejectedValue(new Error("offline"))} onPress={vi.fn()} />);
  expect(await screen.findByText(/Assume the person who raised it does/)).toBeInTheDocument();
});

test("a staff-only draft cannot be posted where everyone would see it, and the choice is the operator's", async () => {
  const onPress = vi.fn();
  const note = draft({ kind: "jira_comment", issue_key: "WEB-7", body: "Locked.", staff_only: true });
  render(<OutgoingDraftCards drafts={[note]} onReadAudience={audience("project")} onPress={onPress} />);

  expect(await screen.findByText(/this project has no staff-only notes/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Post staff-only note" })).toBeDisabled();
  fireEvent.click(screen.getByLabelText("Staff-only note"));
  fireEvent.click(screen.getByRole("button", { name: "Post comment" }));
  expect(onPress).toHaveBeenCalledWith(note, "send", { kind: "jira_comment", issue_key: "WEB-7", body: "Locked.", staff_only: false }, null);
});
