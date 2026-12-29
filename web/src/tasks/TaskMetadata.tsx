import type { JiraTaskLink, Task, TaskPriority, TaskState } from "../api";
import { isOpenTaskState, prerequisiteOutstanding } from "../api/tasks";
import { comesBackByItself, laneOf } from "./taskWait";
import TaskCiStatus from "./TaskCiStatus";
import { taskAge, taskAgeTitle, taskCreatedOn } from "./taskAge";
import { repositoryOf } from "./taskBoardModel";

export const stateLabels: Record<TaskState, string> = {
  draft: "Draft",
  ready: "Ready",
  active: "In progress",
  blocked: "Blocked",
  review: "Review",
  awaiting_release: "Awaiting release",
  completed: "Completed",
  abandoned: "Abandoned",
};

export const priorityLabels: Record<TaskPriority, string> = {
  low: "Low",
  normal: "Normal",
  high: "High",
  urgent: "Urgent",
};

/**
 * How many unfinished tasks hold this draft back, or 0 when nothing does.
 *
 * A draft Queen routes behind unfinished work and leaves in Draft waits until
 * that work finishes (ADR 0135); she can also block it (ADR 0152). Read as a plain
 * draft, it looked like work she had never touched, and the operator asked her
 * again. The server decides whose move it is; this only counts what it waits on.
 */
export function draftWaitingOn(task: Task): number {
  if (task.state !== "draft" || task.next_move_owner !== "blocked") return 0;
  return (task.prerequisites ?? []).filter(prerequisiteOutstanding).length;
}

export function taskStateLabel(task: Task): string {
  const waitingOn = draftWaitingOn(task);
  if (waitingOn > 0) return `${task.assigned_worker_id ? "Routed" : "Draft"} · waiting on ${waitingOn} task${waitingOn === 1 ? "" : "s"}`;
  // Returning work to Active reserves its worker before its new briefing is
  // consumed. The lifecycle claim is not evidence of execution yet (ADR 0016).
  if (task.state === "active") {
    if (task.dispatch_state === "queued") return "Awaiting briefing";
    if (task.dispatch_state === "dispatching") return "Sending briefing";
    if (task.dispatch_state === "uncertain") return "Delivery unconfirmed";
  }
  if (task.state === "ready" && task.assigned_worker_id) return "Assigned";
  // Blocked means waiting on another task (ADR 0240). Work waiting on its own
  // date, or on a person, says so.
  if (laneOf(task) === "scheduled") return "Scheduled";
  if (laneOf(task) === "waiting_on_others") return "Waiting on";
  // Finished is not the same as shown to be live. Calling it completed claims
  // more than anyone has established, which is the distinction between
  // committed and deployed drawn everywhere else here.
  //
  // Keyed on evidence rather than on a deployment, because work closed on a
  // nothing-to-deploy claim Queen approved IS verified — somebody looked and
  // agreed there was nothing to ship. Reading deployment_recorded alone called
  // 30 of the 68 rows this touched unverified when they were properly done.
  // Recorded-unverifiable is its OWN label, never "verified". The operator
  // said nobody can now establish where this went; showing it as verified
  // would claim a check that never happened, which is the exact thing the
  // control was added to avoid rather than to enable.
  if (task.state === "completed" && task.closed_unverifiable) return "Finished · unverifiable";
  if (task.state === "completed" && !task.closed_on_evidence) return "Finished · unverified";
  return stateLabels[task.state];
}

export default function TaskMetadata({ task, jiraLink, busy, onRetryJira, operatorToken }: {
  task: Task;
  jiraLink?: JiraTaskLink;
  busy: boolean;
  onRetryJira: (task: Task) => Promise<void>;
  /** Reads CI for work waiting on review or release; without it, no CI row. */
  operatorToken?: string;
}) {
  return (
    <div className="task-metadata-panel">
      {/* No "Swarm" label here. It named the task's source, which is the same
          word on every Swarm-native row, and it held the widest column on the
          board to say it — read by the operator as the worker's name. The Jira
          section below keeps its label, because there it distinguishes. */}
      <section className="task-metadata-section" aria-label="Swarm details">
        <dl>
          <div><dt>Status</dt><dd><span className={`task-state state-${task.state}${task.state === "completed" && task.closed_unverifiable ? " unverifiable" : task.state === "completed" && !task.closed_on_evidence ? " unverified" : draftWaitingOn(task) > 0 ? " waiting" : comesBackByItself(task) ? " scheduled" : ""}`} title={task.state === "completed" && task.closed_unverifiable ? "Finished, and recorded as impossible to verify now. Nobody established where this went; this is a record of that, not evidence that it shipped." : task.state === "completed" && !task.closed_on_evidence ? "The work is finished. Nothing has recorded where it is running, and no nothing-to-deploy claim has been approved, so nothing has shown it to be live." : draftWaitingOn(task) > 0 ? "This draft waits for the unfinished tasks listed on it. It comes back to Queen when they finish; nothing is needed from you until then." : undefined}>{taskStateLabel(task)}</span></dd></div>
          <div><dt>Priority</dt><dd><span className={`task-priority priority-${task.priority}`}>{priorityLabels[task.priority]}</span></dd></div>
          {operatorToken && (task.state === "review" || task.state === "awaiting_release") && <TaskCiStatus task={task} operatorToken={operatorToken} />}
          {/* The date, with the elapsed time in the tooltip. It was the other
              way round until the operator asked for the date: an age answers
              "which of these has gone wrong" but never answers "when was this
              raised", and only one of those can be read off a row. */}
          <div><dt>Created</dt><dd><span className="task-age" title={taskAgeTitle(task.created_at, Date.now())}>{taskCreatedOn(task.created_at, Date.now())}</span></dd></div>
          {/* Where the work is, how long it has sat in this state, and when
              anything last touched it (ADR 0211). */}
          <div><dt>Repository</dt><dd className="task-text-value" title={task.repository?.repository ?? task.workspace}>{repositoryOf(task).label}</dd></div>
          {task.state_entered_at !== undefined && <div><dt>In state</dt><dd title={new Date(task.state_entered_at * 1000).toLocaleString()}>{taskAge(task.state_entered_at, Date.now())}</dd></div>}
          <div><dt>Updated</dt><dd title={new Date(task.updated_at * 1000).toLocaleString()}>{taskAge(task.updated_at, Date.now())}{taskAge(task.updated_at, Date.now()) === "just now" ? "" : " ago"}</dd></div>
        </dl>
      </section>
      {jiraLink && (
        <section className="task-metadata-section task-jira-origin" aria-label={`Jira issue ${jiraLink.issue_key}`}>
          <strong className="task-section-label">Jira</strong>
          <dl>
            <div><dt>Issue</dt><dd>
              {jiraLink.issue_url ? (
                <a href={jiraLink.issue_url} target="_blank" rel="noreferrer" title={`Open ${jiraLink.issue_key} in Jira`}>
                  <strong>{jiraLink.issue_key}</strong><span aria-hidden="true">↗</span>
                </a>
              ) : <strong>{jiraLink.issue_key}</strong>}
            </dd></div>
            <div><dt>Project</dt><dd className="task-text-value" title={jiraLink.project_name}>{jiraLink.project_name}</dd></div>
            <div><dt>Status</dt><dd className="task-text-value">{jiraLink.jira_status_name}</dd></div>
            <div><dt>Assignee</dt><dd className="task-text-value">{jiraLink.jira_assignee_name ?? "Unassigned"}</dd></div>
          </dl>
          {jiraLink.outbound_state && (
            <span
              className={`jira-sync-state ${jiraLink.outbound_state}`}
              title={jiraLink.outbound_state === "conflict"
                ? "Jira changed or rejected a Swarm update. Its current status is shown above; retry only if Swarm should replace it."
                : jiraLink.outbound_state === "uncertain"
                  ? "Jira may already have received this update. Sync before retrying to avoid repeating it."
                  : undefined}
            >
              {jiraLink.outbound_state === "queued" || jiraLink.outbound_state === "dispatching"
                ? "Updating Jira…"
                : jiraLink.outbound_state === "held"
                  ? (task.split_into ?? []).some((piece) => isOpenTaskState(piece.state))
                    ? "Open in Jira until its fix is live"
                    : "Waiting for you to resolve it in Jira"
                  : jiraLink.outbound_state === "declined"
                    ? "Left open in Jira"
                    : jiraLink.outbound_state === "conflict"
                      ? "Jira changed — review before retry"
                      : "Jira result unknown — sync before retry"}
            </span>
          )}
          {(jiraLink.outbound_state === "conflict" || jiraLink.outbound_state === "uncertain") && (
            <button className="text-button jira-sync-retry" type="button" disabled={busy} onClick={() => void onRetryJira(task)}>
              Retry Swarm update
            </button>
          )}
        </section>
      )}
    </div>
  );
}
