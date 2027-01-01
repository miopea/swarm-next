import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import SharedTaskGroups, { isClosedSharedTask } from "../apiary/SharedTaskGroups";
import SharedTaskWait from "../apiary/SharedTaskWait";

import {
  claimApiaryTask,
  recordTaskUnverifiable,
  createApiaryTask,
  fetchApiaryMembers,
  fetchApiaryTasks,
  fetchEmailTaskSources,
  fetchRemovedTasks,
  fetchFederationTaskOutbox,
  fetchLocalApiaryTaskExecutions,
  fetchMyFederationStewardship,
  materializeLocalApiaryTaskExecution,
  queueFederationStewardTask,
  type ApiaryMember,
  type ApiaryTask,
  type EmailTaskSource,
  type FederationStewardshipSnapshot,
  type FederationTaskOutboxEntry,
  type HiveIdentity,
  type HeldBriefing,
  type JiraComment,
  type JiraTaskLink,
  type LocalApiaryTaskExecution,
  type SessionSummary,
  type Task,
  type TaskActivityPage,
  type TaskDraftInput,
  type TaskPriority,
  type TaskCheck,
  type TaskState,
  type TaskUpdateInput,
  type Worker,
} from "../api";
import BeeMascot from "../brand/BeeMascot";
import { useReorderDrag } from "../shared/useReorderDrag";
import JiraTaskIntake from "./JiraTaskIntake";
import EmailTaskIntake from "./EmailTaskIntake";
import { OrdersBand } from "./OrdersBand";
import TaskBoardControls, { type TaskProjectChoice } from "./TaskBoardControls";
import TaskCard from "./TaskCard";
import TaskRow from "./TaskRow";
import OpenWorkLine from "./OpenWorkLine";
import { OpenChecks } from "./TaskChecks";
import { TASK_TABS, buildTaskBoardView, queueOf, repositoryChoices, tabOf, withOthersInPlace } from "./taskBoardModel";
import { CLEARED_FILTERS, DEFAULT_TASK_VIEW, isFiltered, type TaskView } from "./taskView";
import { projectTaskQueues } from "../queues/taskQueueProjection";

import { TITLE_BYTE_LIMIT, clampTitleToBytes, titleByteLength, titleFits } from "./titleLimit";

type Props = {
  tasks: Task[];
  heldBriefings?: HeldBriefing[];
  jiraTaskLinks: JiraTaskLink[];
  operatorToken: string;
  hiveIdentity?: HiveIdentity;
  focusTaskId?: string;
  focusRequest?: number;
  composeRequest?: number;
  /** Existing task-event stream plus explicit control-room refresh, not a poll. */
  sharedWorkRefreshKey?: string;
  sessions: SessionSummary[];
  workers: Worker[];
  busy: boolean;
  onCreate: (input: TaskDraftInput) => Promise<void>;
  onUpdate: (task: Task, input: TaskUpdateInput) => Promise<void>;
  onRemove: (task: Task) => Promise<void>;
  onRestore: (task: Task) => Promise<void>;
  onTransition: (task: Task, state: TaskState, note?: string) => Promise<void>;
  /** From the task view: moves it and rejects with the server's reason (ADR 0239). */
  onMove?: (task: Task, state: TaskState, note: string) => Promise<void>;
  /** From the task view: changes what a Blocked task waits on, in place (ADR 0239). */
  onChangeWait?: (task: Task, note: string) => Promise<void>;
  onAssign: (task: Task, workerId: string) => Promise<void>;
  onStartWorker: (task: Task) => Promise<void>;
  onOpenWorker: (sessionId: string) => void;
  onOpenTask?: (taskId: string) => void;
  /** Opens Needs you, from a card whose wait is the operator's (ADR 0210). */
  onOpenNeedsYou?: () => void;
  onPrerequisiteChanged?: (updated: Task) => void;
  onFetchActivity: (taskId: string, signal?: AbortSignal, before?: number) => Promise<TaskActivityPage>;
  onFetchJiraComments: (taskId: string) => Promise<JiraComment[]>;
  onAddJiraComment: (taskId: string, body: string, staffOnly: boolean) => Promise<{ state: string; error?: string | null }>;
  onRetryJira: (task: Task) => Promise<void>;
  onJiraImported: () => Promise<void>;
  onEmailImported?: () => Promise<void>;
  onReorder: (taskIds: string[]) => Promise<void>;
  /** Puts a Ready task just above `before`, or first without one (ADR 0262). */
  onPlace?: (taskId: string, before?: string) => Promise<void>;
  /** Lets the ranking decide a placed task's place again. */
  onClearPlace?: (taskId: string) => Promise<void>;
  /** Checks of finished work still to be read (ADR 0324). Not open work. */
  openChecks?: readonly TaskCheck[];
  /** Asked when the completed panel opens, so settled work can be refreshed. */
  onCompletedPanelOpen?: () => void;
  /** The tab, order, filters and open card, kept in the address (ADR 0211). */
  view?: TaskView;
  onViewChange?: (change: Partial<TaskView>) => void;
  projects?: TaskProjectChoice[];
  onJiraSync?: () => void;
};

const stateLabels: Record<TaskState, string> = {
  draft: "Draft",
  ready: "Ready",
  active: "In progress",
  blocked: "Blocked",
  review: "Review",
  awaiting_release: "Awaiting release",
  completed: "Completed",
  abandoned: "Abandoned",
};

const priorityLabels: Record<TaskPriority, string> = {
  low: "Low",
  normal: "Normal",
  high: "High",
  urgent: "Urgent",
};
const validTargets: Record<TaskState, TaskState[]> = {
  draft: ["ready"],
  ready: ["active", "blocked"],
  active: ["ready", "blocked", "review"],
  blocked: ["ready", "active"],
  // Completion carries durable verification evidence and therefore uses the
  // explicit review form rather than an evidence-free drag shortcut.
  review: ["active"],
  // Parking work for a release is a drag; CLOSING it is not. It settles itself
  // when the deployment is recorded, so the only manual move offered here is
  // back to Active for work a release proved unfinished.
  awaiting_release: ["active"],
  completed: [],
  // Terminal, like completed. Reopening closed work is a correction, not a drag.
  abandoned: [],
};

const NO_CHECKS: readonly TaskCheck[] = [];

export default function TaskBoard({
  tasks,
  heldBriefings,
  jiraTaskLinks,
  operatorToken,
  hiveIdentity,
  focusTaskId,
  focusRequest,
  composeRequest,
  sharedWorkRefreshKey,
  sessions,
  workers,
  busy,
  onCreate,
  onUpdate,
  onRemove,
  onRestore,
  onTransition,
  onMove,
  onChangeWait,
  onAssign,
  onStartWorker,
  onOpenWorker,
  onOpenTask,
  onOpenNeedsYou,
  onPrerequisiteChanged,
  onFetchActivity,
  onFetchJiraComments,
  onAddJiraComment,
  onRetryJira,
  onJiraImported,
  onEmailImported = onJiraImported,
  onReorder,
  onPlace,
  onClearPlace,
  openChecks = NO_CHECKS,
  onCompletedPanelOpen,
  view = DEFAULT_TASK_VIEW,
  onViewChange,
  projects = [],
  onJiraSync,
}: Props) {
  // Which unverified row is being recorded, and the operator's reason. Kept
  // here rather than in TaskCard because the control belongs to THIS panel:
  // the same card appears elsewhere on the board where the action makes no
  // sense.
  const [unverifiableFor, setUnverifiableFor] = useState<string | null>(null);
  const [unverifiableNote, setUnverifiableNote] = useState("");
  const [title, setTitle] = useState("");
  // The server counts UTF-8 bytes; a maxLength counts UTF-16 units. They
  // agree only for ASCII, so a pasted subject can look short and be refused.
  const titleTooLong = title.trim().length > 0 && !titleFits(title);
  const [description, setDescription] = useState("");
  const [priority, setPriority] = useState<TaskPriority>("normal");
  const [workScope, setWorkScope] = useState<"hive" | "apiary">("hive");
  const [targetHiveId, setTargetHiveId] = useState("");
  const [apiaryTasks, setApiaryTasks] = useState<ApiaryTask[]>([]);
  const [apiaryMembers, setApiaryMembers] = useState<ApiaryMember[]>([]);
  const [apiaryExecutions, setApiaryExecutions] = useState<LocalApiaryTaskExecution[]>([]);
  const [apiaryOutbox, setApiaryOutbox] = useState<FederationTaskOutboxEntry[]>([]);
  const [stewardship, setStewardship] = useState<FederationStewardshipSnapshot | null>(null);
  const [apiaryRefreshState, setApiaryRefreshState] = useState<"idle" | "loading" | "ready" | "partial">("idle");
  const apiaryRead = useRef<AbortController | undefined>(undefined);
  const [apiaryWorkerChoices, setApiaryWorkerChoices] = useState<Record<string, string>>({});
  const [actingApiaryTask, setActingApiaryTask] = useState<string>();
  const [creating, setCreating] = useState(false);
  const [checksOpen, setChecksOpen] = useState(false);
  const [createError, setCreateError] = useState<string>();
  const assignableWorkers = workers.filter((worker) => worker.role !== "queen");
  const [workerId, setWorkerId] = useState("");
  const [composeOpen, setComposeOpen] = useState(false);
  const [jiraOpen, setJiraOpen] = useState(false);
  const [emailOpen, setEmailOpen] = useState(false);
  const [jiraMounted, setJiraMounted] = useState(false);
  const [emailMounted, setEmailMounted] = useState(false);
  const [emailTaskSources, setEmailTaskSources] = useState<EmailTaskSource[]>([]);
  const [emailSourcesLoadError, setEmailSourcesLoadError] = useState(false);
  const [emailSourcesAttempt, setEmailSourcesAttempt] = useState(0);
  const [removedTasks, setRemovedTasks] = useState<Task[]>([]);
  const [removedTasksLoadError, setRemovedTasksLoadError] = useState(false);
  const [removedTasksAttempt, setRemovedTasksAttempt] = useState(0);
  const [restoringTaskId, setRestoringTaskId] = useState<string>();
  const [restoreError, setRestoreError] = useState<string>();
  const titleInput = useRef<HTMLInputElement>(null);
  const completedTasksPanel = useRef<HTMLDetailsElement>(null);
  /**
   * Whether the completed panel is open, held in state rather than read off the
   * DOM, because its CONTENTS are now gated on it.
   *
   * Completed work is the large majority of a long-lived Hive. Measured on the
   * operator's board 2026-09-02: 560 tasks, of which 462 sit inside this
   * collapsed panel and only 98 render above it. Collapsed costs no layout and
   * no paint, so this was invisible -- but React still built and reconciled
   * every one of those cards on every board render, and each card runs a find()
   * over the Jira links and a filter() over the email sources while it does.
   *
   * Same fixture, same machine, rendering that exact board shape:
   *
   *   before   13,073 DOM nodes   645-951ms
   *   after     2,891 DOM nodes   174-332ms
   */
  const [completedOpen, setCompletedOpen] = useState(false);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!title.trim()) return;
    setCreating(true);
    setCreateError(undefined);
    try {
      if (workScope === "apiary") {
        if (isStewardCreator) {
          if (!targetHiveId) return;
          await queueFederationStewardTask(operatorToken, { target_hive_id: targetHiveId, title: title.trim(), description: description.trim(), priority });
        } else {
          await createApiaryTask(operatorToken, { title: title.trim(), description: description.trim(), priority, home_hive_id: targetHiveId || undefined });
        }
        await refreshApiaryWork();
      } else {
        if (!workerId) return;
        await onCreate({ title, description, priority, worker_id: workerId });
      }
      setTitle("");
      setDescription("");
      setPriority("normal");
      setTargetHiveId("");
    } catch {
      setCreateError(workScope === "apiary" ? "The Apiary task was not created. Existing work is unchanged." : "The task was not created. Existing work is unchanged.");
    } finally {
      setCreating(false);
    }
  }

  const apiaryContext = hiveIdentity?.apiary_context;
  const inApiary = apiaryContext?.mode === "federated";
  const isKeeper = inApiary && apiaryContext.local_role === "keeper";
  const isStewardCreator = inApiary && apiaryContext.local_role === "member" && Boolean(stewardship?.stewardship?.capabilities.includes("assign"));
  const canCreateApiaryWork = isKeeper || isStewardCreator;
  const managedHiveIds = stewardship?.stewardship?.managed_hive_ids ?? [];
  const apiaryTargetMembers = isStewardCreator
    ? apiaryMembers.filter((member) => managedHiveIds.includes(member.hive_id))
    : apiaryMembers.filter((member) => member.role === "member");

  async function refreshApiaryWork() {
    apiaryRead.current?.abort();
    const controller = new AbortController();
    apiaryRead.current = controller;
    if (!inApiary) {
      setApiaryTasks([]);
      setApiaryMembers([]);
      setApiaryExecutions([]);
      setApiaryOutbox([]);
      setStewardship(null);
      setApiaryRefreshState("idle");
      return;
    }
    setApiaryRefreshState("loading");
    const [shared, members, executions, outbox, stewardshipResult] = await Promise.allSettled([
      fetchApiaryTasks(operatorToken, controller.signal),
      fetchApiaryMembers(operatorToken, controller.signal),
      fetchLocalApiaryTaskExecutions(operatorToken, controller.signal),
      fetchFederationTaskOutbox(operatorToken, controller.signal),
      fetchMyFederationStewardship(operatorToken, controller.signal),
    ]);
    if (controller.signal.aborted) return;
    if (shared.status === "fulfilled") setApiaryTasks(Array.isArray(shared.value) ? shared.value : []);
    if (members.status === "fulfilled") setApiaryMembers(Array.isArray(members.value) ? members.value : []);
    if (executions.status === "fulfilled") setApiaryExecutions(Array.isArray(executions.value) ? executions.value : []);
    if (outbox.status === "fulfilled") setApiaryOutbox(Array.isArray(outbox.value) ? outbox.value : []);
    if (stewardshipResult.status === "fulfilled") setStewardship(stewardshipResult.value);
    setApiaryRefreshState([shared, members, executions, outbox, stewardshipResult].some((result) => result.status === "rejected") ? "partial" : "ready");
  }

  async function claimSharedTask(task: ApiaryTask) {
    setActingApiaryTask(task.id);
    setCreateError(undefined);
    try {
      await claimApiaryTask(operatorToken, task.id);
      await refreshApiaryWork();
    } catch {
      setCreateError("This Apiary task could not be claimed. Its current owner is unchanged.");
    } finally {
      setActingApiaryTask(undefined);
    }
  }

  async function sendSharedTaskToWorker(task: ApiaryTask) {
    const selectedWorker = apiaryWorkerChoices[task.id];
    if (!selectedWorker) return;
    setActingApiaryTask(task.id);
    setCreateError(undefined);
    try {
      const execution = await materializeLocalApiaryTaskExecution(operatorToken, task.id, selectedWorker);
      await refreshApiaryWork();
      onOpenTask?.(execution.local_task_id);
    } catch {
      setCreateError("This Apiary task could not be sent to the worker. Existing ownership is unchanged.");
    } finally {
      setActingApiaryTask(undefined);
    }
  }

  useEffect(() => {
    if (workerId && !assignableWorkers.some((worker) => worker.id === workerId)) setWorkerId("");
  }, [assignableWorkers, workerId]);

  const currentBriefings = useMemo(() => new Map(
    projectTaskQueues(tasks, heldBriefings ?? [], []).heldBriefings.map(briefing => [briefing.task_id, briefing]),
  ), [tasks, heldBriefings]);
  const now = Date.now();
  // An open card follows its task to its new state, so a move made from the
  // card, or by a worker while the operator reads it, does not lose the card.
  // The rows come from the task's new tab in the same render: a render without
  // it would unmount the card, and the task view open over it (ADR 0239).
  const openTask = view.open ? tasks.find((task) => task.id === view.open) : undefined;
  const openTab = openTask ? tabOf(openTask) : null;
  const shownView = openTab && openTab !== view.tab ? { ...view, tab: openTab } : view;
  const taskView = buildTaskBoardView(tasks, jiraTaskLinks, workers, shownView, new Set(emailTaskSources.map((item) => item.task_id)), now);
  const repositories = useMemo(() => repositoryChoices(tasks), [tasks]);
  useEffect(() => {
    let cancelled = false;
    void fetchEmailTaskSources(operatorToken)
      .then((sources) => {
        if (cancelled) return;
        setEmailTaskSources(Array.isArray(sources) ? sources : []);
        setEmailSourcesLoadError(false);
      })
      .catch(() => { if (!cancelled) setEmailSourcesLoadError(true); });
    return () => { cancelled = true; };
  }, [emailSourcesAttempt, operatorToken, tasks]);
  useEffect(() => {
    let cancelled = false;
    void fetchRemovedTasks(operatorToken)
      .then((removed) => {
        if (cancelled) return;
        setRemovedTasks(Array.isArray(removed) ? removed : []);
        setRemovedTasksLoadError(false);
      })
      .catch(() => { if (!cancelled) setRemovedTasksLoadError(true); });
    return () => { cancelled = true; };
  }, [operatorToken, removedTasksAttempt, tasks]);
  useEffect(() => {
    void refreshApiaryWork();
    return () => apiaryRead.current?.abort();
  }, [operatorToken, inApiary, hiveIdentity?.hive.apiary_id, sharedWorkRefreshKey]);
  useEffect(() => {
    if (!canCreateApiaryWork && workScope === "apiary") setWorkScope("hive");
  }, [canCreateApiaryWork, workScope]);
  const { rows, unverified: unverifiedTasks, completed: completedTasks, jiraByTask } = taskView;
  const focusedTaskCompleted = Boolean(focusTaskId && completedTasks.some((task) => task.id === focusTaskId));
  const filtered = isFiltered(view);
  // Ready work has the order the ranking gave it, and a move there names the
  // task it goes above, so a filter hides nothing the move depends on
  // (ADR 0262). It moves within its own queue: another queue's order says
  // nothing about it.
  const ranked = view.tab === "ready";
  /** One worker's list, with the work its repository shares beside its own. */
  const listsSharedWork = rows.some((task) => task.shared) && workers.some((worker) => worker.id === view.worker);
  // Elsewhere a filter hides tasks, and a move among hidden ones lands
  // somewhere the operator cannot see. Only a whole tab, in queue order,
  // reorders.
  const canReorder = taskView.order === "queue" && (ranked ? Boolean(onPlace) : !filtered);
  // No refresh prop: the write emits a TasksChanged control-room event and the
  // board already re-reads on that stream, which is how every other mutation
  // here lands.
  const markUnverifiable = async (task: Task) => {
    const note = unverifiableNote.trim();
    if (!note) return;
    await recordTaskUnverifiable(operatorToken, task.id, note);
    setUnverifiableFor(null);
    setUnverifiableNote("");
  };

  // A tab reorders among itself; every other task keeps its place in the
  // queue, which the server takes only whole.
  const taskReorder = useReorderDrag(rows.map((task) => task.id), (taskIds) => void onReorder(withOthersInPlace(taskView.queueOrder, taskIds)));
  const draggedTask = tasks.find((task) => task.id === taskReorder.draggedId);
  const takesDrop = (task: Task) => canReorder
    && (!ranked || Boolean(draggedTask?.ready_order && task.ready_order && queueOf(draggedTask) === queueOf(task)));

  function dropBefore(task: Task) {
    if (!takesDrop(task)) return;
    if (!ranked) { taskReorder.dropBefore(task.id); return; }
    if (draggedTask && draggedTask.id !== task.id) void onPlace?.(draggedTask.id, task.id);
    taskReorder.end();
  }

  /** The row a move swaps with: the next one, or the next of its queue in Ready. */
  function neighbour(index: number, offset: -1 | 1): Task | undefined {
    if (!ranked) return rows[index + offset];
    if (!rows[index].ready_order) return undefined;
    const queue = rows.filter((task) => task.ready_order && queueOf(task) === queueOf(rows[index]));
    return queue[queue.indexOf(rows[index]) + offset];
  }

  // The view itself takes the tab, so the selected tab says where the card is.
  useEffect(() => {
    if (openTab && openTab !== view.tab) onViewChange?.({ tab: openTab });
  }, [openTab]);

  // Opening a task from anywhere else shows it: its tab, its card open, and no
  // filter hiding it.
  useEffect(() => {
    if (!focusTaskId) return;
    const focused = tasks.find((task) => task.id === focusTaskId);
    if (!focused) return;
    const tab = tabOf(focused);
    if (!tab) return;
    const hidden = !buildTaskBoardView([focused], jiraTaskLinks, workers, { ...view, tab }, new Set(emailTaskSources.map((item) => item.task_id)), now).rows.length;
    onViewChange?.({ tab, open: focusTaskId, ...(hidden ? CLEARED_FILTERS : {}) });
    // Only a new request moves the view; the operator may change it after.
  }, [focusTaskId, focusRequest]);

  useLayoutEffect(() => {
    if (!focusTaskId) return;
    if (focusedTaskCompleted) setCompletedOpen(true);
    const frame = requestAnimationFrame(() => {
      const card = document.querySelector<HTMLElement>(`[data-task-id="${CSS.escape(focusTaskId)}"]`);
      card?.scrollIntoView({ behavior: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth", block: "center" });
      card?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [focusTaskId, focusRequest, focusedTaskCompleted, view.tab, view.open]);

  useEffect(() => {
    if (!composeRequest) return;
    setComposeOpen(true);
    setJiraOpen(false);
    setEmailOpen(false);
  }, [composeRequest]);

  useLayoutEffect(() => {
    if (!composeRequest || !composeOpen) return;
    titleInput.current?.focus();
    // Closing the command dialog can restore focus to its former control after
    // this panel mounts, especially in mobile Chromium. Reassert focus after
    // that teardown so the newly requested task field remains the destination.
    const frame = requestAnimationFrame(() => titleInput.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, [composeOpen, composeRequest]);

  function moveTaskAt(index: number, offset: -1 | 1) {
    const other = neighbour(index, offset);
    if (!other) return;
    if (ranked) {
      // Later is the next one going earlier.
      const [moved, below] = offset === -1 ? [rows[index], other] : [other, rows[index]];
      void onPlace?.(moved.id, below.id);
      return;
    }
    const target = index + offset;
    const taskIds = rows.map((task) => task.id);
    [taskIds[index], taskIds[target]] = [taskIds[target], taskIds[index]];
    void onReorder(withOthersInPlace(taskView.queueOrder, taskIds));
  }

  /** One task's full card, opened from its row. */
  function renderTaskCard(task: Task, index: number) {
    return (
      <TaskCard
        key={task.id}
        task={task}
        heldBriefing={currentBriefings.get(task.id)}
        jiraLink={jiraTaskLinks.find((link) => link.task_id === task.id)}
        emailSources={emailTaskSources.filter((source) => source.task_id === task.id)}
        operatorToken={operatorToken}
        workers={workers}
        busy={busy}
        onUpdate={onUpdate}
        onRemove={onRemove}
        onTransition={onTransition}
        onMove={onMove}
        onChangeWait={onChangeWait}
        onAssign={onAssign}
        onStartWorker={onStartWorker}
        onOpenWorker={onOpenWorker}
        onOpenTask={onOpenTask}
        onOpenNeedsYou={onOpenNeedsYou}
        prerequisiteCandidates={tasks}
        onPrerequisiteChanged={onPrerequisiteChanged}
        onFetchActivity={onFetchActivity}
        onFetchJiraComments={onFetchJiraComments}
        onAddJiraComment={onAddJiraComment}
        onRetryJira={onRetryJira}
        canMoveEarlier={canReorder && Boolean(neighbour(index, -1))}
        canMoveLater={canReorder && Boolean(neighbour(index, 1))}
        onPutFirst={ranked && onPlace ? () => void onPlace(task.id) : undefined}
        onClearPlace={ranked && onClearPlace && task.ready_order?.placed_by ? () => void onClearPlace(task.id) : undefined}
        onMoveEarlier={() => moveTaskAt(index, -1)}
        onMoveLater={() => moveTaskAt(index, 1)}
        onDropBefore={() => undefined}
        dropTarget={false}
        onDragTarget={() => undefined}
        onDragLeave={() => undefined}
        onDragStart={taskReorder.start}
        onDragEnd={taskReorder.end}
        editInPlace
      />
    );
  }

  /** Shows one part of the open work, on the tab that holds most of it. */
  function choosePart(part: TaskView["part"]) {
    const tab = part === "all" ? null : taskView.partTab(part);
    onViewChange?.({ part, open: null, ...(tab ? { tab } : {}) });
  }

  /** Each check opens the finished task it is kept with, so that list is
   * refreshed as this one opens. */
  function toggleChecks() {
    if (!checksOpen) onCompletedPanelOpen?.();
    setChecksOpen(!checksOpen);
  }

  function clearTaskView() {
    onViewChange?.(CLEARED_FILTERS);
  }

  return (
    <div className="task-board">
      <OrdersBand operatorToken={operatorToken} refreshKey={sharedWorkRefreshKey} />
      <section className={`task-compose${composeOpen || jiraOpen || emailOpen ? " compose-open" : " compose-collapsed"}`} aria-labelledby="new-task-heading">
        <div className="task-compose-header">
          <div>
            <p className="eyebrow">Add work</p>
            <h3 id="new-task-heading">What should the Hive take on next?</h3>
            <p>Create focused work, claim Jira work, or turn an Inbox report into a task.</p>
          </div>
          <div className="task-entry-actions">
          <button
            type="button"
            className={composeOpen ? "primary-action" : "secondary-button"}
            aria-expanded={composeOpen}
            aria-controls="new-task-form"
            onClick={() => {
              if (composeOpen) setComposeOpen(false);
              else {
                setComposeOpen(true);
                setJiraOpen(false);
                setEmailOpen(false);
                requestAnimationFrame(() => titleInput.current?.focus());
              }
            }}
          >
            {composeOpen ? "Close task form" : "Write task"}
          </button>
          <button
            type="button"
            className={jiraOpen ? "primary-action" : "secondary-button"}
            aria-expanded={jiraOpen}
            aria-controls="jira-work-source"
            onClick={() => {
              setJiraMounted(true);
              setJiraOpen((current) => !current);
              setComposeOpen(false);
              setEmailOpen(false);
            }}
          >
            {jiraOpen ? "Close Jira work" : "Claim Jira work"}
          </button>
          <button
            type="button"
            className={emailOpen ? "primary-action" : "secondary-button"}
            aria-expanded={emailOpen}
            aria-controls="email-work-source"
            onClick={() => {
              setEmailMounted(true);
              setEmailOpen((current) => !current);
              setComposeOpen(false);
              setJiraOpen(false);
            }}
          >
            {emailOpen ? "Close email" : "Use email"}
          </button>
          </div>
        </div>
        {composeOpen && <form id="new-task-form" onSubmit={(event) => void submit(event)}>
          {canCreateApiaryWork ? <fieldset className="task-scope-field">
            <legend>Who owns this work?</legend>
            <label className={workScope === "hive" ? "selected" : ""}><input type="radio" name="task-scope" checked={workScope === "hive"} onChange={() => setWorkScope("hive")} /><span><strong>This Hive</strong><small>Private work for one local worker</small></span></label>
            <label className={workScope === "apiary" ? "selected" : ""}><input type="radio" name="task-scope" checked={workScope === "apiary"} onChange={() => setWorkScope("apiary")} /><span><strong>Apiary</strong><small>{isStewardCreator ? "Shared work for a Hive in your Steward scope" : "Shared work owned by a Hive"}</small></span></label>
            <small>{workScope === "hive" ? "Private to this Hive and assigned to one repository worker." : isStewardCreator ? "Sent through Keeper to the selected Hive. Its workers and repositories remain private." : "Shared across the Apiary. A Hive may claim it, or Keeper may route it."}</small>
          </fieldset> : null}
          <div className="field-stack task-title-field">
            <label htmlFor="task-title">Task title</label>
            <input
              id="task-title"
              ref={titleInput}
              autoFocus={Boolean(composeRequest)}
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              placeholder="What should be true when this is done?"
              aria-invalid={titleTooLong || undefined}
            />
            {titleTooLong ? (
              <small className="task-title-limit" role="status">
                {titleByteLength(title.trim()) - TITLE_BYTE_LIMIT} too long. Punctuation copied from an email can count for more than one character.
                <button type="button" className="text-button" onClick={() => setTitle(clampTitleToBytes(title))}>Shorten it for me</button>
              </small>
            ) : null}
          </div>
          <div className="field-stack task-description-field">
            <label htmlFor="task-description">Description <span>optional</span></label>
            <textarea
              id="task-description"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              placeholder="Context, constraints, or what done looks like"
              maxLength={10000}
              rows={2}
            />
          </div>
          <div className="field-stack task-priority-field">
            <label htmlFor="task-priority">Priority</label>
            <select id="task-priority" value={priority} onChange={(event) => setPriority(event.target.value as TaskPriority)}>
              {Object.entries(priorityLabels).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </select>
          </div>
          {workScope === "hive" ? <div className="field-stack task-worker-field">
            <label htmlFor="task-worker">Who should handle this?</label>
            <select id="task-worker" value={workerId} onChange={(event) => setWorkerId(event.target.value)}>
              <option value="">{assignableWorkers.length === 0 ? "Configure a worker first" : "Choose a worker"}</option>
              {assignableWorkers.map((worker) => (
                <option key={worker.id} value={worker.id}>{worker.name} · {repositoryName(worker.workspace)}</option>
              ))}
            </select>
          </div> : <div className="field-stack task-worker-field">
            <label htmlFor="task-home-hive">Route to a Hive <span>optional</span></label>
            <select id="task-home-hive" value={targetHiveId} onChange={(event) => setTargetHiveId(event.target.value)}>
              <option value="">{isStewardCreator ? "Choose a managed Hive" : "Unassigned · any Member may claim"}</option>
              {apiaryTargetMembers.map((member) => <option key={member.hive_id} value={member.hive_id}>{member.hive_name} · {member.operator_display_name}</option>)}
            </select>
          </div>}
          <button disabled={busy || creating || !title.trim() || titleTooLong || (workScope === "hive" && !workerId) || (workScope === "apiary" && isStewardCreator && !targetHiveId)}>{creating ? "Creating…" : workScope === "apiary" ? isStewardCreator ? "Route through Keeper" : "Create for Apiary" : "Create draft"}</button>
          {createError ? <p className="form-error task-create-error" role="alert">{createError}</p> : null}
        </form>}
        {jiraMounted ? <div id="jira-work-source" hidden={!jiraOpen}><JiraTaskIntake operatorToken={operatorToken} onImported={onJiraImported} /></div> : null}
        {emailMounted ? <div id="email-work-source" hidden={!emailOpen}><EmailTaskIntake operatorToken={operatorToken} workers={workers} onImported={onEmailImported} /></div> : null}
      </section>

      <details className="task-mobile-controls">
        <summary>Filter and sort <span>{rows.length}/{taskView.allTabCounts[view.tab]}</span></summary>
        <TaskBoardControls view={view} onChange={(change) => onViewChange?.(change)} workers={workers} projects={projects} repositories={repositories} busy={busy} onSync={onJiraSync} />
      </details>

      {emailSourcesLoadError ? (
        <div className="form-error task-board-retry" role="alert">
          <span>Linked email details could not be refreshed. Task content is unchanged, but email source filters may be incomplete.</span>
          <button className="secondary-button" type="button" onClick={() => setEmailSourcesAttempt((attempt) => attempt + 1)}>Retry email details</button>
        </div>
      ) : null}

      {inApiary && apiaryRefreshState === "partial" ? (
        <div className="form-error task-board-retry" role="alert">
          <span>Shared Apiary work could not be fully refreshed. Last-known tasks and ownership remain visible, but claiming or routing may be out of date.</span>
          <button className="secondary-button" type="button" onClick={() => void refreshApiaryWork()}>Retry Apiary work</button>
        </div>
      ) : null}

      {/* A tab per open state over one list (ADR 0211). Blocked waits on the
          board and Scheduled comes back by itself (ADR 0210). */}
      <section className="task-section task-tabs-section" aria-label="Open work">
        {/* Above what it searches: in the side rail the operator read the page as
            having no search at all. */}
        <div className="task-search">
          <label className="sr-only" htmlFor="task-search">Find a task</label>
          <input id="task-search" type="search" value={view.text} autoComplete="off" placeholder="Find a task by title, description, Jira key, or project" onChange={(event) => onViewChange?.({ text: event.target.value })} />
          {filtered ? <button type="button" className="secondary-button" onClick={clearTaskView}>Clear filters</button> : null}
        </div>
        <OpenWorkLine total={taskView.allOpenCount} counts={taskView.partCounts} chosen={view.part} onChoose={choosePart} checks={openChecks.length} checksOpen={checksOpen} onToggleChecks={toggleChecks} />
        {checksOpen && openChecks.length > 0 && <OpenChecks checks={openChecks} workerNames={new Map(workers.map((worker) => [worker.id, worker.name]))} onOpenTask={onOpenTask} />}
        <div className="task-tabs" role="tablist" aria-label="Open work by state">
          {TASK_TABS.map((tab) => {
            const shown = taskView.tabCounts[tab.id];
            const all = taskView.allTabCounts[tab.id];
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                id={`task-tab-${tab.id}`}
                aria-selected={view.tab === tab.id}
                aria-controls="task-tab-panel"
                className={`task-tab tab-${tab.id}`}
                onClick={() => onViewChange?.({ tab: tab.id, open: null })}
              >
                <span>{tab.label}</span>
                <span className="count-badge" aria-label={shown === all ? tasksCount(all) : `${shown} of ${tasksCount(all)}`}>{shown === all ? all : `${shown}/${all}`}</span>
              </button>
            );
          })}
        </div>
        <div id="task-tab-panel" role="tabpanel" aria-labelledby={`task-tab-${view.tab}`} className="task-tab-panel">
          {rows.length === 0 ? (
            <div className="empty-card"><BeeMascot className="empty-bee" expression="available" /><div><strong>{taskView.allTabCounts[view.tab] ? "No work here matches this view" : "Nothing here"}</strong><span>{taskView.allTabCounts[view.tab] ? "One or more board filters are hiding it." : "No open task is in this state."}</span>{taskView.allTabCounts[view.tab] ? <button type="button" className="secondary-button" onClick={clearTaskView}>Show all of it</button> : null}
              {/* What was searched for is often in another state than the one on screen. */}
              {filtered && TASK_TABS.some((tab) => taskView.tabCounts[tab.id]) ? <p className="task-found-elsewhere">Found in {TASK_TABS.filter((tab) => taskView.tabCounts[tab.id]).map((tab) => <button key={tab.id} type="button" className="text-button" onClick={() => onViewChange?.({ tab: tab.id, open: null })}>{tab.label} ({taskView.tabCounts[tab.id]})</button>)}</p> : null}
            </div></div>
          ) : (
            <ul className="task-rows">
              {rows.map((task, index) => {
                const open = view.open === task.id;
                return (
                  <TaskRowWithCard key={task.id} open={open} card={open ? renderTaskCard(task, index) : null} cardId={`task-card-${task.id}`}>
                    <TaskRow
                      task={task}
                      workers={workers}
                      open={open}
                      cardId={`task-card-${task.id}`}
                      now={now}
                      own={listsSharedWork && !task.shared}
                      onToggle={() => onViewChange?.({ open: open ? null : task.id })}
                      onOpenNeedsYou={onOpenNeedsYou}
                      draggable={canReorder && !busy && (!ranked || Boolean(task.ready_order))}
                      dropTarget={takesDrop(task) && taskReorder.dropTargetId === task.id && taskReorder.draggedId !== task.id}
                      onDragStart={taskReorder.start}
                      onDragEnd={taskReorder.end}
                      onDragTarget={() => { if (takesDrop(task)) taskReorder.target(task.id); }}
                      onDragLeave={() => { if (canReorder) taskReorder.leave(task.id); }}
                      onDropBefore={() => dropBefore(task)}
                    />
                  </TaskRowWithCard>
                );
              })}
            </ul>
          )}
        </div>
        {draggedTask && (
          <div className="task-drop-strip" aria-live="polite">
            <span>Move <strong>{draggedTask.title}</strong> to</span>
            {validTargets[draggedTask.state].map((state) => (
              <button
                className={`task-drop-target state-${state}`}
                key={state}
                onDragOver={(event) => event.preventDefault()}
                onDrop={(event) => {
                  event.preventDefault();
                  taskReorder.end();
                  void onTransition(draggedTask, state);
                }}
                disabled={busy}
              >
                {stateLabels[state]}
              </button>
            ))}
          </div>
        )}
      </section>

      {inApiary && apiaryTasks.length > 0 ? <section className="task-section apiary-task-section" aria-labelledby="apiary-work-heading">
        <div className="section-heading"><div><p className="eyebrow">Shared across Hives</p><h3 id="apiary-work-heading">Apiary work</h3><small>Managed here; summarized in Apiary.</small></div><span className="count-badge" aria-label="Open shared tasks">{apiaryTasks.filter((task) => !isClosedSharedTask(task)).length}</span></div>
        {createError && !composeOpen ? <p className="form-error apiary-task-error" role="alert">{createError}</p> : null}
        <SharedTaskGroups tasks={apiaryTasks} emptyMessage="No open shared work. Closed tasks remain available below." renderTasks={(tasks) => <div className="apiary-task-board-list">
          {tasks.map((task) => {
            const home = task.home_hive_id ? apiaryMembers.find((member) => member.hive_id === task.home_hive_id)?.hive_name ?? "Assigned Hive" : "Available to claim";
            const localHiveId = hiveIdentity?.hive.id;
            const mine = Boolean(localHiveId && task.home_hive_id === localHiveId);
            const closed = task.state === "completed" || task.state === "abandoned";
            const queued = apiaryOutbox.some((entry) => entry.state === "queued" && entry.command.task_id === task.id);
            const execution = apiaryExecutions.find((candidate) => candidate.apiary_task_id === task.id);
            return <article key={task.id} className="apiary-task-board-card">
              <span><small>{priorityLabels[task.priority]} · {stateLabels[task.state]}</small><strong>{task.title}</strong>{task.description ? <p>{task.description}</p> : null}<SharedTaskWait task={task} localHiveId={localHiveId} hiveName={(hiveId) => apiaryMembers.find((member) => member.hive_id === hiveId)?.hive_name} /></span>
              <span className="apiary-task-board-owner"><strong>{home}</strong><small>{mine ? "Owned by this Hive" : "Apiary task"}</small>
                {queued ? <small>Change queued for Keeper</small> : !closed && inApiary && apiaryContext.local_role === "member" && !task.home_hive_id ? <button className="secondary-button" type="button" disabled={actingApiaryTask === task.id} onClick={() => void claimSharedTask(task)}>{actingApiaryTask === task.id ? "Claiming…" : "Claim for this Hive"}</button> : null}
                {mine && execution ? <button className="secondary-button" type="button" onClick={() => onOpenTask?.(execution.local_task_id)}>Open local task</button>
                  : closed ? <small>Closed · retained in shared history.</small>
                  : mine && task.state !== "ready" ? <small>Worker routing becomes available when this task is Ready.</small>
                  : mine && assignableWorkers.length === 0 ? <span className="apiary-task-worker-route">
                    <small>Add a repository worker to carry this task. Your Hive keeps ownership while you set up.</small>
                    <a className="secondary-button" href="#settings-workers">Set up a worker</a>
                  </span>
                  : mine ? <span className="apiary-task-worker-route"><select aria-label={`Worker for ${task.title}`} value={apiaryWorkerChoices[task.id] ?? ""} onChange={(event) => setApiaryWorkerChoices((current) => ({ ...current, [task.id]: event.target.value }))}><option value="">Choose a worker</option>{assignableWorkers.map((worker) => <option key={worker.id} value={worker.id}>{worker.name} · {worker.attention_state}</option>)}</select><button className="primary-action" type="button" disabled={actingApiaryTask === task.id || !assignableWorkers.some((worker) => worker.id === apiaryWorkerChoices[task.id])} onClick={() => void sendSharedTaskToWorker(task)}>{actingApiaryTask === task.id ? "Sending…" : "Send to worker"}</button></span> : null}
              </span>
            </article>;
          })}
        </div>} />
      </section> : null}

      {/* Held above Completed work and outside its fold. Finished-but-unverified
          is the one closed state that still needs somebody, and filing it in the
          place people go to stop looking is what the operator reported. */}
      {unverifiedTasks.length > 0 && (
        <section className="unverified-tasks" aria-labelledby="unverified-work-heading">
          <div className="section-heading">
            <div>
              <p className="eyebrow">Finished, not shown to be live</p>
              <h3 id="unverified-work-heading">Waiting on evidence</h3>
              <small>No deployment recorded and no approved nothing-to-deploy claim.</small>
            </div>
            <span className="count-badge">{unverifiedTasks.length}</span>
          </div>
          <div className="task-grid compact">
            {unverifiedTasks.map((task) => (
              <div className="unverified-row" key={task.id}>
              <TaskCard
                task={task}
                jiraLink={jiraTaskLinks.find((link) => link.task_id === task.id)}
                emailSources={emailTaskSources.filter((source) => source.task_id === task.id)}
                operatorToken={operatorToken}
                workers={workers}
                busy={busy}
                onUpdate={onUpdate}
                onRemove={onRemove}
                onTransition={onTransition}
                onMove={onMove}
                onChangeWait={onChangeWait}
                onAssign={onAssign}
                onStartWorker={onStartWorker}
                onOpenWorker={onOpenWorker}
                onOpenTask={onOpenTask}
                prerequisiteCandidates={tasks}
                onPrerequisiteChanged={onPrerequisiteChanged}
                onFetchActivity={onFetchActivity}
                onFetchJiraComments={onFetchJiraComments}
                onAddJiraComment={onAddJiraComment}
                onRetryJira={onRetryJira}
                canMoveEarlier={false}
                canMoveLater={false}
                onMoveEarlier={() => undefined}
                onMoveLater={() => undefined}
                onDropBefore={() => undefined}
                dropTarget={false}
                onDragTarget={() => undefined}
                onDragLeave={() => undefined}
                onDragStart={taskReorder.start}
                onDragEnd={taskReorder.end}
              />
              {/* The panel reported a problem and offered nothing that could
                  resolve it, which is what the operator hit. It deliberately
                  does NOT offer "mark verified": this work is ten days old and
                  was done by workers against other repositories, so the only
                  thing the operator can honestly assert is that nobody can
                  establish where it went now. Operator ruling 2026-08-29,
                  decision 01a04d9f-da18-7d02-b47b-978f0a6b9a01. */}
              {unverifiableFor === task.id ? (
                <form
                  className="unverifiable-form"
                  onSubmit={(event) => {
                    event.preventDefault();
                    void markUnverifiable(task);
                  }}
                >
                  <label htmlFor={`unverifiable-${task.id}`}>Why can this no longer be checked?</label>
                  <textarea
                    id={`unverifiable-${task.id}`}
                    value={unverifiableNote}
                    onChange={(event) => setUnverifiableNote(event.target.value)}
                    placeholder="What you looked at, and what stopped you establishing where this went."
                    rows={2}
                  />
                  <div className="unverifiable-actions">
                    <button type="submit" className="secondary-button" disabled={busy || !unverifiableNote.trim()}>
                      Record as unverifiable
                    </button>
                    <button type="button" className="ghost-button" onClick={() => setUnverifiableFor(null)}>
                      Cancel
                    </button>
                  </div>
                  <small>This records that nobody could verify it. It never records that it shipped.</small>
                </form>
              ) : (
                <button
                  type="button"
                  className="ghost-button unverifiable-trigger"
                  onClick={() => { setUnverifiableFor(task.id); setUnverifiableNote(""); }}
                >
                  Cannot be verified now
                </button>
              )}
              </div>
            ))}
          </div>
        </section>
      )}

      {completedTasks.length > 0 && (
        <details
          ref={completedTasksPanel}
          className="completed-tasks"
          open={completedOpen}
          onToggle={(event) => {
            const open = event.currentTarget.open;
            setCompletedOpen(open);
            if (open) onCompletedPanelOpen?.();
          }}
        >
          <summary><span>Completed work</span><small>{completedTasks.length}</small></summary>
          <div className="task-grid compact">
            {completedOpen && completedTasks.map((task) => (
              <TaskCard
                key={task.id}
                task={task}
                jiraLink={jiraTaskLinks.find((link) => link.task_id === task.id)}
                emailSources={emailTaskSources.filter((source) => source.task_id === task.id)}
                operatorToken={operatorToken}
                workers={workers}
                busy={busy}
                onUpdate={onUpdate}
                onRemove={onRemove}
                onTransition={onTransition}
                onMove={onMove}
                onChangeWait={onChangeWait}
                onAssign={onAssign}
                onStartWorker={onStartWorker}
                onOpenWorker={onOpenWorker}
                onOpenTask={onOpenTask}
                prerequisiteCandidates={tasks}
                onPrerequisiteChanged={onPrerequisiteChanged}
                onFetchActivity={onFetchActivity}
                onFetchJiraComments={onFetchJiraComments}
                onAddJiraComment={onAddJiraComment}
                onRetryJira={onRetryJira}
                canMoveEarlier={false}
                canMoveLater={false}
                onMoveEarlier={() => undefined}
                onMoveLater={() => undefined}
                onDropBefore={() => undefined}
                dropTarget={false}
                onDragTarget={() => undefined}
                onDragLeave={() => undefined}
                onDragStart={taskReorder.start}
                onDragEnd={taskReorder.end}
              />
            ))}
          </div>
        </details>
      )}

      {removedTasks.length > 0 && <details className="removed-tasks">
        <summary><span>Removed local work</span><small>{removedTasks.length}</small></summary>
        <p>Recover a task removed from this Hive. Jira work stays under Jira and never appears here.</p>
        <div className="removed-task-list">
          {removedTasks.map((task) => <article key={task.id}>
            <span><strong>{task.title}</strong><small>Retired from {stateLabels[task.state]} · {new Date(task.updated_at * 1000).toLocaleString()}</small></span>
            <button
              type="button"
              className="secondary-button"
              disabled={busy || restoringTaskId === task.id}
              onClick={() => {
                setRestoreError(undefined);
                setRestoringTaskId(task.id);
                void onRestore(task)
                  .then(() => setRemovedTasks((current) => current.filter((candidate) => candidate.id !== task.id)))
                  .catch(() => setRestoreError(`“${task.title}” could not be restored. It remains available here.`))
                  .finally(() => setRestoringTaskId(undefined));
              }}
            >{restoringTaskId === task.id ? "Restoring…" : "Restore to board"}</button>
          </article>)}
        </div>
      </details>}
      {restoreError ? <p className="form-error" role="alert">{restoreError}</p> : null}
      {removedTasksLoadError ? (
        <div className="form-error task-board-retry" role="alert">
          <span>Removed local work could not be refreshed. No task was changed.</span>
          <button className="secondary-button" type="button" onClick={() => setRemovedTasksAttempt((attempt) => attempt + 1)}>Retry removed work</button>
        </div>
      ) : null}
    </div>
  );
}

function tasksCount(count: number) {
  return count === 1 ? "1 task" : `${count} tasks`;
}

/** A row, and its full card under it while open. */
function TaskRowWithCard({ open, card, cardId, children }: { open: boolean; card: ReactNode; cardId: string; children: ReactNode }) {
  return (
    <>
      {children}
      {open && <li className="task-row-card" id={cardId}>{card}</li>}
    </>
  );
}

export function workerName(sessionId: string): string {
  return `Claude ${sessionId.slice(-4).toUpperCase()}`;
}

function repositoryName(workspace: string): string {
  const parts = workspace.split(/[\\/]/).filter(Boolean);
  return parts.at(-1) ?? workspace;
}
