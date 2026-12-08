import type { Task } from "../api/tasks";

/** The tasks a task's work was split into, each a link to open it (ADR 0227). */
export default function TaskSplitList({ task, onOpenTask }: {
  task: Task;
  onOpenTask?: (taskId: string) => void;
}) {
  const pieces = task.split_into ?? [];
  if (pieces.length === 0) return null;
  return <div className="queue-prerequisites">
    <p className="queue-task-meta">Split into {pieces.length === 1 ? "one task" : `${pieces.length} tasks`}</p>
    <ul className="queue-prerequisite-list" aria-label="Tasks its work was split into">
      {pieces.map((piece) => <li key={piece.task_id}>
        <div>
          {onOpenTask ? <button type="button" onClick={() => onOpenTask(piece.task_id)}>{piece.title}</button> : <strong>{piece.title}</strong>}
          <span className="queue-task-meta">{piece.state.replaceAll("_", " ")}</span>
        </div>
      </li>)}
    </ul>
  </div>;
}
