import { authenticatedFetch } from "./request";

/** What a worker wrote for the operator to send (ADR 0336, ADR 0342). */
export type OutgoingContent =
  | { kind: "email"; to: string[]; cc: string[]; subject: string; body: string }
  | { kind: "email_reply"; task_id: string; body: string }
  | { kind: "jira_comment"; issue_key: string; body: string; staff_only?: boolean }
  | { kind: "jira_issue"; project_key: string; issue_type: string; summary: string; body: string; assignee?: { account_id: string; name: string } }
  | { kind: "switchboard_task"; to: string; body: string; task_id?: string }
  | { kind: "switchboard_message"; to: string; body: string };

export type OutgoingDraft = {
  id: string;
  worker_name: string | null;
  content: OutgoingContent;
  /** The email a reply answers; null for everything else. */
  thread: { sender_name: string; sender_address: string; received_at: number; task_title: string } | null;
  /** The title of the task here that a switchboard task is for. */
  for_task?: string | null;
  state: "waiting" | "sending" | "refused" | "uncertain";
  error: string | null;
  /** Goes up with every change; a press names the one it was shown. */
  revision: number;
  drafted_at: number;
};

export type OutgoingMailbox = { id: string; address: string };
export type OutgoingList = { drafts: OutgoingDraft[]; mailboxes: OutgoingMailbox[] };
export type OutgoingAction = "send" | "save_draft";
export type OutgoingPress = {
  state: "sent" | "saved" | "refused" | "uncertain";
  error: string | null;
  key: string | null;
  link: string | null;
};

export async function fetchOutgoingDrafts(operatorToken: string, signal?: AbortSignal): Promise<OutgoingList> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/outgoing-drafts", { signal });
  return response.json() as Promise<OutgoingList>;
}

/** Sends the operator's edit; whoever takes it has answered before this does. */
export async function sendOutgoingDraft(
  operatorToken: string,
  id: string,
  press: { revision: number; action: OutgoingAction; content: OutgoingContent; account_id: string | null },
): Promise<OutgoingPress> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/outgoing-drafts/${encodeURIComponent(id)}/send`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(press),
  });
  return response.json() as Promise<OutgoingPress>;
}

export async function dropOutgoingDraft(operatorToken: string, id: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/outgoing-drafts/${encodeURIComponent(id)}/drop`, { method: "POST" });
}
