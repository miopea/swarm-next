import { useState } from "react";

import type { Task } from "../api";
import { noteGist } from "../tasks/noteGist";

const HOUR = 3600;
const DAY = 24 * HOUR;

/// The repository a person recognises, out of an absolute workspace path.
function repoName(workspace: string) {
  const trimmed = workspace.replace(/\/+$/, "");
  return trimmed.slice(trimmed.lastIndexOf("/") + 1) || trimmed;
}

function waitedFor(since: number, now: number) {
  const hours = Math.floor((now - since) / HOUR);
  if (hours < 1) return "under an hour";
  if (hours < 24) return `${hours} ${hours === 1 ? "hour" : "hours"}`;
  const days = Math.floor(hours / 24);
  return `${days} ${days === 1 ? "day" : "days"}`;
}

/**
 * Waiting on something outside this Hive: an outside party, a date, or an
 * external-condition park recorded before ADR 0119. Nobody here can move it,
 * and it comes back to its worker by itself when its time arrives.
 *
 * An operator-owed park is NOT here any more. It is something only the
 * operator can do, so it is a Needs you item with Done (ADR 0119).
 */
export function isWaitingOnTheWorld(task: Task) {
  if (task.wait) return (task.wait.kind === "outside" || task.wait.kind === "date") && !task.wait.cleared;
  return task.park === "external_condition";
}

const isHigh = (task: Task) => task.priority === "high" || task.priority === "urgent";
/** Workers write "the operator" for the person reading this page. */
const mentionsOperator = (task: Task) => /\boperator\b/i.test(`${task.wait?.party ?? ""} ${task.wait?.needs ?? ""}`);

const FILTERS = [
  { id: "all", label: "All", keep: () => true },
  { id: "soon", label: "Back within a day", keep: (task: Task, now: number) => Boolean(task.wait?.resume_at && task.wait.resume_at <= now + DAY) },
  { id: "high", label: "High priority", keep: isHigh },
  { id: "you", label: "Mentions you", keep: mentionsOperator },
] as const;
type FilterId = (typeof FILTERS)[number]["id"];

const GROUPS = [
  { label: "Next 24 hours", until: DAY },
  { label: "Next 7 days", until: 7 * DAY },
  { label: "Next 30 days", until: 30 * DAY },
  { label: "Later", until: Number.POSITIVE_INFINITY },
];

function groupOf(task: Task, now: number) {
  const at = task.wait?.resume_at;
  return at ? GROUPS.find((group) => at <= now + group.until)!.label : "No date set";
}

/** The day it comes back, as a person says it. */
function day(at: number, now: number) {
  const date = new Date(at * 1000);
  const today = new Date(now * 1000);
  const days = Math.round((new Date(date).setHours(0, 0, 0, 0) - new Date(today).setHours(0, 0, 0, 0)) / (DAY * 1000));
  if (days <= 0) return "Today";
  if (days === 1) return "Tomorrow";
  if (date.getFullYear() !== today.getFullYear() && days > 30) return date.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
  return date.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" });
}

type Props = {
  tasks: Task[];
  workerNames?: Map<string, string>;
  now?: number;
  onOpenTask?: (taskId: string) => void;
};

/**
 * Work that is waiting on the world, which nothing else on this page shows.
 *
 * ⚠️ THIS EXISTS BECAUSE THE NAGGING STOPPED. Until 07c24d3d a wait was kept in
 * view by being re-raised at Queen over and over; that repetition was the
 * visibility, and bounding it removed the only thing keeping these findable.
 *
 * One line each, by when it comes back, because there can be seventy
 * (ADR 0358). What a worker wrote opens under its line.
 */
export default function ParkedWork({ tasks, workerNames, now = Math.floor(Date.now() / 1000), onOpenTask }: Props) {
  const [filter, setFilter] = useState<FilterId>("all");
  const waiting = tasks.filter(isWaitingOnTheWorld)
    .sort((first, second) => (first.wait?.resume_at ?? Infinity) - (second.wait?.resume_at ?? Infinity) || Number(isHigh(second)) - Number(isHigh(first)));
  const filters = FILTERS.map((entry) => ({ ...entry, count: waiting.filter((task) => entry.keep(task, now)).length }))
    .filter((entry) => entry.id === "all" || entry.count > 0);
  // A filter whose last task went back to its worker is no longer offered.
  const chosen = filters.find((entry) => entry.id === filter) ?? filters[0]!;
  const shown = waiting.filter((task) => chosen.keep(task, now));

  return (
    <section className="parked-work" aria-labelledby="parked-heading">
      <div className="attention-intro">
        <div>
          <h3 id="parked-heading">Work waiting on something outside Swarm</h3>
          <p>Each waits for a person, a company or a date. You do not have to do anything: on the day shown it goes back to its worker, who looks again.{waiting.some(mentionsOperator) ? " Start with Mentions you: what those wait for names you." : ""}</p>
        </div>
      </div>
      {waiting.length === 0 ? <p className="muted">Nothing is parked.</p> : null}
      {filters.length > 1 ? (
        <div className="parked-filters" role="group" aria-label="Parked work shown">
          {filters.map((entry) => <button key={entry.id} type="button" aria-pressed={entry.id === chosen.id} onClick={() => setFilter(entry.id)}>{entry.label} <small>{entry.count}</small></button>)}
        </div>
      ) : null}
      {[...GROUPS.map((group) => group.label), "No date set"].map((label) => {
        const group = shown.filter((task) => groupOf(task, now) === label);
        if (!group.length) return null;
        return (
          <section className="parked-group" key={label} aria-label={label}>
            <h4>{label} <small>{group.length}</small></h4>
            <ul className="parked-list">
              {group.map((task) => <li key={task.id}><ParkedRow task={task} now={now} worker={task.assigned_worker_id ? workerNames?.get(task.assigned_worker_id) : undefined} onOpenTask={onOpenTask} /></li>)}
            </ul>
          </section>
        );
      })}
    </section>
  );
}

function ParkedRow({ task, now, worker, onOpenTask }: { task: Task; now: number; worker?: string; onOpenTask?: (taskId: string) => void }) {
  const at = task.wait?.resume_at;
  const needs = task.wait?.kind === "date" ? noteGist(task.blocked_note) : task.wait?.needs ?? noteGist(task.blocked_note);
  return (
    <details className="parked-row">
      <summary>
        <span className="parked-when">{at ? <><strong>{day(at, now)}</strong><small>{new Date(at * 1000).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}</small></> : <strong>No date</strong>}</span>
        <span className="parked-what">
          {/* The tags name the repository, which the line below says. */}
          <span className="parked-title">{task.title.replace(/^(\[[^\]]*\]\s*)+(?=\S)/, "")}</span>
          <span className="parked-meta">{worker ?? repoName(task.workspace)} · {task.wait?.party ? `waiting for ${task.wait.party}` : "waiting for the date"}</span>
        </span>
        <span className="parked-flags">
          {isHigh(task) ? <span className="parked-flag high">High priority</span> : null}
          {mentionsOperator(task) ? <span className="parked-flag you">Mentions you</span> : null}
        </span>
      </summary>
      <div className="parked-detail">
        {needs ? <p>{needs}</p> : null}
        <p className="muted">{repoName(task.workspace)} · parked {waitedFor(task.state_entered_at ?? task.updated_at, now)}</p>
        <button type="button" className="secondary-button" onClick={() => onOpenTask?.(task.id)}>Open task</button>
      </div>
    </details>
  );
}
