import type { TaskPriority, Worker } from "../api";
import type { TaskBoardSort, TaskBoardSource } from "./taskBoardModel";
import type { TaskView } from "./taskView";

export type TaskProjectChoice = { key: string; name: string; url?: string };

type Props = {
  view: TaskView;
  onChange: (change: Partial<TaskView>) => void;
  workers: Worker[];
  projects: TaskProjectChoice[];
  repositories: { key: string; label: string }[];
  openCount: number;
  busy?: boolean;
  onSync?: () => void;
};

const SORT_LABELS: Record<TaskBoardSort, string> = {
  default: "This tab's order",
  queue: "Queue order",
  newest: "Newest first",
  oldest: "Oldest first",
  in_state: "Longest in this state",
  returns: "Comes back soonest",
  updated: "Recently updated",
  priority: "Priority",
  worker: "Worker",
  project: "Jira project",
};

const PRIORITY_LABELS: Record<TaskPriority | "all", string> = {
  all: "Any priority",
  urgent: "Urgent",
  high: "High",
  normal: "Normal",
  low: "Low",
};

export default function TaskBoardControls({ view, onChange, workers, projects, repositories, openCount, busy = false, onSync }: Props) {
  const assignableWorkers = workers.filter((candidate) => candidate.role !== "queen");
  // A repository no open task is in can still be in the address of a shared
  // link; it stays chosen, by its key, rather than silently showing all.
  const knownRepository = view.repository === "all" || repositories.some((choice) => choice.key === view.repository);

  return (
    <div className="task-board-controls">
      <label><span>Find work</span><input value={view.text} type="search" placeholder="Title, description, Jira key, or project" onChange={(event) => onChange({ text: event.target.value })} /></label>
      <label><span>Sort by</span><select value={view.sort} onChange={(event) => onChange({ sort: event.target.value as TaskBoardSort })}>{(Object.keys(SORT_LABELS) as TaskBoardSort[]).map((sort) => <option key={sort} value={sort}>{SORT_LABELS[sort]}</option>)}</select></label>
      <label><span>Repository</span><select value={view.repository} onChange={(event) => onChange({ repository: event.target.value })}>
        <option value="all">All repositories</option>
        {repositories.map((choice) => <option key={choice.key} value={choice.key}>{choice.label}</option>)}
        {!knownRepository && <option value={view.repository}>{view.repository}</option>}
      </select></label>
      <label><span>Worker</span><select value={view.worker} onChange={(event) => onChange({ worker: event.target.value })}><option value="all">All workers</option><option value="unassigned">Unassigned</option>{assignableWorkers.map((candidate) => <option key={candidate.id} value={candidate.id}>{candidate.name}</option>)}</select></label>
      <label><span>Priority</span><select value={view.priority} onChange={(event) => onChange({ priority: event.target.value as TaskView["priority"] })}>{(Object.keys(PRIORITY_LABELS) as (TaskPriority | "all")[]).map((priority) => <option key={priority} value={priority}>{PRIORITY_LABELS[priority]}</option>)}</select></label>
      <label><span>Source</span><select value={view.source} onChange={(event) => {
        const source = event.target.value as TaskBoardSource;
        // Email and Swarm-made work have no Jira project to narrow by.
        onChange(source === "email" || source === "local" ? { source, project: "all" } : { source });
      }}><option value="all">All sources</option><option value="jira">Jira</option><option value="email">Email</option><option value="local">Created in Swarm</option></select></label>
      <fieldset className="task-board-toggles">
        <legend>Only</legend>
        <label><input type="checkbox" checked={view.waitingOnYou} onChange={(event) => onChange({ waitingOnYou: event.target.checked })} /><span>Waiting on you</span></label>
        <label><input type="checkbox" checked={view.recent} onChange={(event) => onChange({ recent: event.target.checked })} /><span>Created in the last 24 hours</span></label>
        <label><input type="checkbox" checked={view.shared} onChange={(event) => onChange({ shared: event.target.checked })} /><span>Shared</span></label>
      </fieldset>
      {projects.length > 0 && (view.source === "all" || view.source === "jira") && <div className="task-project-controls">
        <div className="task-control-heading"><span>Jira projects</span>{onSync && <button type="button" disabled={busy} onClick={onSync}>Sync now</button>}</div>
        <button type="button" className={view.project === "all" ? "selected" : ""} onClick={() => onChange({ project: "all" })}>All projects</button>
        {projects.map((choice) => <div className="task-project-row" key={choice.key}>
          <button type="button" className={view.project === choice.key ? "selected" : ""} onClick={() => onChange({ project: choice.key })}><strong>{choice.key}</strong><span>{choice.name}</span></button>
          {choice.url && <a href={choice.url} target="_blank" rel="noreferrer" aria-label={`Open ${choice.name} in Jira`}>↗</a>}
        </div>)}
      </div>}
      <small>{openCount} open{projects.length ? " · Jira refreshes every minute" : ""} · drag to reorder in queue order, with no filter</small>
    </div>
  );
}
