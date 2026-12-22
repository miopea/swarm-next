import type { SentImage } from "../decisions/answerImages";
import { authenticatedFetch } from "./request";

export type TaskPrerequisite = {
  task_id: string;
  prerequisite_id: string;
  title: string;
  state: TaskState;
  assigned_worker_id: string | null;
  removed: boolean;
  reason: string;
  created_at: number;
};

export function prerequisiteSatisfied(item: TaskPrerequisite): boolean {
  return !item.removed && item.state === "completed";
}

/**
 * Whether a prerequisite still holds back a Draft or a Review (ADR 0135), as
 * the server's `TaskPrerequisite::outstanding` decides it. Only work that can
 * still finish holds it. Abandoned or removed work never will, so it holds
 * nothing. This is not the Blocked test: a Blocked task resumes only once
 * each prerequisite is satisfied.
 */
export function prerequisiteOutstanding(item: TaskPrerequisite): boolean {
  return !item.removed && item.state !== "completed" && item.state !== "abandoned";
}

export type TaskState =
  | "draft"
  | "ready"
  | "active"
  | "blocked"
  | "review"
  /**
   * Finished and accepted, waiting only to ship.
   *
   * OPEN, not closed. The work is not done until it lands, and a recorded
   * deployment closes it without anybody clicking. Enrolling it in
   * CLOSED_TASK_STATES would hide work that has not shipped.
   */
  | "awaiting_release"
  | "completed"
  /** Closed for a reason other than success, so the evidence question never applies. */
  | "abandoned";

/**
 * States in which work is closed, whether or not it succeeded.
 *
 * ONE LIST, because the old test was `state !== "completed"` in six places and
 * every one of them silently meant "still open". Adding a second terminal
 * state would have enrolled abandoned work in every queue, count and worker
 * workload in the product, and nothing would have failed.
 */
export const CLOSED_TASK_STATES: readonly TaskState[] = ["completed", "abandoned"];

export function isClosedTaskState(state: TaskState): boolean {
  return CLOSED_TASK_STATES.includes(state);
}

export function isOpenTaskState(state: TaskState): boolean {
  return !isClosedTaskState(state);
}
/**
 * Who owes the next move on a task.
 *
 * Derived by the server from state and assignment, never stored, so it cannot
 * disagree with them. `blocked` is deliberately NOT `queen`: a hard block —
 * work waiting on another task — is not a move anyone here is failing to make,
 * and folding it into her queue would bury exactly the cases that need a
 * different kind of attention.
 */
export type NextMoveOwner = "worker" | "queen" | "operator" | "blocked" | "release" | "nobody";

/**
 * Who moves the task another task waits on: that task's own next move, its
 * assignee, and its repository (ADR 0248). Past that task's own limit, Queen.
 */
export type WaitMover = { owner: NextMoveOwner; worker_id?: string | null; workspace: string };

export type TaskPriority = "low" | "normal" | "high" | "urgent";

export type TaskClarificationWait = {
  decision_id: string;
  clarification_id: string;
  requesting_worker_id: string;
  requester_is_queen: boolean;
  delivery_state: "queued" | "dispatching" | "delivered" | "uncertain" | "cancelled";
};

/** What a blocked task waits for (ADR 0119; Queen's answer, ADR 0166). */
export type TaskWait = {
  kind: "task" | "decision" | "operator_action" | "outside" | "date" | "queen";
  /** What must happen, in words. */
  needs: string;
  /** Who must act, for an outside wait. */
  party: string | null;
  /** When it comes back by itself, Unix seconds, for an outside or date wait. */
  resume_at: number | null;
  /** When the operator pressed Done, for an operator action, or Queen answered, for a wait on her. */
  done_at: number | null;
  cleared: boolean;
};

/** A repository two or more workers share, by git's common directory. */
export type SharedRepository = {
  repository: string;
  /** The repository's folder name. */
  label: string;
};

export type SharedTaskMark = SharedRepository & {
  /** Its workers, in the order Swarm offers them work. */
  workers: { id: string; name: string }[];
};

/** Where a Ready task stands in the order work is handed out, and why (ADR 0262). */
export type ReadyPlace = {
  /** Its place among every Ready task that can start, from 1. */
  place: number;
  /** Its place in its own queue: its worker's, or its shared repository's. */
  queue_place: number;
  tier: "placed" | "urgent" | "due_soon" | "waited_too_long" | "high" | "normal" | "low";
  /** How many open tasks wait on it. */
  frees: number;
  /** Who placed this task itself, or null when the ranking decides. */
  placed_by: "operator" | "queen" | null;
  /** Why it stands there, in words. */
  reason: string;
};

/** Who a task matters to (ADR 0263). */
export type TaskImpact = "broken_now" | "security" | "dated_launch" | "improvement" | "tidy_up";

/** When a task is due and who it affects. The order reads only what is confirmed (ADR 0263). */
export type TaskImportance = {
  /** A day, as YYYY-MM-DD, in the operator's own time zone. */
  due_on?: string | null;
  impact?: TaskImpact | null;
  /** What somebody proposed and nobody has answered. `by` is null when the operator's own record made it. */
  proposed?: { due_on?: string | null; impact?: TaskImpact | null; reason: string; by: string | null; at: number } | null;
};

/** The board lanes of blocked work (ADR 0210, ADR 0240). "waiting_on_others" is the Waiting on tab. */
export type TaskLane = "blocked" | "scheduled" | "waiting_on_others";

/**
 * A follow-up check, kept with the finished task whose work it reads (ADR
 * 0222, ADR 0324). Its clock starts at the deployment it names; `due_at` is
 * absent until then.
 */
export type TaskCheck = {
  id: string;
  checks_task_id: string;
  checks_task_title: string;
  what: string;
  after_seconds: number;
  environment: "development" | "production";
  pass_when: string;
  /** The one worker that can read it, when only one can. */
  stays_with?: string | null;
  started_at?: number | null;
  due_at?: number | null;
  /** The worker Swarm has given it to, until it answers. */
  with_worker?: string | null;
  /** "task" took more than a read and became one; "dropped" was not read. */
  result?: "pass" | "fail" | "task" | "dropped" | null;
  /** What was read, or what was last said of one that comes back. */
  reading?: string | null;
  closed_at?: number | null;
  follow_up_task_id?: string | null;
};

/** A task a task's work was split into, as the board links it (ADR 0227). */
export type TaskSplitPiece = {
  task_id: string;
  title: string;
  state: TaskState;
};

export type Task = {
  id: string;
  hive_id: string;
  title: string;
  description: string;
  /**
   * One line from the operator about how this task should be approached rather
   * than what it contains — "interview me first", "analyse this, do not act on
   * it". Empty when the operator has not said anything.
   */
  operator_instruction: string;
  /** Whether anyone has recorded where this work is running. */
  deployment_recorded?: boolean;
  /** Deployment recorded, or a nothing-to-deploy claim Queen approved. Either closes a task. */
  closed_on_evidence?: boolean;
  /**
   * The operator recorded that this work cannot NOW be shown to be live.
   *
   * A third outcome, not a kind of evidence. It takes a task out of the
   * waiting-on-evidence queue because nothing is coming, and it must never be
   * rendered as verified: nobody checked, and the record says so.
   */
  closed_unverifiable?: boolean;
  /** Whether any Swarm worker has ever acted on this task. False for a Jira issue mirrored in. */
  worked_here?: boolean;
  priority: TaskPriority;
  workspace: string;
  state: TaskState;
  next_move_owner?: NextMoveOwner;
  clarification_waits?: TaskClarificationWait[];
  review_request_id?: string | null;
  review_request?: string | null;
  /** Recorded on the current block; not an inferred current dependency. */
  blocked_note?: string | null;
  /** Explicit recorded hold deadline, Unix seconds; not inferred from prose. */
  blocked_until?: number | null;
  /**
   * Why this blocked task is waiting, when a review recorded a reason.
   *
   * Read live from the review receipt rather than stored, so a task that MOVES
   * stops being parked without anything clearing a flag. Absent for a block
   * waiting on a prerequisite task, which is neither a park nor a wait.
   */
  park?: "operator_deferral" | "external_condition" | null;
  /**
   * What this blocked task waits for and who must act (ADR 0119). Read from
   * the wait recorded with the current block, so it is absent once the task
   * moves. `cleared` is as of when it was read.
   */
  wait?: TaskWait | null;
  /**
   * The board lane of a blocked task, read by the server (ADR 0210, ADR 0240):
   * "blocked" waits on another task, wherever that task waits; "scheduled" on
   * its own date or a Check's time; "waiting_on_others" on a person: the
   * operator, Queen, a decision or someone off the board. Absent when not
   * blocked.
   */
  lane?: TaskLane;
  /**
   * The task a Blocked task waits on, for its row, and that task's own date
   * when it has one (ADR 0240). A Review or a Draft behind a prerequisite
   * names it too, with who moves that task next (ADR 0248), and so does
   * merged work whose release waits for a task (ADR 0280). Absent otherwise.
   */
  lane_through?: { task_id: string; title: string; returns_at?: number | null; moved_by?: WaitMover | null } | null;
  /** The follow-up checks kept with it (ADR 0324). Absent when it has none. */
  checks?: TaskCheck[];
  /** Its place in the order (ADR 0262). Absent until it is Ready and can start. */
  ready_order?: ReadyPlace | null;
  /** Why it is Ready after it started, and when (ADR 0270). Absent on every other task. */
  set_aside?: { why: string; at: number } | null;
  /** When it is due and who it affects (ADR 0263). Absent while its record says neither. */
  importance?: TaskImportance | null;
  /** The tasks its work was split into (ADR 0227). Absent on every other task. */
  split_into?: TaskSplitPiece[];
  prerequisites?: TaskPrerequisite[];
  assigned_worker_id: string | null;
  assigned_session_id: string | null;
  /**
   * Shared by the workers of one repository (ADR 0198): no worker holds it,
   * and Swarm hands it to the first of `workers` to rest with no better-placed
   * work of its own. Present on the board's list only.
   */
  shared?: SharedTaskMark;
  /** Why this task was given to its worker alone, in a shared repository. */
  pin?: { worker_id: string; reason: string };
  /**
   * The repository its workspace is worked in, by git's common directory, so
   * one repository's several folders read as one. Present on the board's list
   * only, and absent where no worker works in that folder.
   */
  repository?: SharedRepository;
  /** When it entered its current state, Unix seconds. On the board's list only. */
  state_entered_at?: number;
  dispatch_state?: "queued" | "dispatching" | "delivered" | "uncertain" | null;
  outcome_delivery_state?: "queued" | "dispatching" | "delivered" | "uncertain" | null;
  position: number;
  created_at: number;
  updated_at: number;
};

export type TaskActivityKind = "created" | "details_updated" | "state_changed" | "assigned" | "unassigned" | "removed" | "restored" | "corrected" | "amended";
export type TaskActivityActorKind = "operator" | "worker" | "jira" | "email" | "system";

export type TaskActivity = {
  sequence: number;
  task_id: string;
  kind: TaskActivityKind;
  from_state: TaskState | null;
  to_state: TaskState | null;
  note: string;
  occurred_at: number;
  actor_kind: TaskActivityActorKind;
  actor_id: string | null;
};

export type TaskActivityPage = { events: TaskActivity[]; truncated: boolean };

export type TaskDraftInput = {
  title: string;
  description: string;
  priority: TaskPriority;
  worker_id: string;
};

export type TaskUpdateInput = Partial<Omit<TaskDraftInput, "worker_id">> & {
  workspace?: string;
  operator_instruction?: string;
  /** Null takes it off, and leaving it out keeps it (ADR 0263). */
  due_on?: string | null;
  impact?: TaskImpact | null;
};
export type TaskCreateInput = Omit<TaskDraftInput, "worker_id"> & { workspace: string };

export async function fetchTasks(operatorToken: string, signal?: AbortSignal): Promise<Task[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/tasks", { signal });
  return response.json() as Promise<Task[]>;
}

export async function changeTaskPrerequisite(operatorToken: string, taskId: string, input: {
  prerequisite_id: string;
  operation: "add" | "remove";
  reason: string;
}, signal?: AbortSignal): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/prerequisites`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(input), signal,
  });
  return response.json() as Promise<Task>;
}

/**
 * Settled work — abandoned, or completed with evidence or a recorded
 * unverifiable closure. Deliberately NOT part of the board list.
 *
 * The control room reloads its whole snapshot on every task event, and settled
 * work is the large majority of a long-lived Hive: measured on the operator's
 * board, 462 of 561 tasks and 1,411 KB of the 1,711 KB. The board renders it
 * inside a collapsed panel, so it was reloaded constantly and looked at rarely.
 * This is fetched once per page load, and again when that panel is opened.
 */
export async function fetchSettledTasks(operatorToken: string): Promise<Task[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/tasks/settled");
  return response.json() as Promise<Task[]>;
}

/** The checks still to be read, soonest due first (ADR 0324). */
export async function fetchOpenChecks(operatorToken: string, signal?: AbortSignal): Promise<TaskCheck[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/checks", signal ? { signal } : undefined);
  return response.json() as Promise<TaskCheck[]>;
}

export async function fetchTaskActivity(operatorToken: string, taskId: string, limit = 30, signal?: AbortSignal, before?: number): Promise<TaskActivityPage> {
  const response = await authenticatedFetch(
    operatorToken,
    `/api/v1/tasks/${encodeURIComponent(taskId)}/activity?limit=${encodeURIComponent(String(limit))}${before === undefined ? "" : `&before=${encodeURIComponent(String(before))}`}`,
    signal ? { signal } : undefined,
  );
  return response.json() as Promise<TaskActivityPage>;
}

export async function fetchRecentTaskActivity(operatorToken: string, limit = 100, signal?: AbortSignal): Promise<TaskActivityPage> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/activity?limit=${encodeURIComponent(String(limit))}`, { signal });
  return response.json() as Promise<TaskActivityPage>;
}

export async function reorderTasks(operatorToken: string, taskIds: string[]): Promise<Task[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/tasks/order", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ task_ids: taskIds }),
  });
  return response.json() as Promise<Task[]>;
}

/** Puts a Ready task just above `before`, or first when that is left out (ADR 0262). */
export async function placeTask(operatorToken: string, taskId: string, before?: string): Promise<Task[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/place`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(before === undefined ? {} : { before }),
  });
  return response.json() as Promise<Task[]>;
}

/** Lets the ranking decide a placed task's place again. */
export async function clearTaskPlace(operatorToken: string, taskId: string): Promise<Task[]> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/place`, { method: "DELETE" });
  return response.json() as Promise<Task[]>;
}

export async function createTask(operatorToken: string, input: TaskCreateInput): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/tasks", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(input),
  });
  return response.json() as Promise<Task>;
}

export async function updateTask(operatorToken: string, taskId: string, input: TaskUpdateInput): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(input),
  });
  return response.json() as Promise<Task>;
}

export async function recordTaskUnverifiable(operatorToken: string, taskId: string, note: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/unverifiable`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ note }),
  });
}

export async function fetchRemovedTasks(operatorToken: string): Promise<Task[]> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/tasks/removed");
  return response.json() as Promise<Task[]>;
}

export async function removeTask(operatorToken: string, taskId: string): Promise<void> {
  await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}`, {
    method: "DELETE",
  });
}

export async function restoreTask(operatorToken: string, taskId: string): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/restore`, {
    method: "POST",
  });
  return response.json() as Promise<Task>;
}

/**
 * The operator pressing Done on what a blocked task was waiting on them for
 * (ADR 0119). The task goes back to its worker if nothing else holds it.
 *
 * Not a plain transition: the server also deletes an operator-owed park's
 * receipt, so the next unrelated block is not read as a park.
 */
export async function completeTaskWait(operatorToken: string, taskId: string): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/wait-done`, {
    method: "POST",
  });
  return response.json() as Promise<Task>;
}

/**
 * The operator's answer in their own words to what a task waits on them for,
 * instead of Done (ADR 0196), with any screenshots beside it (ADR 0335). The
 * task comes back to its worker with it.
 */
export async function answerTaskWait(operatorToken: string, taskId: string, answer: string, images: SentImage[] = []): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/wait-answer`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(images.length ? { answer, images } : { answer }),
  });
  return response.json() as Promise<Task>;
}

export async function transitionTask(operatorToken: string, taskId: string, state: TaskState, note = ""): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/state`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ state, note }),
  });
  return response.json() as Promise<Task>;
}

/** The moves each state allows, and the range a wait's time must fall in (ADR 0239). */
export type TaskMoves = {
  moves: Record<TaskState, TaskState[]>;
  /** A date or a Recheck is this many seconds ahead, at least and at most. */
  wait_seconds: { min: number; max: number };
};

/**
 * Reads the lifecycle's moves from the server, so the task view offers what
 * the store accepts rather than keeping its own copy of the rule (ADR 0239).
 */
export async function fetchTaskMoves(operatorToken: string, signal?: AbortSignal): Promise<TaskMoves> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/tasks/moves", { signal });
  return response.json() as Promise<TaskMoves>;
}

/**
 * Changes what a Blocked task waits on, in place, from the same note lines a
 * block takes (ADR 0239). The task stays Blocked and its worker is not woken.
 */
export async function changeTaskWait(operatorToken: string, taskId: string, note: string): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/wait`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ note }),
  });
  return response.json() as Promise<Task>;
}

/**
 * Assigns a task to a worker. `shared` routes it to that worker's repository
 * instead, where two or more workers share it; without it, a worker in a
 * shared repository is pinned the task "chosen by the operator" (ADR 0198).
 */
export async function assignTask(operatorToken: string, taskId: string, workerId: string | null, shared = false): Promise<Task> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/tasks/${encodeURIComponent(taskId)}/assignment`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(shared ? { worker_id: workerId, shared } : { worker_id: workerId }),
  });
  return response.json() as Promise<Task>;
}
