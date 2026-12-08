import { useCallback, useMemo, useState, type ReactNode } from "react";
import SharedTaskGroups, { isClosedSharedTask } from "./SharedTaskGroups";
import SharedTaskWait from "./SharedTaskWait";
import SharedProfileHint from "./SharedProfileHint";

import {
  acceptApiaryClaimHandoff,
  cancelApiaryClaimHandoff,
  declineApiaryClaimHandoff,
  fetchApiaryClaimHandoffs,
  fetchApiaryHandoffTargets,
  fetchApiaryMembers,
  fetchApiarySharedWork,
  fetchApiaryTasks,
  fetchLocalApiaryTaskExecutions,
  fetchFederationCatalogReadiness,
  fetchMyFederationStewardship,
  fetchFederationSyncHealth,
  fetchFederationTaskSyncStatus,
  fetchFederationTaskOutbox,
  fetchFederationTaskOutboxStatus,
  fetchFederationStewardTaskOutbox,
  fetchFederationStewardAssists,
  offerApiaryClaimHandoff,
  queueFederationStewardAssist,
  respondFederationStewardAssist,
  type ApiaryMember,
  type ApiarySharedWorkClaim,
  type ApiaryTask,
  type FederationCatalogReadiness,
  type FederationClaimHandoff,
  type FederationHandoffTarget,
  type FederationStewardshipSnapshot,
  type FederationStewardTaskOutboxEntry,
  type FederationStewardAssistLocalState,
  type FederationSyncHealth,
  type FederationTaskSyncStatus,
  type FederationTaskOutboxEntry,
  type FederationTaskOutboxStatus,
  type HiveIdentity,
  type LocalApiaryTaskExecution,
  openApiaryWatch, endApiaryWatch, type ApiaryWatch,
  openApiaryTakeover, fetchTakeoverStatus, type TakeoverLease, fetchRequiredSettings, type MemberRequirementsView,
} from "../api";
import BeeMascot from "../brand/BeeMascot";
import { useVisiblePolling } from "../runtime/useVisiblePolling";
import WatchWindow from "./WatchWindow";
import TakeoverWindow from "./TakeoverWindow";
import MemberDirectoryStatus from "./MemberDirectoryStatus";
import MemberSetup from "./MemberSetup";
import { catalogReadinessLabel, federationSyncCopy, federationSyncFailure } from "./presentation";
import MemberRequirements from "./MemberRequirements";
import SharedCatalogStatus from "./SharedCatalogStatus";

type Props = {
  refreshKey?: string;
  identity: HiveIdentity;
  operatorToken: string;
  onManage: () => void;
  onReviewProfile?: () => void;
  onOpenTasks: () => void;
};
type MemberSnapshot = {
  members: ApiaryMember[];
  sharedWork: ApiarySharedWorkClaim[];
  tasks: ApiaryTask[];
  sync?: FederationSyncHealth;
  taskSync?: FederationTaskSyncStatus;
  catalog?: FederationCatalogReadiness;
  outbox: FederationTaskOutboxEntry[];
  outboxStatus?: FederationTaskOutboxStatus;
  stewardship?: FederationStewardshipSnapshot | null;
  takeovers: TakeoverLease[];
  stewardTasks: FederationStewardTaskOutboxEntry[];
  stewardAssists: FederationStewardAssistLocalState;
  handoffs: FederationClaimHandoff[];
  handoffTargets: FederationHandoffTarget[];
  executions: LocalApiaryTaskExecution[];
  /** What this Hive's Apiary requires of it (ADR 0113). */
  requirements: MemberRequirementsView;
};

const emptySnapshot: MemberSnapshot = { members: [], sharedWork: [], tasks: [], outbox: [], stewardTasks: [], stewardAssists: { incoming: [], outbox: [] }, handoffs: [], handoffTargets: [], executions: [], takeovers: [], requirements: { settings: [], shared_work_refusal: null } };
const snapshotKeys = ["members", "sharedWork", "tasks", "sync", "taskSync", "catalog", "outbox", "outboxStatus", "stewardship", "stewardTasks", "stewardAssists", "handoffs", "handoffTargets", "executions", "takeovers", "requirements"] as const;

export default function MemberControlRoom({ identity, operatorToken, onManage, onReviewProfile, onOpenTasks, refreshKey }: Props) {
  const context = identity.apiary_context;
  const [snapshot, setSnapshot] = useState<MemberSnapshot>(emptySnapshot);
  const [observed, setObserved] = useState<Set<keyof MemberSnapshot>>(() => new Set());
  const [failed, setFailed] = useState<Set<keyof MemberSnapshot>>(() => new Set());
  const [state, setState] = useState<"loading" | "ready" | "partial">("loading");
  const loadSnapshot = useCallback(async (signal: AbortSignal) => {
    setState("loading");
    const [members, sharedWork, tasks, sync, taskSync, catalog, outbox, outboxStatus, stewardship, stewardTasks, stewardAssists, handoffs, handoffTargets, executions, takeovers, requirements] = await Promise.allSettled([
      fetchApiaryMembers(operatorToken, signal),
      fetchApiarySharedWork(operatorToken, signal),
      fetchApiaryTasks(operatorToken, signal),
      fetchFederationSyncHealth(operatorToken, signal),
      fetchFederationTaskSyncStatus(operatorToken, signal),
      fetchFederationCatalogReadiness(operatorToken, signal),
      fetchFederationTaskOutbox(operatorToken, signal),
      fetchFederationTaskOutboxStatus(operatorToken, signal),
      fetchMyFederationStewardship(operatorToken, signal),
      fetchFederationStewardTaskOutbox(operatorToken, signal),
      fetchFederationStewardAssists(operatorToken, signal),
      fetchApiaryClaimHandoffs(operatorToken, signal),
      fetchApiaryHandoffTargets(operatorToken, signal),
      fetchLocalApiaryTaskExecutions(operatorToken, signal),
      fetchTakeoverStatus(operatorToken, signal),
      fetchRequiredSettings(operatorToken, signal),
    ]);
    if (signal.aborted) {
      if (signal.reason?.name === "TimeoutError") {
        setFailed(new Set(snapshotKeys));
        setState("partial");
      }
      return;
    }
    const results = [members, sharedWork, tasks, sync, taskSync, catalog, outbox, outboxStatus, stewardship, stewardTasks, stewardAssists, handoffs, handoffTargets, executions, takeovers, requirements];
    if (handoffs.status === "fulfilled" && Array.isArray(handoffs.value)) {
      setHandoffError(undefined);
      setHandoffOfferError(undefined);
    }
    setObserved((current) => new Set([...current, ...snapshotKeys.filter((_, index) => results[index].status === "fulfilled")]));
    setFailed(new Set(snapshotKeys.filter((_, index) => results[index].status === "rejected")));
    setSnapshot((current) => ({
      members: members.status === "fulfilled" ? members.value : current.members,
      sharedWork: sharedWork.status === "fulfilled" ? sharedWork.value : current.sharedWork,
      tasks: tasks.status === "fulfilled" ? tasks.value : current.tasks,
      sync: sync.status === "fulfilled" ? sync.value : current.sync,
      taskSync: taskSync.status === "fulfilled" ? taskSync.value : current.taskSync,
      catalog: catalog.status === "fulfilled" ? catalog.value : current.catalog,
      outbox: outbox.status === "fulfilled" ? outbox.value : current.outbox,
      outboxStatus: outboxStatus.status === "fulfilled" ? outboxStatus.value : current.outboxStatus,
      stewardship: stewardship.status === "fulfilled" ? stewardship.value : current.stewardship,
      takeovers: takeovers.status === "fulfilled" && Array.isArray(takeovers.value?.held_by_me) ? takeovers.value.held_by_me : current.takeovers,
      stewardTasks: stewardTasks.status === "fulfilled" ? stewardTasks.value : current.stewardTasks,
      stewardAssists: stewardAssists.status === "fulfilled" && stewardAssists.value ? stewardAssists.value : current.stewardAssists,
      handoffs: handoffs.status === "fulfilled" && Array.isArray(handoffs.value) ? handoffs.value : current.handoffs,
      handoffTargets: handoffTargets.status === "fulfilled" && Array.isArray(handoffTargets.value) ? handoffTargets.value : current.handoffTargets,
      executions: executions.status === "fulfilled" && Array.isArray(executions.value) ? executions.value : current.executions,
      requirements: requirements.status === "fulfilled" && Array.isArray(requirements.value?.settings) ? requirements.value : current.requirements,
    }));
    setState([members, sharedWork, tasks, sync, taskSync, catalog, outbox, outboxStatus, stewardship, stewardTasks, stewardAssists, handoffs, handoffTargets, executions, takeovers, requirements].some((result) => result.status === "rejected") ? "partial" : "ready");
  }, [operatorToken]);
  const refresh = useVisiblePolling(loadSnapshot, Boolean(operatorToken), null, 8_000, { refreshKey });
  const value = (key: keyof MemberSnapshot, content: string | number) => observed.has(key)
    ? failed.has(key) ? `${content} (last known)` : content
    : failed.has(key) ? "Unavailable" : "Loading…";
  const section = (key: keyof MemberSnapshot, label: string, content: ReactNode) => !observed.has(key)
    ? <p className="keeper-empty">{failed.has(key) ? `${label} unavailable.` : `Loading ${label.toLowerCase()}…`}</p>
    : <>{failed.has(key) ? <p className="keeper-empty" role="status">{label}: showing last-known information.</p> : null}{content}</>;

  const keeper = snapshot.members.find((member) => member.role === "keeper");
  const localClaims = useMemo(
    () => snapshot.sharedWork.filter((claim) => claim.home_hive_id === identity.hive.id),
    [identity.hive.id, snapshot.sharedWork],
  );
  const activeHandoffs = useMemo(() => snapshot.handoffs.filter((handoff) => handoff.state === "offered" || handoff.state === "accepted"), [snapshot.handoffs]);
  const incomingHandoffs = useMemo(() => activeHandoffs.filter((handoff) => handoff.target_hive_id === identity.hive.id), [activeHandoffs, identity.hive.id]);
  const outgoingHandoffs = useMemo(() => activeHandoffs.filter((handoff) => handoff.source_hive_id === identity.hive.id), [activeHandoffs, identity.hive.id]);
  const activeHandoffByClaim = useMemo(() => new Map(activeHandoffs.map((handoff) => [handoff.claim_id, handoff])), [activeHandoffs]);
  const hiveName = useMemo(() => new Map(snapshot.members.map((member) => [member.hive_id, member.hive_name])), [snapshot.members]);
  const readyProjects = snapshot.catalog?.projects.filter((project) => project.binding_id && project.access_verified && project.workflow_mapped).length ?? 0;
  const projectCount = snapshot.catalog?.projects.length ?? 0;
  const syncCondition = snapshot.sync?.condition ?? "idle";
  const [syncTitle, syncDetail] = federationSyncCopy[syncCondition];
  const syncFailure = failed.has("sync") ? undefined : federationSyncFailure(snapshot.sync, Math.floor(Date.now() / 1000));
  const [watching, setWatching] = useState<{ watch: ApiaryWatch; hiveName: string }>();
  const [watchError, setWatchError] = useState<string>();
  // ⚠️ A STEWARD'S TAKEOVER DOES NOT EXIST UNTIL KEEPER GRANTS IT. The request
  // is journalled here and travels on the next federation pass, so there is no
  // lease id to control until it comes back — the window opens when the lease
  // appears, not when the button is pressed. Saying "requested" meanwhile is
  // the honest state rather than a spinner pretending to be progress.
  const [takeoverRequested, setTakeoverRequested] = useState<string>();
  const [controlling, setControlling] = useState<{ leaseId: string; hiveName: string }>();

  const stewardship = snapshot.stewardship?.stewardship;
  const managedMembers = stewardship?.managed_hive_ids.map((hiveId) => snapshot.members.find((member) => member.hive_id === hiveId) ?? { hive_id: hiveId, hive_name: "Registered Hive" }) ?? [];
  const managedHives = managedMembers.map((member) => member.hive_name);
  const stewardObservations = snapshot.stewardship?.observations ?? [];
  const stewardAssists = {
    incoming: snapshot.stewardAssists?.incoming ?? [],
    sent: snapshot.stewardAssists?.sent ?? [],
    outbox: snapshot.stewardAssists?.outbox ?? [],
  };
  const sentAssists = stewardAssists.sent;
  const canAssist = stewardship?.capabilities.includes("assist") ?? false;
  // Checked rather than assumed, even though `normalize_stewardship_grant`
  // refuses a stewardship without Observe today — a rule enforced elsewhere is
  // not a rule this surface should depend on silently.
  const canObserve = stewardship?.capabilities.includes("observe") ?? false;
  const canTakeOver = stewardship?.capabilities.includes("takeover") ?? false;
  const [assistTarget, setAssistTarget] = useState("");
  const [assistMessage, setAssistMessage] = useState("");
  const [sendingAssist, setSendingAssist] = useState(false);
  const [actingAssist, setActingAssist] = useState<string>();
  const [assistError, setAssistError] = useState<string>();
  const [actingHandoff, setActingHandoff] = useState<string>();
  const [handoffError, setHandoffError] = useState<string>();
  const [handoffOfferError, setHandoffOfferError] = useState<string>();
  const transitionHandoff = useCallback(async (handoff: FederationClaimHandoff, action: "accept" | "decline" | "cancel") => {
    setActingHandoff(handoff.id);
    setHandoffError(undefined);
    try {
      if (action === "accept") await acceptApiaryClaimHandoff(operatorToken, handoff.id);
      else if (action === "decline") await declineApiaryClaimHandoff(operatorToken, handoff.id);
      else await cancelApiaryClaimHandoff(operatorToken, handoff.id);
      await refresh();
    } catch {
      setHandoffError("Swarm could not confirm the handoff response. It may have reached Keeper. Check handoff status before trying again.");
    } finally { setActingHandoff(undefined); }
  }, [operatorToken, refresh]);
  const requestStewardAssist = useCallback(async () => {
    if (!assistTarget || !assistMessage.trim()) return;
    setSendingAssist(true);
    setAssistError(undefined);
    try {
      await queueFederationStewardAssist(operatorToken, { target_hive_id: assistTarget, message: assistMessage.trim() });
      setAssistMessage("");
      await refresh();
    } catch (error) {
      setAssistError(error instanceof Error ? error.message : "Keeper did not accept this assistance request.");
    } finally {
      setSendingAssist(false);
    }
  }, [assistMessage, assistTarget, operatorToken, refresh]);
  const respondToAssist = useCallback(async (requestId: string, decision: "accepted" | "declined") => {
    setActingAssist(requestId);
    setAssistError(undefined);
    try {
      await respondFederationStewardAssist(operatorToken, requestId, decision);
      await refresh();
    } catch (error) {
      setAssistError(error instanceof Error ? error.message : "Keeper did not accept this response.");
    } finally {
      setActingAssist(undefined);
    }
  }, [operatorToken, refresh]);

  if (context?.mode !== "federated" || context.local_role !== "member") return null;

  return (
    <section className="keeper-control-room member-control-room" aria-labelledby="member-control-heading">
      <header className="keeper-hero">
        <div className="keeper-hero-mark"><BeeMascot role="worker" expression="focused" /></div>
        <div><p className="eyebrow">Member Hive</p><h3 id="member-control-heading">{context.apiary.name}</h3><p>Your Hive receives shared Swarm tasks from Keeper. Connect Jira only if you use it.</p></div>
        <span className="apiary-backend-badge">Swarm shared work</span>
        <button className="secondary-button" type="button" onClick={onManage}>Manage membership</button>
      </header>
      {state === "partial" ? <div className="keeper-load-state" role="alert"><span>Some Apiary status could not be refreshed. Local workers and owned work are unchanged.</span><button type="button" onClick={() => void refresh()}>Try again</button></div> : null}
      <SharedProfileHint name={identity.operator.display_name} onReview={onReviewProfile ?? onManage} />
      <dl className="keeper-summary member-summary" aria-label="Member Apiary summary">
        <div><dt>Keeper</dt><dd>{value("members", keeper?.hive_name ?? "Waiting")}</dd></div>
        <div><dt>Catalog</dt><dd>{value("catalog", catalogReadinessLabel(snapshot.catalog))}</dd></div>
        <div><dt>Projects ready</dt><dd>{value("catalog", projectCount ? `${readyProjects}/${projectCount}` : "0")}</dd></div>
        <div><dt>My Jira claims</dt><dd>{value("sharedWork", localClaims.length)}</dd></div>
        <div><dt>Open Keeper tasks</dt><dd>{value("tasks", snapshot.tasks.filter((task) => !isClosedSharedTask(task)).length)}</dd></div>
        <div><dt>Pending changes</dt><dd>{value("outboxStatus", snapshot.outboxStatus?.queued_count ?? 0)}</dd></div>
      </dl>
      <div className="keeper-dashboard-grid" aria-busy={state === "loading"}>
        <MemberSetup catalog={failed.has("catalog") ? undefined : snapshot.catalog} sync={failed.has("sync") ? undefined : snapshot.sync} unavailable={failed.has("catalog") || failed.has("sync")} onManage={onManage} onRefresh={() => void refresh()} />
        {stewardAssists.incoming.some((request) => request.state === "pending") ? <article className="keeper-panel steward-assist-inbox">
          <header><div><p className="eyebrow">Steward assistance</p><h4>A trusted Steward offered help</h4></div><small>Visible queue · never injected into a terminal</small></header>
          <ul aria-label="Pending Steward assistance requests">{stewardAssists.incoming.filter((request) => request.state === "pending").map((request) => <li key={request.id}>
            <span><strong>{hiveName.get(request.source_hive_id) ?? "Steward Hive"}</strong><small>{request.message}</small></span>
            <span className="member-handoff-actions"><button className="secondary-button" disabled={actingAssist === request.id} onClick={() => void respondToAssist(request.id, "declined")}>Decline</button><button className="primary-action" disabled={actingAssist === request.id} onClick={() => void respondToAssist(request.id, "accepted")}>{actingAssist === request.id ? "Saving…" : "Accept help"}</button></span>
          </li>)}</ul>
          {assistError ? <p className="member-command-attention" role="alert">{assistError}</p> : null}
        </article> : null}
        {(incomingHandoffs.length > 0 || outgoingHandoffs.length > 0 || failed.has("handoffs")) ? <article className="keeper-panel member-handoff-panel">
          <header><div><p className="eyebrow">Work handoffs</p><h4>{incomingHandoffs.length ? "Another Hive needs your help" : outgoingHandoffs.length ? "Waiting on another Hive" : "Handoff status unavailable"}</h4></div><small>Jira ownership changes only after acceptance</small></header>
          {section("handoffs", "Work handoffs", <ul className="member-handoff-list" aria-label="Active Jira work handoffs">
            {incomingHandoffs.map((handoff) => <li key={handoff.id}>
              <span><strong>{handoff.issue_key}</strong><small>From {hiveName.get(handoff.source_hive_id) ?? "another Hive"}{handoff.reason ? ` · ${handoff.reason}` : ""}</small></span>
              {handoff.state === "offered" ? <span className="member-handoff-actions"><button className="secondary-button" disabled={actingHandoff === handoff.id || state === "loading" || failed.has("handoffs") || Boolean(handoffError)} onClick={() => void transitionHandoff(handoff, "decline")}>Decline</button><button className="primary-action" disabled={actingHandoff === handoff.id || state === "loading" || failed.has("handoffs") || Boolean(handoffError)} onClick={() => void transitionHandoff(handoff, "accept")}>{actingHandoff === handoff.id ? "Accepting…" : "Accept work"}</button></span> : <span className="member-handoff-progress"><strong>Accepted</strong><small>Assigning to you in Jira, then adding it to this Hive</small></span>}
            </li>)}
            {outgoingHandoffs.map((handoff) => <li key={handoff.id}>
              <span><strong>{handoff.issue_key}</strong><small>Offered to {hiveName.get(handoff.target_hive_id) ?? "another Hive"}{handoff.reason ? ` · ${handoff.reason}` : ""}</small></span>
              {handoff.state === "offered" ? <button className="secondary-button" disabled={actingHandoff === handoff.id || state === "loading" || failed.has("handoffs") || Boolean(handoffError)} onClick={() => void transitionHandoff(handoff, "cancel")}>Cancel offer</button> : <span className="member-handoff-progress"><strong>Accepted</strong><small>You remain responsible until Jira confirms the transfer</small></span>}
            </li>)}
          </ul>)}
          {handoffError ? <p className="member-command-attention" role="alert">{handoffError}</p> : null}
          <button className="secondary-button" type="button" disabled={state === "loading" || Boolean(actingHandoff)} onClick={() => void refresh()}>Check handoff status</button>
        </article> : null}
        {stewardship ? <article className="keeper-panel member-stewardship-panel">
          <header><div><p className="eyebrow">My Stewardship</p><h4>Trusted support for {managedHives.length} Hive{managedHives.length === 1 ? "" : "s"}</h4></div><span className="keeper-role-badge steward">Steward</span></header>
          <p className="member-sync-copy">Keeper has synchronized this authority to your Hive. Every action is checked again by Keeper before it changes shared work.</p>
          <dl className="member-detail-list">
            <div><dt>Hives in scope</dt><dd>{managedHives.join(", ")}</dd></div>
            <div><dt>Capabilities</dt><dd>{stewardship.capabilities.map(stewardCapabilityLabel).join(", ")}</dd></div>
          </dl>
          {/*
            ⚠️ THE PULSE IS NO LONGER THE LIMIT OF WHAT OBSERVE PERMITS. ADR
            0107 widened it: a Steward sees a Hive in scope exactly as Keeper
            would. The counts remain because a cheap scannable summary is still
            worth having — they are just not the ceiling any more, and the copy
            beside them used to say they were.
          */}
          {canObserve ? <section className="steward-windows" aria-labelledby="steward-windows-heading">
            <header><div><p className="eyebrow">Watch</p><h5 id="steward-windows-heading">Live windows</h5></div><small>Each Hive is shown who is watching, for as long as it lasts</small></header>
            <ul aria-label="Hives you can watch">{managedMembers.map((member) => <li key={member.hive_id}>
              <strong>{member.hive_name}</strong>
              <button type="button" className="secondary-button" onClick={async () => {
                setWatchError(undefined);
                try {
                  const watch = await openApiaryWatch(operatorToken, member.hive_id);
                  setWatching({ watch, hiveName: member.hive_name });
                } catch {
                  // Keeper decides, so a refusal here is Keeper's answer — most
                  // likely a stewardship that no longer covers this Hive.
                  setWatchError(`Keeper did not grant a window into ${member.hive_name}.`);
                }
              }}>Watch</button>
              {canTakeOver ? <button type="button" className="secondary-button" onClick={async () => {
                const reason = window.prompt(`Why are you taking over ${member.hive_name}?`)?.trim();
                if (!reason) return;
                setWatchError(undefined);
                try {
                  await openApiaryTakeover(operatorToken, member.hive_id, reason);
                  setTakeoverRequested(member.hive_name);
                } catch {
                  setWatchError(`Keeper did not grant a takeover of ${member.hive_name}.`);
                }
              }}>Take over</button> : null}
            </li>)}</ul>
            {takeoverRequested && !controlling
              ? <p className="keeper-empty" role="status">Takeover of {takeoverRequested} requested. It opens here once Keeper grants it and that Hive accepts.</p>
              : null}
            {(() => {
              const granted = (Array.isArray(snapshot.takeovers) ? snapshot.takeovers : []).find((lease) => lease.state === "active");
              if (!granted) return null;
              if (!controlling || controlling.leaseId !== granted.id) {
                const name = managedMembers.find((candidate) => candidate.hive_id === granted.target_hive_id)?.hive_name ?? "Managed Hive";
                // Opening on arrival rather than on the click is the whole point
                // of the wait above.
                setControlling({ leaseId: granted.id, hiveName: name });
              }
              return null;
            })()}
            {controlling ? <TakeoverWindow
              leaseId={controlling.leaseId}
              operatorToken={operatorToken}
              hiveName={controlling.hiveName}
              onClose={() => { setControlling(undefined); setTakeoverRequested(undefined); }}
            /> : null}
            {watchError ? <p className="keeper-empty" role="alert">{watchError}</p> : null}
            {watching ? <WatchWindow
              watchId={watching.watch.id}
              operatorToken={operatorToken}
              hiveName={watching.hiveName}
              onClose={() => {
                void endApiaryWatch(operatorToken, watching.watch.id).catch(() => undefined);
                setWatching(undefined);
              }}
            /> : null}
          </section> : null}
          {stewardObservations.length ? <section className="steward-observations" aria-labelledby="steward-observations-heading">
            <header><div><p className="eyebrow">Observe</p><h5 id="steward-observations-heading">Shared-work pulse</h5></div><small>A scannable summary · open a live window on any Hive in scope</small></header>
            <ul aria-label="Managed Hive shared-work status">{stewardObservations.map((observation) => {
              const member = managedMembers.find((candidate) => candidate.hive_id === observation.hive_id);
              return <li key={observation.hive_id}>
                <span className="steward-observation-title"><strong>{member?.hive_name ?? "Managed Hive"}</strong><small>Last shared change {formatTimestamp(observation.last_shared_activity_at)}</small></span>
                <dl>
                  <div><dt>Ready</dt><dd>{observation.ready_swarm_task_count}</dd></div>
                  <div><dt>Active</dt><dd>{observation.active_swarm_task_count}</dd></div>
                  <div><dt>Blocked</dt><dd>{observation.blocked_swarm_task_count}</dd></div>
                  <div><dt>Scheduled</dt><dd>{observation.scheduled_swarm_task_count ?? 0}</dd></div>
                  <div><dt>Waiting on others</dt><dd>{observation.waiting_on_others_swarm_task_count ?? 0}</dd></div>
                  <div><dt>Review</dt><dd>{observation.review_swarm_task_count}</dd></div>
                  <div><dt>Jira owned</dt><dd>{observation.active_jira_claim_count}</dd></div>
                </dl>
              </li>;
            })}</ul>
          </section> : null}
          {canAssist ? <form className="steward-assist-form" onSubmit={(event) => { event.preventDefault(); void requestStewardAssist(); }}>
            <div className="steward-task-form-heading"><div><p className="eyebrow">Assist</p><h5>Offer help without interrupting anyone</h5></div><small>The target operator accepts or declines from her own Hive.</small></div>
            <label>Hive<select aria-label="Assistance target Hive" required value={assistTarget} onChange={(event) => setAssistTarget(event.target.value)}><option value="">Choose a managed Hive</option>{managedMembers.map((member) => <option key={member.hive_id} value={member.hive_id}>{member.hive_name}</option>)}</select></label>
            <label className="steward-assist-message">How can you help?<textarea aria-label="Steward assistance message" required maxLength={2000} value={assistMessage} onChange={(event) => setAssistMessage(event.target.value)} placeholder="A short, useful offer the operator can review when ready" /></label>
            <button className="primary-action" disabled={sendingAssist || !assistTarget || !assistMessage.trim()} type="submit">{sendingAssist ? "Sending…" : "Offer help through Keeper"}</button>
            {assistError ? <p className="member-command-attention" role="alert">{assistError}</p> : null}
          </form> : null}
          {sentAssists.length ? <ul className="steward-task-outbox" aria-label="Sent Steward assistance">{sentAssists.slice(0, 5).map((request) => <li key={request.id}><span><strong>{request.message}</strong><small>{managedMembers.find((member) => member.hive_id === request.target_hive_id)?.hive_name ?? "Managed Hive"}</small></span><span className={`keeper-role-badge ${request.state === "declined" ? "keeper" : "member"}`}>{request.state === "pending" ? "Waiting for operator" : request.state === "accepted" ? "Help accepted" : "Help declined"}</span></li>)}</ul> : null}
          {stewardship.capabilities.includes("assign") ? <div className="apiary-work-boundary">
            <span><strong>Route shared work from Tasks</strong><small>Your Steward scope appears there without exposing another Hive's private workers or repositories.</small></span>
            <button className="secondary-button" type="button" onClick={onOpenTasks}>Open Tasks</button>
          </div> : null}
          {snapshot.stewardTasks.some((entry) => entry.state !== "applied") ? <ul className="steward-task-outbox" aria-label="Steward task delivery status">{snapshot.stewardTasks.filter((entry) => entry.state !== "applied").map((entry) => <li key={entry.command.id}><span><strong>{entry.command.title}</strong><small>{managedMembers.find((member) => member.hive_id === entry.command.target_hive_id)?.hive_name ?? "Managed Hive"}</small></span><span className={`keeper-role-badge ${entry.state === "rejected" ? "keeper" : "member"}`}>{entry.state === "queued" ? "Sending to Keeper" : "Keeper declined"}</span></li>)}</ul> : null}
          {stewardAssists.outbox.some((entry) => entry.state !== "applied" && entry.command.action.kind === "request") ? <ul className="steward-task-outbox" aria-label="Steward assistance delivery status">{stewardAssists.outbox.map((entry) => {
            const action = entry.command.action;
            if (entry.state === "applied" || action.kind !== "request") return null;
            return <li key={entry.command.id}><span><strong>{action.message}</strong><small>{managedMembers.find((member) => member.hive_id === action.target_hive_id)?.hive_name ?? "Managed Hive"}</small></span><span className={`keeper-role-badge ${entry.state === "rejected" ? "keeper" : "member"}`}>{entry.state === "queued" ? "Sending to Keeper" : "Keeper declined"}</span></li>;
          })}</ul> : null}
        </article> : null}
        <article className="keeper-panel member-coordination-panel">
          <header><div><p className="eyebrow">Coordination</p><h4>Your place in the Apiary</h4></div><small>One operator, one independent Hive</small></header>
          <dl className="member-detail-list">
            <div><dt>This Hive</dt><dd>{identity.hive.name}</dd></div>
            <div><dt>Operator</dt><dd>{identity.operator.display_name}</dd></div>
            <div><dt>Keeper Hive</dt><dd>{value("members", keeper?.hive_name ?? "Waiting for roster")}</dd></div>
            <div><dt>Keeper</dt><dd>{value("members", keeper?.operator_display_name ?? "Waiting for roster")}</dd></div>
          </dl>
        </article>
        <article className="keeper-panel member-roster-panel">
          <header><div><p className="eyebrow">People and Hives</p><h4>Hives in this Apiary</h4></div><small>Shared identity and role · not live presence</small></header>
          {section("members", "Hive roster", <>
          <MemberDirectoryStatus operatorToken={operatorToken} members={snapshot.members} onRefresh={() => void refresh()} />
          {snapshot.members.length ? <ul className="member-project-list" aria-label="Apiary Hive roster">{snapshot.members.map((member) => <li key={member.hive_id}>
            <span><strong>{member.hive_name}</strong><small>{member.operator_display_name}{member.operator_email ? ` · ${member.operator_email}` : ""}</small></span>
            <span className={`keeper-role-badge ${member.role}`}>{member.role === "keeper" ? "Keeper" : member.hive_id === identity.hive.id ? "This Hive" : "Member"}</span>
          </li>)}</ul> : <p className="keeper-empty">The Apiary roster has not arrived yet.</p>}
          </>)}
        </article>
        <MemberRequirements requirements={snapshot.requirements} />
        <article className="keeper-panel member-sync-panel">
          <header><div><p className="eyebrow">Synchronization</p><h4>{failed.has("sync") ? "Synchronization status unavailable" : observed.has("sync") ? syncTitle : "Checking synchronization"}</h4></div>{observed.has("sync") && !failed.has("sync") ? <span className={`apiary-sync-indicator apiary-sync-${syncCondition}`} aria-hidden="true" /> : null}</header>
          <p className="member-sync-copy">{failed.has("sync") ? "The latest status could not be read. Retained values below are marked last known." : observed.has("sync") ? syncDetail : "Waiting for this Hive's synchronization status."}</p>
          {syncFailure ? <p className="member-sync-failure">{syncFailure}</p> : null}
          <dl className="member-detail-list compact">
            <div><dt>Retries</dt><dd>{value("sync", snapshot.sync?.consecutive_failures ?? 0)}</dd></div>
            <div><dt>Last success</dt><dd>{value("sync", formatTimestamp(snapshot.sync?.last_success_at))}</dd></div>
            <div><dt>Keeper task cursor</dt><dd>{value("taskSync", snapshot.taskSync?.cursor ?? 0)}</dd></div>
            <div><dt>Tasks applied</dt><dd>{value("taskSync", snapshot.taskSync?.task_count ?? 0)}</dd></div>
          </dl>
          {section("catalog", "Shared catalog", <SharedCatalogStatus catalog={snapshot.catalog} />)}
          {/* Always on, by operator decision (ADR 0112), so it is said rather than switchable. */}
          <p className="member-sync-copy member-log-notice">This Hive shares its log with the Keeper: Swarm&apos;s own warnings, errors and Apiary connection events, never terminal output or anything typed.</p>
        </article>
        <article className="keeper-panel member-task-panel">
          <header><div><p className="eyebrow">Shared work pulse</p><h4>Swarm tasks polled from Keeper</h4></div><button className="secondary-button" type="button" onClick={onOpenTasks}>Manage in Tasks</button></header>
          {(snapshot.outboxStatus?.conflict_count ?? 0) + (snapshot.outboxStatus?.rejected_count ?? 0) > 0 ? <p className="member-command-attention" role="status">{(snapshot.outboxStatus?.conflict_count ?? 0) + (snapshot.outboxStatus?.rejected_count ?? 0)} change{(snapshot.outboxStatus?.conflict_count ?? 0) + (snapshot.outboxStatus?.rejected_count ?? 0) === 1 ? "" : "s"} need review after Keeper reconciliation.</p> : null}
          {section("tasks", "Swarm tasks", <SharedTaskGroups tasks={snapshot.tasks} emptyMessage="No open Swarm-generated Apiary tasks are waiting." renderTasks={(tasks) => <ul className="keeper-work-list member-task-list" aria-label="Member Keeper tasks">{tasks.map((task) => {
            const mine = task.home_hive_id === identity.hive.id;
            return <li key={task.id}>
              <span><strong>{task.title}</strong><small>{task.state} · {task.priority} · revision {task.revision}</small><SharedTaskWait task={task} localHiveId={identity.hive.id} hiveName={(hiveId) => snapshot.members.find((member) => member.hive_id === hiveId)?.hive_name} /></span>
              <span className="member-task-owner">
                <strong>{mine ? "This Hive" : task.home_hive_id ? "Another Hive" : "Unassigned"}</strong>
                <small>{mine ? "Worker assignment stays private to this Hive" : "View only from Apiary"}</small>
              </span>
            </li>;
          })}</ul>} />)}
        </article>
        <article className="keeper-panel">
          <header><div><p className="eyebrow">Shared catalog</p><h4>Projects available to this Hive</h4></div><small>Access is verified with your Jira identity</small></header>
          {section("catalog", "Jira projects", snapshot.catalog?.projects.length ? <ul className="member-project-list" aria-label="Member promoted Jira projects">{snapshot.catalog.projects.map(({ project, binding_id, access_verified, workflow_mapped }) => {
            const ready = Boolean(binding_id && access_verified && workflow_mapped);
            return <li key={project.project_id}><span><strong>{project.project_key}</strong><small>{project.project_name}</small></span><span className={`keeper-role-badge ${ready ? "member" : "keeper"}`}>{ready ? "Ready" : "Needs setup"}</span></li>;
          })}</ul> : <p className="keeper-empty">No promoted projects are available to this Hive yet.</p>)}
        </article>
        <article className="keeper-panel">
          <header><div><p className="eyebrow">Optional Jira work</p><h4>Jira work owned by this Hive</h4></div><small>Reservations and confirmed homes only</small></header>
          {section("sharedWork", "Jira claims", <>
          {localClaims.length ? <ul className="keeper-work-list member-claim-list" aria-label="Member shared work ownership">{localClaims.map((claim) => <li key={claim.id}><span><strong>{claim.issue_key}</strong><small>{claim.project_name}</small></span><span><strong>{claim.state === "confirmed" ? "Owned" : "Reserved"}</strong><small>{claim.home_operator_display_name}</small></span>{claim.state === "confirmed" ? <ClaimHandoffControl claim={claim} existing={activeHandoffByClaim.get(claim.id)} targets={snapshot.handoffTargets} unavailable={state === "loading" || !observed.has("handoffs") || failed.has("handoffs") || !observed.has("handoffTargets") || failed.has("handoffTargets") || failed.has("sharedWork") || Boolean(handoffOfferError)} busy={Boolean(actingHandoff)} onOffer={async (target, reason) => { setActingHandoff(claim.id); setHandoffOfferError(undefined); try { await offerApiaryClaimHandoff(operatorToken, claim.id, target, reason); await refresh(); } catch { setHandoffOfferError("Swarm could not confirm the offer. It may have reached Keeper. Check offer status before sending again; your draft is kept."); } finally { setActingHandoff(undefined); } }} /> : null}</li>)}</ul> : <p className="keeper-empty">No Jira issues are reserved or owned by this Hive.</p>}
          </>)}
          {handoffOfferError ? <p className="member-command-attention" role="alert">{handoffOfferError}</p> : null}
          {localClaims.some((claim) => claim.state === "confirmed") ? <button className="secondary-button" type="button" disabled={state === "loading" || Boolean(actingHandoff)} onClick={() => void refresh()}>Check offer status</button> : null}
        </article>
      </div>
    </section>
  );
}

function ClaimHandoffControl({ claim, existing, targets, unavailable, busy, onOffer }: { claim: ApiarySharedWorkClaim; existing?: FederationClaimHandoff; targets: FederationHandoffTarget[]; unavailable: boolean; busy: boolean; onOffer: (target: string, reason: string) => Promise<void> }) {
  const [open, setOpen] = useState(false);
  const [target, setTarget] = useState("");
  const [reason, setReason] = useState("");
  if (existing) return <span className="member-claim-handoff-state">Handoff {existing.state}{unavailable ? " (last known)" : ""}</span>;
  const notice = unavailable ? "Check offer status before handing off work." : !targets.length ? "No receiving Hives are available." : null;
  if (!open) return <>{notice ? <small role="status">{notice}</small> : <button className="secondary-button" type="button" disabled={busy} onClick={() => setOpen(true)}>Offer to another Hive</button>}</>;
  const canSend = !unavailable && !busy && targets.some((candidate) => candidate.node_id === target);
  return <form className="member-claim-handoff-form" onSubmit={(event) => { event.preventDefault(); if (canSend) void onOffer(target, reason); }}>
    {notice ? <p role="status">{notice}</p> : null}
    <label><span>Receiving Hive</span><select required value={target} onChange={(event) => setTarget(event.target.value)}><option value="">Choose a Hive</option>{targets.map((candidate) => <option key={candidate.node_id} value={candidate.node_id}>{candidate.hive_name} · {candidate.operator_display_name}</option>)}</select></label>
    <label><span>Why hand this off? <small>optional</small></span><input value={reason} maxLength={500} placeholder={`Context for ${claim.issue_key}`} onChange={(event) => setReason(event.target.value)} /></label>
    <span className="member-handoff-actions"><button className="secondary-button" type="button" disabled={busy} onClick={() => setOpen(false)}>Keep here</button><button className="primary-action" type="submit" disabled={!canSend}>{busy ? "Offering…" : "Send offer"}</button></span>
  </form>;
}

function formatTimestamp(timestamp: number | null | undefined) {
  if (!timestamp) return "Not yet";
  return new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" }).format(new Date(timestamp * 1000));
}

function stewardCapabilityLabel(capability: string) {
  return ({ observe: "Observe", assign: "Assign", assist: "Assist", takeover: "Take over", manage_projects: "Manage projects", manage_members: "Manage members" } as Record<string, string>)[capability] ?? capability;
}
