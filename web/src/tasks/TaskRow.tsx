import type { DragEvent } from "react";

import type { Task, Worker } from "../api";
import { TASK_TABS, enteredStateAt, readyOrderLine, repositoryOf, setAsideLine, tabOf } from "./taskBoardModel";
import { priorityLabels } from "./TaskMetadata";
import { taskAge } from "./taskAge";
import { dueDay } from "./taskImportance";
import { waitLine, waitingBehindLine } from "./taskWait";

type Props = {
  task: Task;
  workers: readonly Worker[];
  open: boolean;
  /** The id of the card the row opens, for aria-controls. */
  cardId: string;
  now: number;
  /**
   * The row's worker holds it, in a list that also has the work its repository
   * shares, so the row says whose it is.
   */
  own?: boolean;
  onToggle: () => void;
  onOpenNeedsYou?: () => void;
  /** Drag to reorder, when the tab is in queue order with nothing filtered. */
  draggable: boolean;
  dropTarget: boolean;
  onDragStart: (taskId: string) => void;
  onDragEnd: () => void;
  onDragTarget: () => void;
  onDragLeave: () => void;
  onDropBefore: () => void;
};

function forHowLong(since: number, now: number) {
  const age = taskAge(since, now);
  return age === "just now" ? "under a minute" : age;
}

function updatedAgo(at: number, now: number) {
  const age = taskAge(at, now);
  return age === "just now" ? "Updated just now" : `Updated ${age} ago`;
}

/**
 * One task on one line: title, repository, how long it has been in its state,
 * worker and priority, its due date (ADR 0263), with a blocked task's wait in a few words (ADR 0211)
 * or a Ready task's place in its queue and why (ADR 0262), after what it made
 * way for if it had started (ADR 0270).
 * Its title opens the full card under it.
 */
export default function TaskRow({ task, workers, open, cardId, now, own = false, onToggle, onOpenNeedsYou, draggable, dropTarget, onDragStart, onDragEnd, onDragTarget, onDragLeave, onDropBefore }: Props) {
  const tab = tabOf(task);
  const stateName = TASK_TABS.find((candidate) => candidate.id === tab)?.label ?? task.state;
  const holder = task.shared
    ? "Shared"
    : task.assigned_worker_id
      ? workers.find((worker) => worker.id === task.assigned_worker_id)?.name ?? "Assigned"
      : "Unassigned";
  const wait = waitLine(task) ?? waitingBehindLine(task, workers) ?? readyOrderLine(task);
  // A Ready task's own line may already say the date.
  const dueOn = task.importance?.due_on;
  const saysDue = task.ready_order?.tier === "due_soon" && wait === readyOrderLine(task);
  const setAside = setAsideLine(task);
  const waitingOnYou = task.next_move_owner === "operator";
  const entered = enteredStateAt(task);
  return (
    <li
      className={`task-row${open ? " open" : ""}${dropTarget ? " drop-target" : ""}`}
      data-task-id={task.id}
      draggable={draggable}
      onDragStart={(event: DragEvent<HTMLLIElement>) => { event.dataTransfer.effectAllowed = "move"; event.dataTransfer.setData("text/plain", task.id); onDragStart(task.id); }}
      onDragEnd={onDragEnd}
      onDragEnter={draggable ? onDragTarget : undefined}
      onDragOver={(event) => { if (!draggable) return; event.preventDefault(); onDragTarget(); }}
      onDragLeave={(event) => { if (draggable && !event.currentTarget.contains(event.relatedTarget as Node | null)) onDragLeave(); }}
      onDrop={(event) => { if (!draggable) return; event.preventDefault(); onDropBefore(); }}
    >
      <button type="button" className="task-row-title" aria-expanded={open} aria-controls={cardId} onClick={onToggle}>
        {task.title}
      </button>
      <span className={`task-row-holder${own ? " own" : ""}`}>{own ? `${holder}${holder.endsWith("s") ? "’" : "’s"} own` : holder}</span>
      <span className={`task-row-priority task-priority priority-${task.priority}`}>{priorityLabels[task.priority]}</span>
      <span className="task-row-facts">
        <span className="task-row-repository" title={task.repository?.repository ?? task.workspace}>{repositoryOf(task).label}</span>
        {dueOn && !saysDue && <span className="task-row-due">Due {dueDay(dueOn)}</span>}
        <span title={new Date(entered * 1000).toLocaleString()}>In {stateName} for {forHowLong(entered, now)}</span>
        <span title={new Date(task.updated_at * 1000).toLocaleString()}>{updatedAgo(task.updated_at, now)}</span>
      </span>
      {(wait || waitingOnYou || setAside) && (
        <span className="task-row-wait">
          {/* The move is the operator's, so it is in Needs you (ADR 0210). */}
          {waitingOnYou && onOpenNeedsYou
            ? <button type="button" className="task-waiting-on-you" onClick={onOpenNeedsYou}>Waiting on you</button>
            : waitingOnYou ? <strong className="task-waiting-on-you">Waiting on you</strong> : null}
          {setAside && <span>{setAside}</span>}
          {wait && wait !== "Waiting on you" && <span>{wait}</span>}
        </span>
      )}
    </li>
  );
}
