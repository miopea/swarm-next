import { authenticatedFetch } from "./request";
import type { Task, TaskSplitPiece, TaskState } from "./tasks";

export type JiraConnectionState =
  | "not_connected"
  | "ready"
  | "network_unavailable"
  | "credentials_invalid"
  | "permission_denied";
export type JiraReadiness = {
  configured: boolean;
  /** Whether this host takes an Atlassian API token typed into Settings, rather than being wired to an OAuth app at start. */
  connection: JiraConnectionState;
  account_name: string | null;
  /** Older servers and privacy-restricted OAuth accounts may omit this. */
  account_address?: string | null;
  /**
   * Unix seconds when this host was handed the current API token.
   *
   * NOT the token's expiry, and not its creation date either — Atlassian tells
   * us neither. It is a LOWER BOUND: the token existed by this moment, so it
   * dies at or before this moment plus a year. `null` when not connected, or
   * when the connection predates the field.
   */
  token_connected_at?: number | null;
};
export type JiraProject = { id: string; key: string; name: string };
export type JiraProjectStatus = { id: string; name: string; category_key: string; recommended_task_state: TaskState };
export type JiraProjectBinding = {
  id: string;
  project_id: string;
  project_key: string;
  project_name: string;
  scope: "hive" | "apiary";
  hive_id: string;
  apiary_id: string | null;
  access_verified: boolean;
  workflow_mapped: boolean;
  auto_sync_assigned: boolean;
  /** Ask the operator before resolving this project's tickets (ADR 0120). */
  confirm_resolution: boolean;
};
export type JiraStatusMapping = { jira_status_id: string; jira_status_name: string; task_state: TaskState };
export type JiraIssue = {
  id: string;
  key: string;
  summary: string;
  description: string;
  status_id: string;
  status_name: string;
  assignee_account_id: string | null;
  assignee_name: string | null;
  updated_at: string;
};
export type JiraTaskLink = {
  issue_id: string;
  issue_key: string;
  issue_url: string | null;
  binding_id: string;
  project_key: string;
  project_name: string;
  task_id: string;
  jira_status_id: string;
  jira_status_name: string;
  jira_assignee_account_id: string | null;
  jira_assignee_name: string | null;
  remote_updated_at: string;
  last_synced_at: number;
  /** "held": the resolution waits for the operator; "declined": they left it open. */
  outbound_state: "queued" | "dispatching" | "held" | "declined" | "conflict" | "uncertain" | null;
};
/** A completed ticket whose Jira resolution waits for the operator (ADR 0120). */
export type HeldJiraResolution = {
  task_id: string;
  issue_key: string;
  project_name: string;
  title: string;
  held_since: number;
  /** When a comment last reached the ticket; null when none ever has. */
  last_reply_at: number | null;
  /** That comment, as it was posted. */
  last_reply: string | null;
  /** The worker's report to Swarm. Never posted. */
  handoff: string | null;
};
/** Where a reply the operator posted stands while Jira has not taken it (ADR 0177). */
export type JiraReplyPosted = {
  /** "queued" with an error: Jira could not be reached and Swarm tries again by itself. */
  state: "queued" | "dispatching" | "conflict" | "uncertain";
  error: string | null;
  posted_at: number;
  resolve: boolean;
  /** Pressed as a staff-only note. Older servers omit it. */
  staff_only?: boolean;
};
/** A reply a worker drafted for a Jira ticket, waiting on the operator (ADR 0177). */
export type JiraReplyAwaiting = {
  task_id: string;
  issue_key: string;
  project_name: string;
  title: string;
  worker_name: string | null;
  /** Who raised the ticket in Jira; null until a sync has read it. */
  requester_name: string | null;
  body: string;
  drafted_at: number;
  /** The ticket's resolution waits for the operator too; the card can do both. */
  resolution_held: boolean;
  /** The task is complete and its resolution goes to Jira once this reply is posted or dropped. */
  resolution_waiting: boolean;
  /** The tasks that carry the ticket's fix and are not live yet; the ticket cannot be resolved while there are any (ADR 0347). */
  open_work: TaskSplitPiece[];
  posted: JiraReplyPosted | null;
  /** The facts Queen could post this draft as herself; empty leaves it to the operator (ADR 0258). */
  queen_may_post_as: ("done" | "deployed" | "needs_information")[];
};
/** What one press did: Jira's answer, and the resolution when one follows the reply. */
export type JiraReplyPress = {
  state: "delivered" | "queued" | "dispatching" | "conflict" | "uncertain";
  error: string | null;
  resolution: string | null;
};
/** Who sees an ordinary comment: whoever raised it too, or everyone who can open the ticket (ADR 0361). */
export type JiraAudience = "requester" | "project";
export type JiraComment = {
  id: string;
  author_name: string;
  body: string;
  created_at: string;
  updated_at: string;
  /** A note the person who raised the ticket does not see. Older servers omit it. */
  staff_only?: boolean;
};
export type JiraCommentDispatch = { state: "queued" | "dispatching" | "delivered" | "conflict" | "uncertain"; error?: string | null };
export type JiraTaskAttachment = { id: string; filename: string; media_type: string; byte_size: number; is_image: boolean };
export type JiraTaskDetail = { summary: string; description: string; attachments: JiraTaskAttachment[] };

export async function fetchJiraTaskDetail(operatorToken: string, taskId: string, signal?: AbortSignal): Promise<JiraTaskDetail> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/task-links/${encodeURIComponent(taskId)}/detail`, { signal });
  return response.json() as Promise<JiraTaskDetail>;
}

export async function fetchJiraTaskAttachment(operatorToken: string, taskId: string, attachmentId: string, signal?: AbortSignal): Promise<Blob> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/task-links/${encodeURIComponent(taskId)}/attachments/${encodeURIComponent(attachmentId)}`, { signal });
  return response.blob();
}

export async function fetchJiraComments(operatorToken: string, taskId: string): Promise<JiraComment[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/task-links/${encodeURIComponent(taskId)}/comments`);
  return response.json() as Promise<JiraComment[]>;
}

export async function fetchJiraAudience(operatorToken: string, issueKey: string): Promise<JiraAudience> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/tickets/${encodeURIComponent(issueKey)}/audience`);
  return ((await response.json()) as { audience: JiraAudience }).audience;
}

export async function addJiraComment(operatorToken: string, taskId: string, body: string, staffOnly = false): Promise<JiraCommentDispatch> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/task-links/${encodeURIComponent(taskId)}/comments`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ body, staff_only: staffOnly }),
  });
  return response.json() as Promise<JiraCommentDispatch>;
}

export async function fetchJiraReadiness(operatorToken: string, signal?: AbortSignal): Promise<JiraReadiness> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/readiness", { signal });
  return response.json() as Promise<JiraReadiness>;
}

export async function connectJiraWithApiToken(
  operatorToken: string,
  credentials: { base_url: string; email: string; api_token: string },
): Promise<JiraReadiness> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/credentials", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(credentials),
  });
  return response.json() as Promise<JiraReadiness>;
}


export async function disconnectJira(operatorToken: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/auth", { method: "DELETE" });
}

export async function fetchJiraProjects(operatorToken: string, query = ""): Promise<JiraProject[]> {
  const params = new URLSearchParams();
  if (query.trim()) params.set("query", query.trim());
  const suffix = params.size ? `?${params}` : "";
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/projects${suffix}`);
  return response.json() as Promise<JiraProject[]>;
}

export async function fetchJiraProjectStatuses(operatorToken: string, projectIdOrKey: string): Promise<JiraProjectStatus[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/projects/${encodeURIComponent(projectIdOrKey)}/statuses`);
  return response.json() as Promise<JiraProjectStatus[]>;
}

export async function fetchJiraBindings(operatorToken: string, signal?: AbortSignal): Promise<JiraProjectBinding[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/bindings", { signal });
  return response.json() as Promise<JiraProjectBinding[]>;
}

export async function fetchJiraTaskLinks(operatorToken: string, signal?: AbortSignal): Promise<JiraTaskLink[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/task-links", { signal });
  const links = await response.json() as unknown;
  return Array.isArray(links) ? links as JiraTaskLink[] : [];
}

export async function retryJiraTaskLink(operatorToken: string, taskId: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/task-links/${encodeURIComponent(taskId)}/retry`, { method: "POST" });
}

export async function createJiraBinding(operatorToken: string, project: JiraProject): Promise<JiraProjectBinding> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/bindings", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ project_id: project.id, project_key: project.key, project_name: project.name }),
  });
  return response.json() as Promise<JiraProjectBinding>;
}

export async function replaceJiraMappings(operatorToken: string, bindingId: string, mappings: JiraStatusMapping[]): Promise<JiraStatusMapping[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/bindings/${encodeURIComponent(bindingId)}/mappings`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ mappings }),
  });
  return response.json() as Promise<JiraStatusMapping[]>;
}

export async function fetchJiraMappings(operatorToken: string, bindingId: string): Promise<JiraStatusMapping[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/bindings/${encodeURIComponent(bindingId)}/mappings`);
  return response.json() as Promise<JiraStatusMapping[]>;
}

export async function setJiraAssignedSync(operatorToken: string, bindingId: string, enabled: boolean): Promise<JiraProjectBinding> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/bindings/${encodeURIComponent(bindingId)}/assigned-sync`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<JiraProjectBinding>;
}

export async function setJiraConfirmResolution(operatorToken: string, bindingId: string, enabled: boolean): Promise<JiraProjectBinding> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/bindings/${encodeURIComponent(bindingId)}/confirm-resolution`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled }),
  });
  return response.json() as Promise<JiraProjectBinding>;
}

export async function fetchHeldJiraResolutions(operatorToken: string, signal?: AbortSignal): Promise<HeldJiraResolution[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/resolutions", { signal });
  return response.json() as Promise<HeldJiraResolution[]>;
}

export async function confirmJiraResolution(operatorToken: string, taskId: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/resolutions/${encodeURIComponent(taskId)}/confirm`, { method: "POST" });
}

export async function leaveJiraTicketOpen(operatorToken: string, taskId: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/resolutions/${encodeURIComponent(taskId)}/leave-open`, { method: "POST" });
}

export async function fetchJiraReplies(operatorToken: string, signal?: AbortSignal): Promise<JiraReplyAwaiting[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/replies", { signal });
  return response.json() as Promise<JiraReplyAwaiting[]>;
}

/** Posts the reply in the operator's words; sent before this answers. */
export async function postJiraReply(operatorToken: string, taskId: string, reply: { body: string; resolve: boolean; staff_only: boolean }): Promise<JiraReplyPress> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/replies/${encodeURIComponent(taskId)}/post`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(reply),
  });
  return response.json() as Promise<JiraReplyPress>;
}

/** Rewrites a drafted reply as the operator says, and returns it unsaved. */
export async function reviseJiraReply(operatorToken: string, taskId: string, body: string, instruction: string): Promise<string> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/replies/${encodeURIComponent(taskId)}/revision`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ body, instruction }),
  });
  const revised = await response.json() as { body: string };
  return revised.body;
}

/** Has Claude write a reply as the operator says. It waits as a draft; nothing is posted. */
export async function writeJiraReply(operatorToken: string, taskId: string, instruction: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/replies/${encodeURIComponent(taskId)}/write`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ instruction }),
  });
}

export async function discardJiraReply(operatorToken: string, taskId: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/replies/${encodeURIComponent(taskId)}/discard`, { method: "POST" });
}

export async function fetchJiraBindingIssues(operatorToken: string, bindingId: string): Promise<JiraIssue[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/bindings/${encodeURIComponent(bindingId)}/issues`);
  return response.json() as Promise<JiraIssue[]>;
}

export async function syncJiraBinding(operatorToken: string, bindingId: string, issueIds: string[]): Promise<Task[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/integrations/jira/bindings/${encodeURIComponent(bindingId)}/sync`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ issue_ids: issueIds }),
  });
  return response.json() as Promise<Task[]>;
}

export async function reconcileJira(operatorToken: string): Promise<void> {
  await authenticatedFetch(operatorToken, "/api/v1/integrations/jira/reconcile", { method: "POST" });
}
