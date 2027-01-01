import { useCallback, useState, type DragEvent } from "react";
import { useVisiblePolling } from "../runtime/useVisiblePolling";

import { fetchJiraAudience } from "../api";
import {
  type EmailTaskSource,
  type HeldBriefing,
  type JiraComment,
  type JiraTaskLink,
  type Task,
  type TaskActivityPage,
  type TaskState,
  type TaskUpdateInput,
  type Worker,
} from "../api";
import EmailResolutionPanel from "./EmailResolutionPanel";
import CursorMenu, { pointFromElement, type MenuPoint } from "../shared/CursorMenu";
import JiraDiscussion from "./JiraDiscussion";
import TaskActivityPanel from "./TaskActivityPanel";
import TaskAssignment from "./TaskAssignment";
import TaskDetailDialog from "./TaskDetailDialog";
import TaskFieldsForm from "./TaskFieldsForm";
import TaskMetadata from "./TaskMetadata";
import { cardWaitLabel, comesBackByItself, laneOf } from "./taskWait";
import TaskPrerequisiteList from "../queues/TaskPrerequisiteList";
import TaskChecks from "./TaskChecks";
import TaskSplitList from "./TaskSplitList";
import TaskStatusEditor from "./TaskStatusEditor";
import TaskPrerequisiteDialog from "./TaskPrerequisiteDialog";

export type TaskCardProps = {
  task: Task;
  heldBriefing?: HeldBriefing;
  jiraLink?: JiraTaskLink;
  emailSources: EmailTaskSource[];
  operatorToken: string;
  workers: Worker[];
  busy: boolean;
  onUpdate: (task: Task, input: TaskUpdateInput) => Promise<void>;
  onRemove: (task: Task) => Promise<void>;
  onTransition: (task: Task, state: TaskState, note?: string) => Promise<void>;
  /** From the task view: moves it and rejects with the server's reason (ADR 0239). */
  onMove?: (task: Task, state: TaskState, note: string) => Promise<void>;
  /** From the task view: changes what a Blocked task waits on, in place (ADR 0239). */
  onChangeWait?: (task: Task, note: string) => Promise<void>;
  onAssign: (task: Task, workerId: string) => Promise<void>;
  onStartWorker: (task: Task) => Promise<void>;
  onOpenWorker: (sessionId: string) => void;
  onOpenTask?: (taskId: string) => void;
  /** Opens Needs you, where a wait on the operator is answered (ADR 0210). */
  onOpenNeedsYou?: () => void;
  prerequisiteCandidates?: Task[];
  onPrerequisiteChanged?: (updated: Task) => void;
  onFetchActivity: (taskId: string, signal?: AbortSignal, before?: number) => Promise<TaskActivityPage>;
  onFetchJiraComments: (taskId: string) => Promise<JiraComment[]>;
  onAddJiraComment: (taskId: string, body: string, staffOnly: boolean) => Promise<{ state: string; error?: string | null }>;
  onRetryJira: (task: Task) => Promise<void>;
  canMoveEarlier: boolean;
  canMoveLater: boolean;
  onMoveEarlier: () => void;
  onMoveLater: () => void;
  /** Ready work only: puts it first, or lets the ranking decide again (ADR 0262). */
  onPutFirst?: () => void;
  onClearPlace?: () => void;
  onDropBefore: () => void;
  dropTarget: boolean;
  onDragTarget: () => void;
  onDragLeave: () => void;
  onDragStart: (taskId: string) => void;
  onDragEnd: () => void;
  /**
   * The row the operator opened: its fields, status and date edit in place,
   * without the full view (ADR 0239 amendment). Cards listed whole, such as
   * Completed work, stay as they were.
   */
  editInPlace?: boolean;
};

export default function TaskCard({ task, heldBriefing, jiraLink, emailSources, operatorToken, workers, busy, onUpdate, onRemove, onTransition, onMove, onChangeWait, onAssign, onStartWorker, onOpenWorker, onOpenTask, onOpenNeedsYou, prerequisiteCandidates = [], onPrerequisiteChanged, onFetchActivity, onFetchJiraComments, onAddJiraComment, onRetryJira, canMoveEarlier, canMoveLater, onMoveEarlier, onMoveLater, onPutFirst, onClearPlace, onDropBefore, dropTarget, onDragTarget, onDragLeave, onDragStart, onDragEnd, editInPlace = false }: TaskCardProps) {
  const [historyOpen, setHistoryOpen] = useState(false);
  const [activity, setActivity] = useState<TaskActivityPage>();
  const [historyError, setHistoryError] = useState(false);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [historyBefore, setHistoryBefore] = useState<number>();
  const [menuPoint, setMenuPoint] = useState<MenuPoint>();
  const [discussionOpen, setDiscussionOpen] = useState(false);
  const [discussionMounted, setDiscussionMounted] = useState(false);
  const [emailDetailsOpen, setEmailDetailsOpen] = useState(false);
  const [emailDetailsMounted, setEmailDetailsMounted] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [prerequisitesOpen, setPrerequisitesOpen] = useState(false);
  const [statusOpen, setStatusOpen] = useState(false);

  function runMenuAction(action: () => void) {
    setMenuPoint(undefined);
    action();
  }

  const loadActivity = useCallback(async (signal: AbortSignal) => {
    setHistoryLoading(true);
    setHistoryError(false);
    try {
      const page = await onFetchActivity(task.id, signal, historyBefore);
      if (!signal.aborted) setActivity(page);
    } catch {
      if (!signal.aborted || (signal.reason instanceof DOMException && signal.reason.name === "TimeoutError")) setHistoryError(true);
    } finally {
      if (!signal.aborted || (signal.reason instanceof DOMException && signal.reason.name === "TimeoutError")) setHistoryLoading(false);
    }
  }, [task.id, onFetchActivity, historyBefore]);
  const refreshActivity = useVisiblePolling(loadActivity, historyOpen, null);

  function showHistoryPage(before?: number) {
    setActivity(undefined);
    setHistoryError(false);
    setHistoryLoading(true);
    setHistoryBefore(before);
  }

  function toggleHistory() {
    if (historyOpen) {
      setHistoryOpen(false);
      return;
    }
    showHistoryPage();
    setHistoryOpen(true);
  }

  function toggleDiscussion() {
    setDiscussionMounted(true);
    setDiscussionOpen((current) => !current);
  }

  function toggleEmailDetails() {
    setEmailDetailsMounted(true);
    setEmailDetailsOpen((current) => !current);
  }

  function openDetailsFromEvent(target: EventTarget | null) {
    if (target instanceof Element && target.closest("button, a, input, select, textarea, form")) return;
    setDetailsOpen(true);
  }

  const waitText = task.state === "blocked" ? cardWaitLabel(task) : null;
  // In place, the opened row edits what the full view edits. While the full
  // view is open its own editor is the only one, so nothing is edited twice.
  const editing = editInPlace && !detailsOpen && task.state !== "completed";
  const statusEditor = editing && onMove && onChangeWait;
  const plainDate = task.wait?.kind === "date";
  return (
    <article
      data-task-id={task.id}
      tabIndex={-1}
      className={`task-card state-${task.state}${comesBackByItself(task) ? ` lane-${laneOf(task) === "scheduled" ? "scheduled" : "waiting"}` : ""}${dropTarget ? " drop-target-before" : ""}`}
      aria-label={task.title}
      draggable={!busy && task.state !== "completed" && (canMoveEarlier || canMoveLater)}
      onDragStart={(event: DragEvent<HTMLElement>) => { event.dataTransfer.effectAllowed = "move"; event.dataTransfer.setData("text/plain", task.id); onDragStart(task.id); }}
      onDragEnd={onDragEnd}
      onDragEnter={onDragTarget}
      onDragOver={(event) => { event.preventDefault(); onDragTarget(); }}
      onDragLeave={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) onDragLeave(); }}
      onDrop={(event) => { event.preventDefault(); onDropBefore(); }}
      onContextMenu={(event) => { event.preventDefault(); setMenuPoint({ x: event.clientX, y: event.clientY }); }}
      onDoubleClick={(event) => openDetailsFromEvent(event.target)}
      onKeyDown={(event) => { if (event.key === "Escape") setMenuPoint(undefined); if (event.key === "Enter") openDetailsFromEvent(event.target); }}
    >
      <TaskMetadata task={task} jiraLink={jiraLink} busy={busy} onRetryJira={onRetryJira} operatorToken={operatorToken} />
      {statusEditor ? (
        <div className="task-card-status">
          {/* A plain date shows in its own field below, so it is not said twice. */}
          {task.state === "blocked" && ((waitText && !plainDate) || task.next_move_owner === "operator") && (
            <p className="task-wait">
              {task.next_move_owner === "operator" && (onOpenNeedsYou
                ? <button type="button" className="task-waiting-on-you" onClick={onOpenNeedsYou}>Waiting on you</button>
                : <strong className="task-waiting-on-you">Waiting on you</strong>)}
              <span>{waitText}</span>
            </p>
          )}
          <TaskStatusEditor
            task={task}
            operatorToken={operatorToken}
            busy={busy}
            open={statusOpen}
            onOpen={() => setStatusOpen(true)}
            onClose={() => setStatusOpen(false)}
            onMove={(state, note) => onMove(task, state, note)}
            onChangeWait={(note) => onChangeWait(task, note)}
          />
        </div>
      ) : <>
      <h4><button type="button" className="task-title-button" onClick={() => setDetailsOpen(true)}>{task.title}</button></h4>
      {task.description && <p className="task-description">{task.description}</p>}
      {task.state === "blocked" && (waitText || task.next_move_owner === "operator") && (
        <p className="task-wait">
          {/* The move is the operator's, so it is in Needs you (ADR 0210). */}
          {task.next_move_owner === "operator" && (onOpenNeedsYou
            ? <button type="button" className="task-waiting-on-you" onClick={onOpenNeedsYou}>Waiting on you</button>
            : <strong className="task-waiting-on-you">Waiting on you</strong>)}
          <span>{waitText}</span>
        </p>
      )}
      </>}
      {task.state !== "completed" && (
        <TaskAssignment task={task} heldBriefing={heldBriefing} workers={workers} busy={busy} onAssign={onAssign} onOpenWorker={onOpenWorker} onTransition={onTransition} onStartWorker={onStartWorker} />
      )}
      <div className="task-actions">
        <button className="text-button" disabled={busy} onClick={() => setDetailsOpen(true)}>{editInPlace ? "Full view" : "Edit"}</button>
        {jiraLink && <button className="text-button" disabled={busy} onClick={toggleDiscussion}>{discussionOpen ? "Hide discussion" : "Discussion"}</button>}
        {emailSources.length > 0 && <button className="text-button" disabled={busy} onClick={toggleEmailDetails}>{emailDetailsOpen ? "Hide email" : task.state === "completed" ? "Close email loop" : emailSources.length === 1 ? "Email source" : `${emailSources.length} email sources`}</button>}
        <button className="task-menu-trigger" aria-label={`Actions for ${task.title}`} aria-haspopup="menu" aria-expanded={Boolean(menuPoint)} onClick={(event) => {
          const point = pointFromElement(event.currentTarget);
          setMenuPoint((current) => current ? undefined : point);
        }}>
          <span aria-hidden="true">•••</span>
        </button>
      </div>
      {menuPoint && (
        <CursorMenu className="task-menu" point={menuPoint} onClose={() => setMenuPoint(undefined)} label={`${task.title} actions`}>
          <button role="menuitem" onClick={() => runMenuAction(() => setDetailsOpen(true))}>Review and edit</button>
          <button role="menuitem" onClick={() => runMenuAction(toggleHistory)}>{historyOpen ? "Hide history" : "Show history"}</button>
          {onPrerequisiteChanged && (task.state === "blocked" || task.state === "review" || Boolean(task.prerequisites?.length)) && <button role="menuitem" disabled={busy} onClick={() => runMenuAction(() => setPrerequisitesOpen(true))}>Manage prerequisites</button>}
          {onPutFirst && <button role="menuitem" disabled={busy || task.ready_order?.queue_place === 1} onClick={() => runMenuAction(onPutFirst)}>Put first in its queue</button>}
          {onClearPlace && <button role="menuitem" disabled={busy} onClick={() => runMenuAction(onClearPlace)}>Let Swarm decide its place</button>}
          {task.state !== "completed" && <button role="menuitem" disabled={busy || !canMoveEarlier} onClick={() => runMenuAction(onMoveEarlier)}>Move earlier</button>}
          {task.state !== "completed" && <button role="menuitem" disabled={busy || !canMoveLater} onClick={() => runMenuAction(onMoveLater)}>Move later</button>}
          {task.state === "active" && <button className="danger-text" role="menuitem" disabled={busy} onClick={() => runMenuAction(() => void onTransition(task, "blocked"))}>Block task</button>}
          {task.state === "review" && <button role="menuitem" disabled={busy} onClick={() => runMenuAction(() => void onTransition(task, "active"))}>Changes needed</button>}
        </CursorMenu>
      )}
      {editing && !statusOpen && <div className="task-card-panel"><TaskFieldsForm task={task} busy={busy} onSave={(input) => onUpdate(task, input)} /></div>}
      {(task.prerequisites?.length ?? 0) > 0 && <div className="task-card-panel"><TaskPrerequisiteList task={task} workerNames={new Map(workers.map((worker) => [worker.id, worker.name]))} onOpenTask={onOpenTask} /></div>}
      {(task.split_into?.length ?? 0) > 0 && <div className="task-card-panel"><TaskSplitList task={task} onOpenTask={onOpenTask} /></div>}
      {(task.checks?.length ?? 0) > 0 && <div className="task-card-panel"><TaskChecks task={task} workerNames={new Map(workers.map((worker) => [worker.id, worker.name]))} onOpenTask={onOpenTask} /></div>}
      {historyOpen && <TaskActivityPanel activity={activity} loading={historyLoading} failed={historyError} olderPage={historyBefore !== undefined} onOlder={() => showHistoryPage(activity?.events[0]?.sequence)} onLatest={() => showHistoryPage()} onRetry={() => void refreshActivity()} />}
      {/* The wrapper is the grid item, so it carries the full-width span. The
          panels inside declare one too, which does nothing from in here — that
          is how they came to be auto-placed into a named column and drawn on
          top of the assignment cell. */}
      {discussionMounted && jiraLink && <div className="task-card-panel" hidden={!discussionOpen}><JiraDiscussion taskId={task.id} issueKey={jiraLink.issue_key} onFetch={onFetchJiraComments} onAdd={onAddJiraComment} onReadAudience={(issueKey) => fetchJiraAudience(operatorToken, issueKey)} /></div>}
      {emailDetailsMounted && emailSources.length > 0 && <div className="task-card-panel" hidden={!emailDetailsOpen}><EmailResolutionPanel operatorToken={operatorToken} task={task} sources={emailSources} /></div>}
      {detailsOpen && <TaskDetailDialog task={task} jiraLink={jiraLink} emailSources={emailSources} workers={workers} operatorToken={operatorToken} busy={busy} onClose={() => setDetailsOpen(false)} onSave={(input) => onUpdate(task, input)} onRemove={() => onRemove(task)} onMove={onMove && ((state, note) => onMove(task, state, note))} onChangeWait={onChangeWait && ((note) => onChangeWait(task, note))} />}
      {prerequisitesOpen && onPrerequisiteChanged && <TaskPrerequisiteDialog task={task} candidates={prerequisiteCandidates} operatorToken={operatorToken} onChanged={onPrerequisiteChanged} onClose={() => setPrerequisitesOpen(false)} />}
    </article>
  );
}
