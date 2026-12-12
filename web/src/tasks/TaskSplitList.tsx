import type { Task } from "../api/tasks";

/** The tasks that carry on a closed task's work, each a link to open it: what
 * it was split into (ADR 0227), or the steps it left when it was released
 * (ADR 0266). */
export default function TaskSplitList({ task, onOpenTask }: {
  task: Task;
  onOpenTask?: (taskId: string) => void;
}) {
  const pieces = task.split_into ?? [];
  if (pieces.length === 0) return null;
  return <div className="queue-prerequisites">
    <p className="queue-task-meta">Carried on in {pieces.length === 1 ? "one task" : `${pieces.length} tasks`}</p>
    <ul className="queue-prerequisite-list" aria-label="Tasks that carry on its work">
      {pieces.map((piece) => <li key={piece.task_id}>
        <div>
          {onOpenTask ? <button type="button" onClick={() => onOpenTask(piece.task_id)}>{piece.title}</button> : <strong>{piece.title}</strong>}
          <span className="queue-task-meta">{piece.state.replaceAll("_", " ")}</span>
        </div>
      </li>)}
    </ul>
  </div>;
}
