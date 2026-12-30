import { useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { refusedNativeAnswerNotice } from "./refusedNativeAnswer";

import type { DecisionClarification, DecisionRequest, DecisionSurface, OperatorWait, Task, TaskActivityPage, Worker } from "../api";
import DecisionClarificationPanel from "./DecisionClarificationPanel";
import AnswerImages, { SentImages, type FetchDecisionImage } from "./AnswerImages";
import CommandScript, { type FetchDecisionScript } from "./CommandScript";
import { MAX_ANSWER_IMAGES, toSentImages, type DraftImage, type SentImage } from "./answerImages";
import type { ReconcileClarification } from "./ClarificationRecovery";
import { useDecisionClarifications, type ReadClarifications } from "./useDecisionClarifications";
import { needsOperatorDecision, waitingForClarification } from "./decisionAttention";
import BeeMascot from "../brand/BeeMascot";
import DecisionInterview from "./DecisionInterview";
import LongText from "./LongText";
import ParkedWork, { isWaitingOnTheWorld } from "./ParkedWork";
import WorkActivity from "./WorkActivity";
import { useVisiblePolling } from "../runtime/useVisiblePolling";

const NO_WAITS: OperatorWait[] = [];

/** One item in Needs you's list: a card, or what a blocked task waits on the operator to do. */
type InboxItem =
  | { kind: "decision"; key: string; decision: DecisionRequest }
  | { kind: "wait"; key: string; wait: OperatorWait };

/** A card still waiting on someone, or a wait; anything else is history. */
function isPendingItem(item: InboxItem): boolean {
  return item.kind === "wait" || item.decision.state === "pending";
}

/**
 * The most settled requests one history search lists: the server's cap,
 * `MAX_DECISION_RESULTS`. A search that fills it may have more behind it.
 */
const HISTORY_SEARCH_LIMIT = 256;

/** What a history search found, for the text it searched (ADR 0301). */
type HistorySearch = { text: string; settled: DecisionRequest[]; capped: boolean } | { text: string; failed: true };

/** When a request was settled, as the server orders history by it. */
function settledAt(decision: DecisionRequest): number {
  return decision.resolved_at ?? decision.withdrawn_at ?? decision.updated_at;
}

/** Newest settlement first, then newest filed: the server's history order. */
function bySettlement(first: DecisionRequest, second: DecisionRequest): number {
  return settledAt(second) - settledAt(first) || second.created_at - first.created_at
    || (second.id < first.id ? -1 : second.id > first.id ? 1 : 0);
}

/** Time-sensitive cards first; a wait has no deadline of its own. */
function urgencyRank(item: InboxItem): number {
  return item.kind === "decision" && item.decision.urgency === "time_sensitive" ? 0 : 1;
}

/** How long the item has waited, as the time it began, in seconds. */
function since(item: InboxItem): number {
  return item.kind === "decision" ? item.decision.created_at : item.wait.waiting_since;
}

/// The repository a person recognises, out of an absolute workspace path.
function repoName(workspace: string) {
  const trimmed = workspace.replace(/\/+$/, "");
  return trimmed.slice(trimmed.lastIndexOf("/") + 1) || trimmed;
}

const kindLabel = {
  input: "Input",
  approval: "Approval",
  credentials: "Credentials",
  conflict: "Conflict",
  help: "Help",
};

type Props = {
  decisions: DecisionRequest[];
  tasks: Task[];
  workers: Worker[];
  busy: boolean;
  focusDecisionId?: string;
  focusRequest?: number;
  additionalPendingCount?: number;
  attentionCards?: ReactNode;
  coordinatorUnavailable?: boolean;
  /**
   * Rendered BELOW the requests, for panels that are not asking anything.
   *
   * Everything in `attentionCards` sits above the list and therefore claims to
   * outrank it. Queued briefings do not: their own copy says "Nothing is wrong
   * with these", and they were rendering above questions the operator has to
   * answer before work can continue.
   */
  trailingCards?: ReactNode;
  /**
   * What blocked tasks wait on the operator to do (ADR 0119), as items in the
   * same list as the cards (ADR 0255). The count is the caller's, in
   * `additionalPendingCount`; `renderWait` draws one item's body.
   */
  waits?: OperatorWait[];
  renderWait?: (wait: OperatorWait) => ReactNode;
  onOpenTask?: (taskId: string) => void;
  onFetchActivity?: (signal: AbortSignal) => Promise<TaskActivityPage>;
  /** `images` is passed only when the operator attached some (ADR 0174). */
  onResolve: (decision: DecisionRequest, action: string, note: string, surface: DecisionSurface, images?: SentImage[]) => Promise<void>;
  onAnswer?: (decision: DecisionRequest, answers: Record<string, string[]>, note: string, images?: SentImage[]) => Promise<void>;
  onFetchClarifications?: ReadClarifications;
  onReconcileClarification?: ReconcileClarification;
  onAskClarification?: (decision: DecisionRequest, id: string, question: string, images?: SentImage[]) => Promise<DecisionClarification>;
  /** Reads back a sent screenshot to show it. Without it, sent ones are counted. */
  onFetchImage?: FetchDecisionImage;
  /** Reads a command card's script when the operator opens it (ADR 0187). */
  onFetchScript?: FetchDecisionScript;
  /**
   * Searches all settled requests for text (ADR 0301). The page holds only the
   * newest of them, so without this a search finds only those.
   */
  onSearchHistory?: (text: string, signal: AbortSignal) => Promise<DecisionRequest[]>;
};

export default function DecisionInbox({ decisions, tasks, workers, busy, focusDecisionId, focusRequest, additionalPendingCount = 0, attentionCards, coordinatorUnavailable = false, trailingCards, waits = NO_WAITS, renderWait, onOpenTask, onFetchActivity, onResolve, onAnswer, onFetchClarifications, onAskClarification, onReconcileClarification, onFetchImage, onFetchScript, onSearchHistory }: Props) {
  const [view, setView] = useState<"attention" | "activity" | "parked">("attention");
  const clarifications = useDecisionClarifications(decisions, view === "attention" ? onFetchClarifications : undefined);
  const tabId = useId();
  const attentionTab = useRef<HTMLButtonElement>(null);
  const activityTab = useRef<HTMLButtonElement>(null);
  const parkedTab = useRef<HTMLButtonElement>(null);
  const pendingNavigation = useRef(false);
  const [showResolved, setShowResolved] = useState(false);
  const [filter, setFilter] = useState("");
  const query = filter.trim().toLowerCase();
  const [historySearch, setHistorySearch] = useState<HistorySearch>();
  const [notes, setNotes] = useState<Record<string, string>>({});
  const [dismissConfirmId, setDismissConfirmId] = useState<string>();
  const [speakingId, setSpeakingId] = useState<string>();
  const [spoken, setSpoken] = useState<Record<string, string>>({});
  // Screenshots going with a decision's note (`<id>:note`) or its answer in
  // the operator's own words (`<id>:words`). Kept here for the same reason the
  // text is: a refresh or a tab switch must not lose them.
  const [drafts, setDrafts] = useState<Record<string, DraftImage[]>>({});
  const [submissionErrors, setSubmissionErrors] = useState<Record<string, string>>({});
  const [submittingIds, setSubmittingIds] = useState<Set<string>>(new Set());
  const inFlight = useRef(new Set<string>());
  const currentDecisions = useRef(decisions);
  currentDecisions.current = decisions;
  const [activity, setActivity] = useState<TaskActivityPage>();
  const [activityLoading, setActivityLoading] = useState(false);
  const [activityFailed, setActivityFailed] = useState(false);
  const taskNames = useMemo(() => new Map(tasks.map((task) => [task.id, task.title])), [tasks]);
  const workerNames = useMemo(() => new Map(workers.map((worker) => [worker.id, worker.name])), [workers]);
  // Which repository this is about. The operator could not tell from the card:
  // the only mention of it was inside the evidence prose, and on a Queen-raised
  // approval the requester's own workspace is the Queen directory, not the repo
  // the decision concerns. So the linked task wins, and the requester is the
  // fallback for a decision with no task.
  const taskRepos = useMemo(() => new Map(tasks.map((task) => [task.id, task.workspace])), [tasks]);
  const workerRepos = useMemo(() => new Map(workers.map((worker) => [worker.id, worker.workspace])), [workers]);
  // A pending card the operator can already see keeps its place. The server
  // orders decisions newest first, so without this an arrival during an
  // ordinary refresh is inserted ABOVE the card being read and shoves it down
  // a whole card height — between reading an action and pressing it. Scroll
  // and focus were held still earlier; the list itself was still reflowing.
  //
  // New arrivals land at the bottom and announce themselves through the count.
  // Resolved history keeps the server's order: the card answered or withdrawn
  // last comes first, whenever it was filed.
  //
  // ⚠️ ONE LIST (ADR 0255). What a blocked task waits on the operator to do
  // is an item here beside the cards, not a block above them: the operator
  // chose one list, one item per task (2026-12-12). What is already waiting
  // when the page opens is ordered time-sensitive first, then the longest
  // waiting first, and what arrives later still lands at the bottom.
  const pendingOrder = useRef<string[]>([]);
  const visible = useMemo(() => {
    // A command card Queen may grant is hers (ADR 0159): it is listed in her
    // queue on the Queues page, and joins this list only if she hands it on.
    const shown: InboxItem[] = [
      ...decisions
        .filter((decision) => (showResolved || decision.state === "pending")
          && !(decision.state === "pending" && decision.awaiting_queen))
        .map((decision): InboxItem => ({ kind: "decision", key: decision.id, decision })),
      // A wait that joined a pending card is shown on it, not as its own item.
      ...waits.filter((wait) => !wait.queen_late && !wait.asked_on)
        .map((wait): InboxItem => ({ kind: "wait", key: `wait:${wait.task_id}`, wait })),
    ];
    const stillPending = new Set(shown.filter(isPendingItem).map((item) => item.key));
    pendingOrder.current = pendingOrder.current.filter((key) => stillPending.has(key));
    const ordered = new Set(pendingOrder.current);
    const arrivals = shown.filter((item) => isPendingItem(item) && !ordered.has(item.key))
      .sort((first, second) => urgencyRank(first) - urgencyRank(second) || since(first) - since(second));
    for (const item of arrivals) pendingOrder.current.push(item.key);
    const positions = new Map(pendingOrder.current.map((key, index) => [key, index]));
    const place = (item: InboxItem) => isPendingItem(item) ? positions.get(item.key)! : Number.MAX_SAFE_INTEGER;
    return [...shown].sort((first, second) => place(first) - place(second));
  }, [decisions, waits, showResolved]);
  // What a search reads on each item: what its card shows, its answer, and
  // the requester and tasks behind it, as the server's history search does
  // (HISTORY_MATCH in the store). Case is ignored.
  const matches = useCallback((item: InboxItem) => {
    if (item.kind === "wait") {
      const { wait } = item;
      return [wait.task_title, wait.worker_name ?? "", wait.asked_by?.name ?? "", wait.needs, wait.details ?? "", taskRepos.get(wait.task_id) ?? ""]
        .some((text) => text.toLowerCase().includes(query));
    }
    const { decision } = item;
    const taskIds = [decision.task_id, ...(decision.linked_tasks ?? []).map((link) => link.task_id)]
      .filter((id): id is string => Boolean(id));
    return [
      decision.title, decision.summary ?? "", decision.reason, decision.suggested_action,
      decision.resolution_action ?? "", decision.resolution_note, decision.withdrawal_reason ?? "",
      ...Object.entries(decision.resolution_answers ?? {}).flat(2),
      workerNames.get(decision.requesting_worker_id) ?? "", workerRepos.get(decision.requesting_worker_id) ?? "",
      ...taskIds.flatMap((id) => [taskNames.get(id) ?? "", taskRepos.get(id) ?? ""]),
    ].some((text) => text.toLowerCase().includes(query));
  }, [query, taskNames, taskRepos, workerNames, workerRepos]);
  // ⚠️ FILTERED AFTER ORDERING, never before. The pending order above is
  // remembered across renders, and an item filtered out of it would lose its
  // place and come back at the bottom once the filter is cleared: a card
  // would move while the operator reads it.
  //
  // History is searched on the server too, because the page holds only the
  // newest settled requests (ADR 0301). Until that answer arrives, and for
  // anything settled since it was read, the ones held here are searched.
  const searchingHistory = showResolved && Boolean(query) && Boolean(onSearchHistory) && historySearch?.text !== query;
  const listed = useMemo(() => {
    if (!query) return visible;
    const pendingMatches = visible.filter((item) => isPendingItem(item) && matches(item));
    if (!showResolved) return pendingMatches;
    const held = new Set(decisions.map((decision) => decision.id));
    const found = historySearch?.text === query && "settled" in historySearch
      ? historySearch.settled.filter((decision) => decision.state !== "pending" && !held.has(decision.id))
      : [];
    const settled = [
      ...visible.flatMap((item) => !isPendingItem(item) && item.kind === "decision" && matches(item) ? [item.decision] : []),
      ...found,
    ].sort(bySettlement);
    return [...pendingMatches, ...settled.map((decision): InboxItem => ({ kind: "decision", key: decision.id, decision }))];
  }, [visible, query, showResolved, matches, decisions, historySearch]);

  useEffect(() => {
    if (!showResolved || !query || !onSearchHistory) {
      setHistorySearch(undefined);
      return;
    }
    // Once the operator stops typing: a search reads every settled request.
    const controller = new AbortController();
    const text = filter.trim();
    const timer = window.setTimeout(() => {
      onSearchHistory(text, controller.signal).then(
        (found) => setHistorySearch({ text: query, settled: found, capped: found.length >= HISTORY_SEARCH_LIMIT }),
        () => { if (!controller.signal.aborted) setHistorySearch({ text: query, failed: true }); },
      );
    }, 300);
    return () => { window.clearTimeout(timer); controller.abort(); };
  }, [showResolved, query, filter, onSearchHistory]);
  const matchCount = `${listed.length} ${listed.length === 1 ? "request matches" : "requests match"}`;
  const filterStatus = !query ? ""
    : searchingHistory ? "Searching all history…"
    : historySearch && "failed" in historySearch ? `${matchCount} among the newest history. All history could not be searched.`
    : historySearch?.capped ? `${matchCount}, the newest only. Add words to narrow it.`
    : matchCount;
  const pending = decisions.filter(needsOperatorDecision).length;
  const waitingReplies = decisions.filter(waitingForClarification).length;
  const pendingTotal = pending + additionalPendingCount;

  useEffect(() => {
    // Draft UI state belongs to pending requests, not every request ever seen
    // during a multi-day browser session. Never carry a resolved answer forward.
    const pendingIds = new Set(decisions.filter((decision) => decision.state === "pending").map((decision) => decision.id));
    const prune = (previous: Record<string, string>) => {
      const entries = Object.entries(previous).filter(([id]) => pendingIds.has(id));
      return entries.length === Object.keys(previous).length ? previous : Object.fromEntries(entries);
    };
    setNotes(prune);
    setSpoken(prune);
    setSubmissionErrors(prune);
    setDrafts((previous) => {
      const entries = Object.entries(previous).filter(([key]) => pendingIds.has(key.slice(0, key.indexOf(":"))));
      return entries.length === Object.keys(previous).length ? previous : Object.fromEntries(entries);
    });
    setSpeakingId((id) => id && pendingIds.has(id) ? id : undefined);
    setDismissConfirmId((id) => id && pendingIds.has(id) ? id : undefined);
  }, [decisions]);

  async function submitDecision(decision: DecisionRequest, action: () => Promise<void>) {
    if (busy || inFlight.current.has(decision.id)) return;
    inFlight.current.add(decision.id);
    setSubmittingIds(new Set(inFlight.current));
    setSubmissionErrors(current => ({ ...current, [decision.id]: "" }));
    try {
      await action();
      setSpeakingId(current => current === decision.id ? undefined : current);
    } catch (error) {
      if (currentDecisions.current.some(current => current.id === decision.id && current.state === "pending")) {
        setSubmissionErrors(current => ({ ...current, [decision.id]: error instanceof Error ? error.message : "Your answer could not be sent. It is still here to retry." }));
      }
    } finally {
      inFlight.current.delete(decision.id);
      setSubmittingIds(new Set(inFlight.current));
    }
  }

  function submitAnswer(decision: DecisionRequest, answers: Record<string, string[]>, note: string, images: SentImage[] = []) {
    return submitDecision(decision, async () => {
      if (!onAnswer) throw new Error("Answers cannot be sent from this view. Your text has been kept.");
      await (images.length ? onAnswer(decision, answers, note, images) : onAnswer(decision, answers, note));
    });
  }

  /** A ruling or dismissal carries the note's screenshots. */
  function resolveWithNote(decision: DecisionRequest, action: string, note: string, surface: DecisionSurface) {
    const images = toSentImages(drafts[`${decision.id}:note`] ?? []);
    return submitDecision(decision, () => images.length
      ? onResolve(decision, action, note, surface, images)
      : onResolve(decision, action, note, surface));
  }

  const changeDrafts = (key: string) => (update: (current: DraftImage[]) => DraftImage[]) =>
    setDrafts((current) => ({ ...current, [key]: update(current[key] ?? []) }));

  // Navigation owns one focus request, including when its data arrives later.
  // Refreshes cannot create another request or pull the operator out of Activity.
  useEffect(() => {
    pendingNavigation.current = Boolean(focusDecisionId);
    // A filter could hide the card being opened.
    if (focusDecisionId) { setView("attention"); setFilter(""); }
  }, [focusDecisionId, focusRequest]);

  useEffect(() => {
    if (!pendingNavigation.current || view !== "attention") return;
    if (!focusDecisionId) return;
    if (!showResolved && decisions.some((decision) => decision.id === focusDecisionId && decision.state !== "pending")) {
      setShowResolved(true);
      return;
    }
    const frame = requestAnimationFrame(() => {
      const card = document.querySelector<HTMLElement>(`[data-decision-id="${CSS.escape(focusDecisionId)}"]`);
      if (!card) return;
      pendingNavigation.current = false;
      card?.scrollIntoView({ behavior: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth", block: "center" });
      card?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [focusDecisionId, focusRequest, showResolved, view, decisions]);

  // Manual activation: arrows move focus; Enter/Space selects a tab. Merely
  // exploring tabs must not launch the asynchronous Activity read.
  const moveTabFocus = (event: KeyboardEvent<HTMLButtonElement>) => {
    // ⚠️ A ROVING TABINDEX OVER A LIST, NOT A HARDCODED PAIR. This used to
    // toggle between exactly two refs, so a third tab would have been
    // unreachable by arrow key — an accessibility defect rather than a
    // cosmetic one, and a silent one, since the tab still renders and still
    // responds to a mouse.
    const order = [attentionTab.current, parkedTab.current, activityTab.current].filter(
      (tab): tab is HTMLButtonElement => tab !== null,
    );
    const here = order.indexOf(event.currentTarget);
    let target: HTMLButtonElement | null;
    if (event.key === "Home") target = order[0] ?? null;
    else if (event.key === "End") target = order[order.length - 1] ?? null;
    else if (event.key === "ArrowLeft") target = order[(here - 1 + order.length) % order.length] ?? null;
    else if (event.key === "ArrowRight") target = order[(here + 1) % order.length] ?? null;
    else return;
    event.preventDefault();
    target?.focus();
  };

  const readActivity = useCallback(async (signal: AbortSignal) => {
    if (!onFetchActivity) return;
    setActivityLoading(true);
    setActivityFailed(false);
    const timedOut = () => {
      if (signal.reason?.name === "TimeoutError") {
        setActivityFailed(true);
        setActivityLoading(false);
      }
    };
    signal.addEventListener("abort", timedOut, { once: true });
    try {
      const result = await onFetchActivity(signal);
      if (!signal.aborted) setActivity(result);
    } catch {
      if (!signal.aborted) setActivityFailed(true);
    } finally {
      signal.removeEventListener("abort", timedOut);
      if (!signal.aborted) setActivityLoading(false);
    }
  }, [onFetchActivity]);
  // Fetch on entry/return or explicit refresh, never on an interval. The shared
  // owner coalesces requests and cancels on hide, navigation, or disposal.
  const loadActivity = useVisiblePolling(readActivity, view === "activity" && Boolean(onFetchActivity), null);
  // COUNTS BOTH KINDS, and the panel keeps them apart. A park is the operator's
  // own decision to wait; an external wait is the world's. Both are invisible
  // on this page otherwise, and since 07c24d3d both are silent too.
  const parkedTotal = useMemo(
    () => tasks.filter(isWaitingOnTheWorld).length,
    [tasks],
  );

  return (
    <section className="decision-inbox" aria-labelledby="decision-inbox-heading">
      <h3 id="decision-inbox-heading" className="sr-only">What needs you</h3>
      <div className="attention-tabs" role="tablist" aria-label="Attention workspace">
        <button ref={attentionTab} id={`${tabId}-attention`} role="tab" aria-controls={`${tabId}-panel`} tabIndex={view === "attention" ? 0 : -1} aria-selected={view === "attention"} onKeyDown={moveTabFocus} onClick={() => setView("attention")}>Needs you <small>{pendingTotal}</small></button>
        <button ref={parkedTab} id={`${tabId}-parked`} role="tab" aria-controls={`${tabId}-panel`} tabIndex={view === "parked" ? 0 : -1} aria-selected={view === "parked"} onKeyDown={moveTabFocus} onClick={() => setView("parked")}>Parked <small>{parkedTotal}</small></button>
        <button ref={activityTab} id={`${tabId}-activity`} role="tab" aria-controls={`${tabId}-panel`} tabIndex={view === "activity" ? 0 : -1} aria-selected={view === "activity"} onKeyDown={moveTabFocus} onClick={() => { pendingNavigation.current = false; if (view === "activity") void loadActivity(); else setView("activity"); }}>Activity</button>
      </div>
      <div id={`${tabId}-panel`} role="tabpanel" aria-labelledby={`${tabId}-${view}`}>
      {view === "parked" && <ParkedWork tasks={tasks} onOpenTask={onOpenTask} />}
      {view === "activity" && <WorkActivity activity={activity} tasks={tasks} workers={workers} loading={activityLoading} failed={activityFailed} onRetry={() => void loadActivity()} onOpenTask={onOpenTask} />}
      {/* Keep pending forms owned by the inbox across tab switches. Hidden
          controls leave the accessibility tree; clarification reads remain
          disabled on Activity. Changed questions still reset their keyed form. */}
      <div hidden={view !== "attention"}>
      <div className="decision-inbox-intro">
        {waitingReplies > 0 && <p className="muted">{waitingReplies} {waitingReplies === 1 ? "conversation is" : "conversations are"} waiting for a reply, not an answer from you. Your decision options remain available.</p>}
        <div className="decision-inbox-controls">
          <label className="decision-filter">
            <span>Find a request</span>
            <input type="search" value={filter} maxLength={200} placeholder="Title, worker, repository, or answer" onChange={(event) => setFilter(event.target.value)} />
          </label>
          <label className="decision-history-toggle">
            <input type="checkbox" checked={showResolved} onChange={(event) => setShowResolved(event.target.checked)} />
            Show history
          </label>
        </div>
      </div>
      {/* Always in the page, so a screen reader hears each new count. */}
      <p className="decision-filter-status" role="status">{filterStatus}</p>

      {/*
        * Reserving the cards' space, per the operator's ruling on item 48's
        * second door. Each of these appears and disappears on live state, and
        * Queen's status changes on her own cycle, so any of them mounting
        * shoved the list below down by a whole card — the same jump that was
        * reported for an inserted decision, arriving through a different door.
        *
        * The reservation applies only while there is a list to disturb. With
        * nothing waiting there is nothing below to shove, and holding a card's
        * worth of blank above "Nothing needs your attention" would be the
        * oddity the alternative layout was rejected for.
        */}
      <div className={listed.length > 0 ? "decision-attention-cards reserved" : "decision-attention-cards"}>
        {attentionCards}
        {coordinatorUnavailable && <p role="status">Coordination status could not refresh. Showing last known work; it may have changed.</p>}
      </div>

      {query && listed.length === 0 ? (
        // Said whatever else is on the page: the cards above are not filtered.
        <div className="decision-empty">
          <BeeMascot className="empty-bee" expression="focused" />
          <p className="eyebrow">{searchingHistory ? "Searching" : "Filtered"}</p>
          <h3>{searchingHistory ? "Searching all history…" : "No matching requests"}</h3>
          <p>{showResolved ? "Nothing waiting or in history contains that." : "Nothing waiting contains that. Show history to search what was answered too."}</p>
        </div>
      ) : visible.length === 0 && additionalPendingCount === 0 && !coordinatorUnavailable ? (
        <div className="decision-empty">
          <BeeMascot className="empty-bee" expression="available" />
          <p className="eyebrow">All clear</p>
          <h3>{pending === 0 ? "Nothing needs your attention" : "No matching requests"}</h3>
          <p>Routine worker activity stays quiet. Only judgment, credentials, conflicts, or requested help land here.</p>
        </div>
      ) : (
        <div className="decision-list">
          {listed.map((item) => {
            if (item.kind === "wait") {
              return (
                <article className="decision-card urgency-normal state-pending operator-wait-item" data-wait-task-id={item.wait.task_id} key={item.key}>
                  {renderWait?.(item.wait)}
                </article>
              );
            }
            const decision = item.decision;
            const joined = decision.state === "pending" ? waits.filter((wait) => wait.asked_on === decision.id) : [];
            const requester = workerNames.get(decision.requesting_worker_id) ?? "Worker";
            const repo = (decision.task_id ? taskRepos.get(decision.task_id) : undefined)
              ?? workerRepos.get(decision.requesting_worker_id);
            const note = notes[decision.id] ?? "";
            const noteImages = drafts[`${decision.id}:note`] ?? [];
            const wordsImages = drafts[`${decision.id}:words`] ?? [];
            const decisionBusy = busy || submittingIds.has(decision.id);
            // Combine only an exact displayed match. Authored commands and
            // identifiers are case-sensitive; a similar answer is not advice.
            const recommendedAction = decision.suggested_action !== "" && decision.state === "pending" && !decision.questions?.length
              ? decision.allowed_actions.find(action => humanize(action).trim() === humanize(decision.suggested_action).trim())
              : undefined;
            const recommendationId = `${tabId}-recommendation-${decision.id}`;
            return (
              <article className={`decision-card urgency-${decision.urgency} state-${decision.state}`} data-decision-id={decision.id} key={decision.id} tabIndex={-1}>
                <header>
                  <div className="decision-requester">
                    <span className="decision-bee"><BeeMascot expression={decision.urgency === "time_sensitive" ? "blocked" : "focused"} /></span>
                    <div>
                      <p className="eyebrow">{requester} · {kindLabel[decision.kind]}{repo ? <> · <span className="decision-repo" title={repo}>{repoName(repo)}</span></> : null}</p>
                      <h4>{decision.title}</h4>
                    </div>
                  </div>
                  <span className={`decision-urgency ${decision.state === "pending" ? decision.urgency : "settled"}`}>{decision.state === "withdrawn" ? "Withdrawn" : decision.state === "resolved" ? "Answered" : waitingForClarification(decision) ? "Waiting for reply" : decision.urgency === "time_sensitive" ? "Time-sensitive" : "When ready"}</span>
                </header>
                {/* What is being decided comes first and stays short. The
                    reason, risk and evidence are the argument behind it — on
                    the live inbox they ran to about five thousand characters
                    together — so they fold behind it rather than in front. */}
                {decision.summary ? <div className="decision-summary"><LongText text={decision.summary} label="the summary" foldAbove={300} /></div> : null}
                {/* ⚠️ ONE ASK, ONE ITEM (ADR 0255). The task was already
                    waiting on the operator when this card was filed on it, so
                    the wait shows here instead of as an item of its own, with
                    what its worker wrote. Answering this card answers it. */}
                {joined.map((wait) => (
                  <div className="decision-joined-wait" key={wait.task_id}>
                    <p className="eyebrow">{wait.worker_name ? `${wait.worker_name}'s task also waits on you for` : "The task also waits on you for"}</p>
                    <p><strong>{wait.needs}</strong></p>
                    {wait.details && <p className="operator-wait-details">{wait.details}</p>}
                    <p className="muted">Answering this card answers it too, and sends {wait.task_title} back to its worker.</p>
                  </div>
                ))}
                {/* ⚠️ ABOVE THE RECOMMENDATION AND BELOW THE SUMMARY. The
                    operator already believes they answered this; the first thing
                    to establish is that Swarm saw it and why it could not be
                    used. Buried under the risk fold it would be indistinguishable
                    from the silence this exists to end. */}
                {decision.state === "pending" && decision.refused_native_answer
                  ? <p className="decision-refused-answer" role="status">
                      {refusedNativeAnswerNotice(decision.refused_native_answer.reason)}
                    </p>
                  : null}
                {/* ⚠️ SAID BEFORE THEY ANSWER, NOT AFTER. The operator answered
                    decision 01a0939d in a worker's terminal and it never
                    cleared — it had no questions, so no capture could ever have
                    matched it, and nothing told them either way. "It never went
                    away." A refusal afterwards only explains; this prevents.
                    Only shown while pending and only when it is TRUE: an item
                    that cannot be answered in a terminal says nothing, because
                    the control room already works and a second instruction on
                    every item would be noise. */}
                {decision.state === "pending" && decision.terminal_answerable
                  ? <p className="decision-terminal-answerable" role="status">
                      You can answer this in {requester}'s terminal, or here.
                    </p>
                  : null}
                {decision.order ? <OrderWording order={decision.order} pending={decision.state === "pending"} /> : null}
                {decision.suggested_action && recommendedAction === undefined && <div className="decision-ask"><span>{requester} {decision.state === "pending" ? "recommends" : "recommended"}</span><LongText text={humanize(decision.suggested_action)} label="the recommendation" foldAbove={300} /></div>}
                {decision.suggested_action === "" && <div className="decision-ask"><span>{requester}'s view</span><p>No preference</p></div>}
                {decision.risk && <dl className="decision-context">
                  <div className="decision-risk"><dt>Risk</dt><dd><LongText text={decision.risk} label="the risk" foldAbove={300} /></dd></div>
                </dl>}
                {onFetchClarifications && onAskClarification && <DecisionClarificationPanel
                  requester={requester}
                  pending={decision.state === "pending"}
                  waiting={waitingForClarification(decision)}
                  roundCount={decision.clarification?.round_count ?? 0}
                  replyAvailable={decision.clarification?.next_move === "operator" && decision.clarification.latest_reply_at !== null}
                  workerNames={workerNames}
                  {...clarifications.forDecision(decision)}
                  onReload={() => clarifications.reload(decision.id)}
                  onReconcile={onReconcileClarification ? async request => {
                    const saved = await onReconcileClarification(request);
                    clarifications.reload(decision.id);
                    return saved;
                  } : undefined}
                  onAsk={async (id, question, images = []) => {
                    const saved = await (images.length
                      ? onAskClarification(decision, id, question, images)
                      : onAskClarification(decision, id, question));
                    clarifications.reload(decision.id);
                    return saved;
                  }}
                  sentImages={decision.images ?? []}
                  onFetchImage={onFetchImage}
                />}
                {decision.state === "pending" && decision.questions?.length ? (
                  <div className="decision-resolution">
                    {/* An interview offers no buttons: the asker did not know
                        what to offer, which is why it asked. Dismissal stays
                        available, and needs a reason, so "hold for now" and
                        "stop asking me" cannot be recorded identically. */}
                    <DecisionInterview
                      questions={decision.questions}
                      busy={decisionBusy}
                      onAnswer={(answers, answerNote, images = []) => { setDismissConfirmId(undefined); void submitAnswer(decision, answers, answerNote, images); }}
                    />
                    <div className="decision-actions">
                      <button
                        type="button"
                        className="secondary-button decision-dismiss"
                        disabled={decisionBusy || !note.trim()}
                        title={note.trim() ? "Decline to answer, telling the worker why" : "Dismissing an interview needs a reason the worker can act on"}
                        onClick={() => { setDismissConfirmId(undefined); void submitDecision(decision, () => onResolve(decision, "dismissed", note, "inbox_dismiss")); }}
                      >Decline with a reason</button>
                      <label className="decision-dismiss-reason">
                        <span>Reason</span>
                        <input value={note} maxLength={4000} disabled={decisionBusy} placeholder="Why you are not answering now" onChange={(event) => setNotes((current) => ({ ...current, [decision.id]: event.target.value }))} />
                      </label>
                    </div>
                  </div>
                ) : decision.state === "pending" ? (
                  <div className="decision-resolution">
                    {decision.requested_command ? (
                      // THE COMMAND IS SHOWN BECAUSE ONE BUTTON BELOW GRANTS IT.
                      // Approving "the one contact formula-column test" is not
                      // approving a command you never saw, and a grant that
                      // compiled from prose the operator read loosely would be a
                      // worse trade than the block it removes. What is rendered
                      // here is the exact text that becomes the rule.
                      //
                      // Not truncated and not styled down: this is the part of
                      // the card that carries the consequence.
                      <div className="decision-command">
                        <p className="eyebrow">{decision.command_refusal ? "Command auto mode refused" : "Command this would allow"}</p>
                        {decision.command_refusal ? (
                          // Read from a field only Swarm writes, so a worker's
                          // own request cannot borrow this line.
                          <p className="decision-command-origin">
                            Swarm filed this, not the worker, when Claude's auto mode refused it
                            {decision.command_refusal.reason ? ` ${decision.command_refusal.reason}` : ""} after
                            your approval on this task.
                          </p>
                        ) : null}
                        {decision.queen_handoff_reason ? (
                          <p className="decision-command-origin decision-command-queen">
                            Queen handed this to you: {decision.queen_handoff_reason}
                          </p>
                        ) : null}
                        <pre><code>{decision.requested_command}</code></pre>
                        {decision.requested_script ? (
                          <dl className="decision-command-script">
                            <div><dt>Script it runs</dt><dd><code>{decision.requested_script.path}</code></dd></div>
                            <div><dt>sha256 when asked</dt><dd><code>{decision.requested_script.sha256}</code></dd></div>
                          </dl>
                        ) : null}
                        {decision.requested_script ? <CommandScript decisionId={decision.id} onFetchScript={onFetchScript} /> : null}
                        <small>
                          Grants permission for this exact command, once, for this worker only, in
                          the session that asked. The worker still needs to run it. Permission
                          expires when the task leaves the board
                          {decision.requested_script ? " or the script changes; Allow is refused if it already has" : ""}. Any other
                          command still goes through the worker's normal permission checks.
                        </small>
                      </div>
                    ) : null}
                    <details className="decision-argument decision-note">
                      <summary>{note.trim() || noteImages.length ? "Edit your note" : "Add an optional note"}{noteImages.length ? ` · ${noteImages.length} ${noteImages.length === 1 ? "screenshot" : "screenshots"}` : ""}</summary>
                      <AnswerImages images={noteImages} onChange={changeDrafts(`${decision.id}:note`)} limit={MAX_ANSWER_IMAGES - wordsImages.length} disabled={decisionBusy}>
                        <label><span>Optional note</span><textarea value={note} maxLength={4000} disabled={decisionBusy} onChange={(event) => setNotes((current) => ({ ...current, [decision.id]: event.target.value }))} placeholder="Add context for the worker" /></label>
                      </AnswerImages>
                    </details>
                    <div className="decision-actions">
                      {decision.allowed_actions.map((action) => (
                        <button key={action} type="button"
                          className={action === recommendedAction ? "primary-action decision-recommended-action" : "secondary-button"}
                          aria-describedby={action === recommendedAction ? recommendationId : undefined}
                          disabled={decisionBusy}
                          onClick={() => { setDismissConfirmId(undefined); void resolveWithNote(decision, action, note, "inbox_action"); }}>
                          {action === recommendedAction && <span id={recommendationId} className="decision-action-recommendation" aria-hidden="true">{requester} recommends</span>}
                          <span>{humanize(action)}</span>
                        </button>
                      ))}
                      {/* The buttons above are the asker's guesses. When none
                          of them is the answer, the answer is still the
                          operator's to give — pressing the closest one or
                          dismissing both lose it. */}
                      <button
                        type="button"
                        className="secondary-button"
                        disabled={decisionBusy}
                        aria-expanded={speakingId === decision.id}
                        aria-controls={`${tabId}-answer-${decision.id}`}
                        onClick={() => setSpeakingId(speakingId === decision.id ? undefined : decision.id)}
                      >{speakingId === decision.id ? "Never mind" : "Say something else"}</button>
                      <button
                        type="button"
                        className="secondary-button decision-dismiss"
                        disabled={decisionBusy}
                        title="Resolve this request without taking any proposed action"
                        onClick={() => {
                          if (dismissConfirmId !== decision.id) {
                            setDismissConfirmId(decision.id);
                            return;
                          }
                          setDismissConfirmId(undefined);
                          void resolveWithNote(decision, "dismissed", note, "inbox_dismiss");
                        }}
                      >
                        {dismissConfirmId === decision.id ? "Confirm dismiss" : "Dismiss request"}
                      </button>
                    </div>
                    {speakingId === decision.id ? (
                      <div id={`${tabId}-answer-${decision.id}`} className="decision-own-words" role="group" aria-label="Answer in your own words">
                        <AnswerImages images={wordsImages} onChange={changeDrafts(`${decision.id}:words`)} limit={MAX_ANSWER_IMAGES - noteImages.length} disabled={decisionBusy}>
                          <label>
                            <span>Tell the worker what to do instead</span>
                            <textarea
                              rows={3}
                              disabled={decisionBusy}
                              value={spoken[decision.id] ?? ""}
                              maxLength={4000}
                              placeholder="Describe the outcome you want instead"
                              onChange={(event) => setSpoken((current) => ({ ...current, [decision.id]: event.target.value }))}
                            />
                          </label>
                        </AnswerImages>
                        <button
                          type="button"
                          className="primary-action"
                          disabled={decisionBusy || !(spoken[decision.id] ?? "").trim()}
                          onClick={() => {
                            // The note goes too, so its screenshots do.
                            void submitAnswer(decision, { Answer: [(spoken[decision.id] ?? "").trim()] }, note, toSentImages([...wordsImages, ...noteImages]));
                          }}
                        >Send this instead</button>
                      </div>
                    ) : null}
                  </div>
                ) : decision.state === "withdrawn" ? (
                  <div className="decision-resolved"><p><strong>Withdrawn</strong>{decision.withdrawal_reason ? ` · ${decision.withdrawal_reason}` : ""}</p><span>No operator decision or approval was recorded.</span></div>
                ) : (
                  <div className="decision-resolved"><p>{decision.granted_by_queen ? "Granted by Queen: " : null}<strong>{humanize(decision.resolution_action ?? "resolved")}</strong>{decision.resolution_note ? ` · ${decision.resolution_note}` : ""}</p><span className={`delivery-state ${decision.delivery_state ?? "recorded"}`}>{deliveryLabel(decision.delivery_state)}</span>
                    <SentImages images={(decision.images ?? []).filter((image) => !image.clarification_id)} onFetchImage={onFetchImage} label="Screenshots you sent with this answer" />
                  </div>
                )}
                {decision.state === "pending" && submissionErrors[decision.id] && <p className="field-error" role="alert">{submissionErrors[decision.id]}</p>}
                <details className="decision-argument">
                  <summary>Why, and what it rests on</summary>
                  {decision.task_id && <dl className="decision-context"><div><dt>Task</dt><dd>{onOpenTask ? <button type="button" className="decision-task-link" onClick={() => onOpenTask(decision.task_id!)}>{taskNames.get(decision.task_id) ?? "Linked task"}</button> : taskNames.get(decision.task_id) ?? "Linked task"}</dd></div></dl>}
                  {!!decision.linked_tasks?.length && <div>
                    <p className="eyebrow">Also waiting on this answer</p>
                    <ul>{decision.linked_tasks.map((link) => <li key={link.task_id}>
                      {onOpenTask ? <button type="button" className="decision-task-link" onClick={() => onOpenTask(link.task_id)}>{taskNames.get(link.task_id) ?? "Linked task"}</button> : taskNames.get(link.task_id) ?? "Linked task"}
                      {" · "}{link.reason}
                    </li>)}</ul>
                    <p>This does not extend command approval to these tasks.</p>
                  </div>}
                  <DecisionReason reason={decision.reason} />
                  {decision.evidence && <div><p className="eyebrow">Evidence</p><LongText text={decision.evidence} label="the evidence" /></div>}
                </details>
              </article>
            );
          })}
        </div>
      )}
      </div>
      </div>
      {trailingCards}
    </section>
  );
}

function deliveryLabel(state: DecisionRequest["delivery_state"]): string {
  switch (state) {
    case "queued": return "Waiting for a quiet moment";
    case "dispatching": return "Sending now";
    case "delivered": return "Delivered to worker";
    case "uncertain": return "Delivery uncertain · worker can retrieve it";
    default: return "Recorded before delivery tracking";
  }
}
function humanize(value: string): string {
  // Older actions are bare lower-case machine keys. Authored action sentences
  // can contain exact commands, identifiers and case-sensitive settings; their
  // wording is evidence for a decision and must not be rewritten for display.
  return /^[a-z]+(?:_[a-z]+)*$/.test(value)
    ? value.replaceAll("_", " ").replace(/^./, (letter) => letter.toUpperCase())
    : value;
}

const queenSectionLabels: Record<string, string> = {
  "dispatchable now": "Can proceed now",
  "blocked on your ruling": "Needs your ruling",
  "not delegable / out of scope this run": "Cannot proceed in this review",
};

/** Both wordings on the card's face: one press makes the second one binding. */
function OrderWording({ order, pending }: { order: NonNullable<DecisionRequest["order"]>; pending: boolean }) {
  const same = order.said?.trim() === order.saved;
  return (
    <div className="decision-order">
      <dl>
        {order.said && !same ? <div><dt>What you said</dt><dd>{order.said}</dd></div> : null}
        <div className="decision-order-saved">
          <dt>{same ? "What you said, saved word for word" : pending ? "What will be saved as the order" : "The order on this card"}</dt>
          <dd>{order.saved}</dd>
        </div>
      </dl>
      {pending ? <p>To change the wording, press Say something else. Nothing is recorded, and a new card comes with the new wording.</p> : null}
    </div>
  );
}

function DecisionReason({ reason }: { reason: string }) {
  const heading = /(DISPATCHABLE NOW|BLOCKED ON YOUR RULING|NOT DELEGABLE \/ OUT OF SCOPE THIS RUN)\s*\((\d+)\)/gi;
  const matches = [...reason.matchAll(heading)];
  // No recognised structure to lift out, so it is shown as written: the author
  // put paragraphs in it, and collapsing them is what produced a block nobody
  // could read.
  if (!matches.length) return <div className="decision-reason"><LongText text={reason} label="the reason" /></div>;
  const preamble = reason.slice(0, matches[0].index).trim();
  return (
    <div className="decision-reason decision-reason-structured">
      {preamble ? <p>{preamble}</p> : null}
      <div className="decision-reason-sections">
        {matches.map((match, index) => {
          const start = (match.index ?? 0) + match[0].length;
          const end = matches[index + 1]?.index ?? reason.length;
          const items = reason.slice(start, end).trim().split(/\s+(?=\d+\.\s)/).map((item) => item.replace(/^\d+\.\s*/, "").trim()).filter(Boolean);
          return (
            <section key={`${match[1]}-${index}`} className={`decision-reason-section section-${index}`}>
              <header><strong>{queenSectionLabels[match[1].toLowerCase()] ?? humanize(match[1])}</strong><span>{match[2]}</span></header>
              <ol>{items.map((item, itemIndex) => <li key={`${itemIndex}-${item.slice(0, 28)}`}>{item}</li>)}</ol>
            </section>
          );
        })}
      </div>
    </div>
  );
}
