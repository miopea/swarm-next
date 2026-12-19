import type { Task, TaskCheck } from "../api/tasks";
import { checkStands } from "./taskChecks";

type Names = ReadonlyMap<string, string>;

/** A task's follow-up checks, on its card: what each reads, its bar, where it
 * stands and what was read (ADR 0324). */
export default function TaskChecks({ task, workerNames, onOpenTask }: {
  task: Task;
  workerNames: Names;
  onOpenTask?: (taskId: string) => void;
}) {
  const checks = task.checks ?? [];
  if (checks.length === 0) return null;
  return <div className="queue-prerequisites">
    <p className="queue-task-meta">{checks.length === 1 ? "Its check" : "Its checks"}</p>
    <ul className="queue-prerequisite-list task-checks" aria-label="Checks of its work">
      {checks.map((check) => <li key={check.id}>
        <div><strong>{checkStands(check, (id) => workerNames.get(id))}</strong></div>
        <p className="queue-task-meta">Reads: {check.what}</p>
        <p className="queue-task-meta">Passes when: {check.pass_when}</p>
        {check.reading && <p className="queue-task-meta">{check.result === "pass" || check.result === "fail" ? "Read" : "Last said"}: {check.reading}</p>}
        {check.follow_up_task_id && onOpenTask && <button type="button" onClick={() => onOpenTask(check.follow_up_task_id ?? "")}>Open the task it filed</button>}
      </li>)}
    </ul>
  </div>;
}

/** Every check still to be read, soonest due first. Each opens the finished
 * task it is kept with. */
export function OpenChecks({ checks, workerNames, onOpenTask }: {
  checks: readonly TaskCheck[];
  workerNames: Names;
  onOpenTask?: (taskId: string) => void;
}) {
  return <section className="open-checks" aria-label="Checks still to be read">
    <p>Short reads that show finished work did what it was for. Swarm gives each to a free worker when it is due, and only one that fails makes a task.</p>
    <ul>
      {checks.map((check) => <li key={check.id}>
        <div>
          {onOpenTask
            ? <button type="button" onClick={() => onOpenTask(check.checks_task_id)}>{check.checks_task_title}</button>
            : <strong>{check.checks_task_title}</strong>}
          <span>{checkStands(check, (id) => workerNames.get(id))}</span>
        </div>
        <p>{check.what}</p>
      </li>)}
    </ul>
  </section>;
}
