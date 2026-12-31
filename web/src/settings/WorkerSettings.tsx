import { useEffect, useRef, useState, type DragEvent, type FormEvent, type KeyboardEvent } from "react";

import type { ProviderCapabilities, ProviderKind, SystemAccess, Worker, WorkspaceChoice } from "../api";
import { fetchWorkspaces } from "../api";
import WorkspaceSearchSettings from "./WorkspaceSearchSettings";
import BeeMascot from "../brand/BeeMascot";
import { BEE_MARKS, BEE_MARK_LABELS, markFor, resolveMark } from "../brand/beeMarks";
import UnsavedChangesPrompt from "../shared/UnsavedChangesPrompt";
import { useReorderDrag } from "../shared/useReorderDrag";
import { workerAttention } from "../workers/workerAttention";
import { ExperimentalProviderControl, ExperimentalProviderOptions, isExperimentalProvider } from "./ExperimentalProviderControl";

type Props = {
  operatorToken?: string;
  workers: Worker[];
  workspaces: WorkspaceChoice[];
  busy: boolean;
  providers: ProviderCapabilities;
  providerCapabilitiesUnavailable?: boolean;
  onCreate: (name: string, workspace: string, provider: ProviderKind, allowOutsideRoots: boolean, acknowledgeExperimentalProvider?: boolean) => Promise<void>;
  onUpdate: (workerId: string, name: string, description: string, provider: ProviderKind, autostart: boolean, workspace?: string, allowOutsideRoots?: boolean, acknowledgeExperimentalProvider?: boolean, boardRead?: boolean, systemAccess?: SystemAccess, operatorWord?: boolean, noSharedWork?: boolean, otherMcp?: boolean) => Promise<void>;
  /** Applies a chosen bee on its own, without the rest of the edit form. */
  onChooseMark: (workerId: string, mark: string) => Promise<void>;
  onRemove: (workerId: string) => Promise<void>;
  onDraftDescription: (workerId: string) => Promise<string>;
  onImproveDescription?: (workerId: string) => Promise<string>;
  onReorder: (workerIds: string[]) => Promise<void>;
  /** Opens this worker's form, once, then says so. */
  editWorkerId?: string;
  onEditWorkerOpened?: () => void;
};

export default function WorkerSettings({ workers, workspaces: initialWorkspaces, operatorToken, busy, providers, providerCapabilitiesUnavailable = false, onCreate, onUpdate, onChooseMark, onRemove, onDraftDescription, onImproveDescription, onReorder, editWorkerId, onEditWorkerOpened }: Props) {
  const [workspaces, setWorkspaces] = useState(initialWorkspaces);
  useEffect(() => setWorkspaces(initialWorkspaces), [initialWorkspaces]);
  // THESE TWO FILTERS MUST AGREE WITH THE SERVER, which excludes a worker from
  // reordering with `role != 'queen' AND system_role IS NULL` — ANY system
  // role, not one named value. `roster` is both what is rendered as draggable
  // AND the exact set sent to the reorder endpoint, and that endpoint refuses
  // anything that is not a precise set match.
  //
  // Matching on `!== "scout"` therefore held only while `scout` was the only
  // system role. A second one would render as an ordinary draggable row, be
  // included in the payload, be excluded by the server, and every reorder would
  // fail with InvalidWorkerOrder — the 409 the operator hit on 2026-09-01 for a
  // different reason (connection-client workers), reproduced exactly.
  const managedWorkers = workers.filter((worker) => worker.role !== "queen" && Boolean(worker.system_role));
  const roster = workers.filter((worker) => worker.role !== "queen" && !worker.system_role);
  const available = workspaces.filter((workspace) => !workspace.configured_worker_id);
  const [name, setName] = useState("");
  const [workspace, setWorkspace] = useState("");
  const [provider, setProvider] = useState<ProviderKind>("claude_code");
  const [allowExperimental, setAllowExperimental] = useState(false);
  const [saveError, setSaveError] = useState("");
  const experimentalBlocked = isExperimentalProvider(provider) && (!allowExperimental || providers.experimental?.[provider] !== true || providerCapabilitiesUnavailable);
  const [workspaceOpen, setWorkspaceOpen] = useState(false);
  const [allowOutsideRoots, setAllowOutsideRoots] = useState(false);
  const [highlightedWorkspace, setHighlightedWorkspace] = useState(0);
  const [workerQuery, setWorkerQuery] = useState("");
  const normalizedWorkerQuery = workerQuery.trim().toLowerCase();
  const filteredRoster = normalizedWorkerQuery
    ? roster.filter((worker) => workerMatches(worker, normalizedWorkerQuery))
    : roster;
  const matchingManaged = managedWorkers.filter((worker) => !normalizedWorkerQuery || workerMatches(worker, normalizedWorkerQuery));
  const workerReorder = useReorderDrag(roster.map((worker) => worker.id), (workerIds) => void onReorder(workerIds));
  const matchingWorkspaces = workspaceMatches(available, workspace).slice(0, 8);
  const customWorkspace = Boolean(workspace.trim()) && !workspaces.some((choice) => normalizePath(choice.path) === normalizePath(workspace.trim()));

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!name.trim() || !workspace || (customWorkspace && !allowOutsideRoots) || experimentalBlocked) return;
    setSaveError("");
    try {
      if (isExperimentalProvider(provider)) await onCreate(name, workspace, provider, customWorkspace && allowOutsideRoots, true);
      else await onCreate(name, workspace, provider, customWorkspace && allowOutsideRoots);
    } catch (error) {
      setSaveError(error instanceof Error ? error.message : "The worker could not be saved. Your choices are unchanged.");
      return;
    }
    setName("");
    setWorkspace("");
    setAllowExperimental(false);
    setAllowOutsideRoots(false);
    setWorkspaceOpen(false);
  }

  function selectWorkspace(choice: WorkspaceChoice) {
    setWorkspace(choice.path);
    setAllowOutsideRoots(false);
    setWorkspaceOpen(false);
    setHighlightedWorkspace(0);
  }

  function workspaceKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setWorkspaceOpen(true);
      setHighlightedWorkspace((current) => Math.min(current + 1, Math.max(0, matchingWorkspaces.length - 1)));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setWorkspaceOpen(true);
      setHighlightedWorkspace((current) => Math.max(0, current - 1));
    } else if (event.key === "Enter" && workspaceOpen && matchingWorkspaces.length > 0) {
      event.preventDefault();
      selectWorkspace(matchingWorkspaces[highlightedWorkspace] ?? matchingWorkspaces[0]);
    } else if (event.key === "Escape") {
      setWorkspaceOpen(false);
    }
  }

  function move(index: number, offset: -1 | 1) {
    const target = index + offset;
    if (target < 0 || target >= roster.length) return;
    const ids = roster.map((worker) => worker.id);
    [ids[index], ids[target]] = [ids[target], ids[index]];
    void onReorder(ids);
  }

  function dropBefore(targetWorkerId: string, event: DragEvent) {
    event.preventDefault();
    workerReorder.dropBefore(targetWorkerId);
  }

  return (
    <section id="settings-crew" className="settings-card worker-settings" aria-labelledby="worker-settings-heading">
      <div><p className="eyebrow">Worker roster</p><h3 id="worker-settings-heading">Your familiar crew</h3></div>
      <p>Workers remember their repository and provider conversation across stops, updates, and reboots. Reorder them to match how you work.</p>
      <label className="worker-roster-search" htmlFor="worker-roster-search"><span>Find a worker</span><input id="worker-roster-search" type="search" aria-label="Find a worker" value={workerQuery} onChange={(event) => setWorkerQuery(event.target.value)} placeholder="Name, repository, provider, or description" /><small>{normalizedWorkerQuery ? `${filteredRoster.length + matchingManaged.length} matching` : `${roster.length + managedWorkers.length} repository workers`}{normalizedWorkerQuery ? " · clear the search to reorder" : ""}</small></label>
      <div className="configured-workers">
        {workers.find((worker) => worker.role === "queen") && (
          <div className="configured-worker queen-worker">
            <span className="worker-settings-bee"><BeeMascot expression="available" role="queen" /></span>
            <span><strong>Queen</strong><small>Pinned · always active</small></span>
          </div>
        )}
        {matchingManaged.map((managedWorker) => (
          <WorkerPreferenceRow
            key={managedWorker.id}
            open={managedWorker.id === editWorkerId}
            onOpened={onEditWorkerOpened}
            worker={managedWorker}
            workspaces={workspaces}
            busy={busy}
            first
            last
            managed
            orderingDisabled
            dragging={false}
            dropTarget={false}
            onMove={() => undefined}
            onUpdate={onUpdate}
            onChooseMark={onChooseMark}
            onRemove={onRemove}
            onDraftDescription={onDraftDescription}
            onImproveDescription={onImproveDescription}
            providers={providers}
            providerCapabilitiesUnavailable={providerCapabilitiesUnavailable}
            onDragStart={() => undefined}
            onDragEnd={() => undefined}
            onDragTarget={() => undefined}
            onDragLeave={() => undefined}
            onDrop={() => undefined}
          />
        ))}
        {filteredRoster.map((worker) => {
          const index = roster.findIndex((candidate) => candidate.id === worker.id);
          return (
          <WorkerPreferenceRow
            key={worker.id}
            open={worker.id === editWorkerId}
            onOpened={onEditWorkerOpened}
            worker={worker}
            workspaces={workspaces}
            busy={busy}
            first={index === 0}
            last={index === roster.length - 1}
            managed={false}
            orderingDisabled={Boolean(normalizedWorkerQuery)}
            dragging={workerReorder.draggedId === worker.id}
            dropTarget={workerReorder.dropTargetId === worker.id && workerReorder.draggedId !== worker.id}
            onMove={(offset) => move(index, offset)}
            onUpdate={onUpdate}
            onChooseMark={onChooseMark}
            onRemove={onRemove}
            onDraftDescription={onDraftDescription}
            onImproveDescription={onImproveDescription}
            providers={providers}
            providerCapabilitiesUnavailable={providerCapabilitiesUnavailable}
            onDragStart={() => workerReorder.start(worker.id)}
            onDragEnd={workerReorder.end}
            onDragTarget={() => workerReorder.target(worker.id)}
            onDragLeave={() => workerReorder.leave(worker.id)}
            onDrop={(event) => dropBefore(worker.id, event)}
          />
          );
        })}
        {roster.length === 0 && <p className="empty-worker-settings">No repository workers configured yet.</p>}
        {roster.length > 0 && filteredRoster.length === 0 && matchingManaged.length === 0 && <p className="empty-worker-settings">No workers match “{workerQuery.trim()}”.</p>}
      </div>
      {operatorToken && <WorkspaceSearchSettings operatorToken={operatorToken} onSaved={async () => setWorkspaces(await fetchWorkspaces(operatorToken))} />}
      <form className="configure-worker-form" onSubmit={(event) => void submit(event)}>
        <div className="worker-form-notice"><ExperimentalProviderControl enabled={allowExperimental} onChange={setAllowExperimental} /></div>
        {saveError && <p role="alert" className="field-error">{saveError}</p>}
        {providerCapabilitiesUnavailable && <div className="integration-state is-error" role="alert"><strong>Coding providers could not be checked</strong><span>Existing workers are unchanged. Refresh Swarm before adding a worker or changing her provider.</span></div>}
        <div className="field-stack">
          <label htmlFor="configured-worker-name">Worker name</label>
          <input id="configured-worker-name" value={name} onChange={(event) => setName(event.target.value)} placeholder="Daisy" maxLength={80} />
        </div>
        <div className="field-stack provider-field">
          <label htmlFor="configured-worker-provider">Coding provider</label>
          <select id="configured-worker-provider" value={provider} disabled={providerCapabilitiesUnavailable} onChange={(event) => setProvider(event.target.value as ProviderKind)}>
            <ExperimentalProviderOptions selected={provider} enabled={allowExperimental} providers={providers} />
            <option value="claude_code" disabled={!providers.claude_code}>Claude Code{providers.claude_code ? "" : " · unavailable"}</option>
            <option value="codex" disabled={!providers.codex}>Codex{providers.codex ? "" : " · waiting for maintenance"}</option>
          </select>
        </div>
        <div className="field-stack">
          <label htmlFor="configured-worker-repository">Repository</label>
          <div
            className="workspace-combobox"
            onBlur={(event) => {
              if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setWorkspaceOpen(false);
            }}
          >
            <input
              id="configured-worker-repository"
              role="combobox"
              aria-autocomplete="list"
              aria-controls="workspace-suggestions"
              aria-expanded={workspaceOpen}
              aria-activedescendant={workspaceOpen && matchingWorkspaces.length > 0 ? `workspace-option-${highlightedWorkspace}` : undefined}
              value={workspace}
              placeholder="Search by name or path"
              autoComplete="off"
              spellCheck={false}
              onFocus={() => setWorkspaceOpen(true)}
              onChange={(event) => {
                setWorkspace(event.target.value);
                setAllowOutsideRoots(false);
                setWorkspaceOpen(true);
                setHighlightedWorkspace(0);
              }}
              onKeyDown={workspaceKeyDown}
            />
            {workspaceOpen && (
              <div id="workspace-suggestions" className="workspace-suggestions" role="listbox" aria-label="Repository path suggestions">
                {matchingWorkspaces.map((choice, index) => (
                  <button
                    id={`workspace-option-${index}`}
                    key={choice.path}
                    type="button"
                    role="option"
                    aria-selected={index === highlightedWorkspace}
                    className={index === highlightedWorkspace ? "workspace-suggestion highlighted" : "workspace-suggestion"}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => selectWorkspace(choice)}
                  >
                    <span className="workspace-suggestion-copy"><strong>{choice.name}</strong><small>{choice.path}</small></span>
                    <small className="workspace-kind">{choice.kind === "repository" ? "Repository" : "Folder"}</small>
                  </button>
                ))}
                {matchingWorkspaces.length === 0 && <p>No matching repository. Enter an existing folder’s full path and review any folder warning below.</p>}
              </div>
            )}
          </div>
          <small>Choose a discovered folder or search by name. You can also enter a full path or ~/projects/repo on the machine running this Hive, not your browser’s computer.</small>
          {customWorkspace && <label className="outside-workspace-warning"><input type="checkbox" checked={allowOutsideRoots} onChange={(event) => setAllowOutsideRoots(event.target.checked)} /><span><strong>Use this path outside discovered project folders</strong><small>Only continue if you recognize and trust this folder. Swarm still requires an existing real directory and blocks files, symlinks, and filesystem roots.</small></span></label>}
        </div>
        <button disabled={busy || providerCapabilitiesUnavailable || experimentalBlocked || !name.trim() || !workspace || (customWorkspace && !allowOutsideRoots)}>Add sleeping worker</button>
      </form>
      <small className="privacy-note">New workers receive a private Queen-routing draft from local README and project metadata. Review or refresh it from Edit whenever the repository changes.</small>
      {available.length === 0 && <small className="privacy-note">{workspaces.length === 0
        ? "No repositories were discovered. Enter the full path to an existing project folder above."
        : "Every discovered repository already has a worker. To add a different repository, enter its full path above."}</small>}
    </section>
  );
}

type WorkerPreferenceRowProps = {
  /** Asked for from the header's menu: open the form and bring it into view. */
  open: boolean;
  onOpened?: () => void;
  worker: Worker;
  workspaces: WorkspaceChoice[];
  busy: boolean;
  first: boolean;
  last: boolean;
  managed: boolean;
  orderingDisabled: boolean;
  dragging: boolean;
  dropTarget: boolean;
  onMove: (offset: -1 | 1) => void;
  onUpdate: Props["onUpdate"];
  onChooseMark: Props["onChooseMark"];
  onRemove: Props["onRemove"];
  onDraftDescription: Props["onDraftDescription"];
  onImproveDescription: Props["onImproveDescription"];
  providers: ProviderCapabilities;
  providerCapabilitiesUnavailable: boolean;
  onDragStart: () => void;
  onDragEnd: () => void;
  onDragTarget: () => void;
  onDragLeave: () => void;
  onDrop: (event: DragEvent) => void;
};

/** The roster row Settings → Authority links to, so it can be shown and focused. */
export function workerRowId(workerId: string): string {
  return `worker-row-${workerId}`;
}

/** What a level is called where there is no room to explain it. */
const SYSTEM_ACCESS_CHIP: Record<SystemAccess, string | undefined> = {
  none: undefined,
  inspect: "can look at the machine",
  services: "can restart services",
  full: "runs any command",
};

/**
 * What this worker MAY DO, on the roster rather than inside its editor.
 *
 * ⚠️ PRIVILEGE YOU CANNOT SEE IS PRIVILEGE YOU CANNOT AUDIT. The editor gained
 * two capability controls and the roster gained nothing, so the only way to
 * learn which workers could read the whole board or run commands unasked was to
 * open each of thirty in turn. Scout held both and its row looked identical to
 * every other row.
 *
 * Renders NOTHING for a worker with no capability, which is almost all of them.
 * A badge on every row is a badge nobody reads; the point is that the few stand
 * out from the many.
 */
export function WorkerCapabilities({ worker }: { worker: Worker }) {
  const access = SYSTEM_ACCESS_CHIP[worker.system_access] ?? undefined;
  if (!worker.board_read && !worker.operator_word && !worker.no_shared_work && !worker.other_mcp && !access) return null;
  return (
    <span className="worker-capability-chips">
      {worker.board_read && <span className="worker-capability-chip">reads the whole board</span>}
      {worker.no_shared_work && <span className="worker-capability-chip worker-capability-chip-wide">kept out of shared work</span>}
      {worker.operator_word && <span className="worker-capability-chip worker-capability-chip-wide">speaks for you to Queen</span>}
      {worker.other_mcp && <span className="worker-capability-chip">loads other MCP servers</span>}
      {access && (
        <span className={`worker-capability-chip${worker.system_access === "full" ? " worker-capability-chip-wide" : ""}`}>
          {access}
        </span>
      )}
    </span>
  );
}

function WorkerPreferenceRow({ open, onOpened, worker, workspaces, busy, first, last, managed, orderingDisabled, dragging, dropTarget, onMove, onUpdate, onChooseMark, onRemove, onDraftDescription, onImproveDescription, providers, providerCapabilitiesUnavailable, onDragStart, onDragEnd, onDragTarget, onDragLeave, onDrop }: WorkerPreferenceRowProps) {
  const [editing, setEditing] = useState(false);
  useEffect(() => {
    if (!open) return;
    setEditing(true);
    const row = document.getElementById(workerRowId(worker.id));
    row?.scrollIntoView?.({ block: "start" });
    row?.focus({ preventScroll: true });
    onOpened?.();
  }, [open, onOpened, worker.id]);
  const editButton = useRef<HTMLButtonElement>(null);
  const returnToEdit = useRef(false);
  useEffect(() => {
    if (!editing && !busy && returnToEdit.current && editButton.current) {
      returnToEdit.current = false;
      editButton.current.focus();
    }
  }, [editing, busy]);
  const [name, setName] = useState(worker.name);
  const [description, setDescription] = useState(worker.description ?? "");
  const [provider, setProvider] = useState(worker.provider);
  const [allowExperimental, setAllowExperimental] = useState(false);
  const [saveError, setSaveError] = useState("");
  const newExperimentalBinding = provider !== worker.provider && isExperimentalProvider(provider);
  const experimentalBlocked = newExperimentalBinding && (!allowExperimental || !isExperimentalProvider(provider) || providers.experimental?.[provider] !== true || providerCapabilitiesUnavailable);
  const [autostart, setAutostart] = useState(worker.autostart);
  const [boardRead, setBoardRead] = useState(worker.board_read);
  const [systemAccess, setSystemAccess] = useState<SystemAccess>(worker.system_access ?? "none");
  // ⚠️ useState CAPTURES ITS VALUE AT MOUNT, and this row stays mounted while the
  // roster polls. So a level changed anywhere else — another tab, another
  // device, or an API that only began reporting the field after a reload — left
  // the form showing a stale value with nothing on screen disagreeing. Observed
  // once, and it is the worst possible shape for a PRIVILEGE control: the
  // operator read "Ask me every time" while the database said "services".
  //
  // Following the PROP RATHER THAN RESETTING ON OPEN is deliberate. A blanket
  // reset also discarded an unconfirmed provider choice, which this form keeps
  // on purpose until refreshed data confirms the binding.
  const lastKnownAccess = useRef(worker.system_access);
  useEffect(() => {
    if (worker.system_access !== lastKnownAccess.current) {
      lastKnownAccess.current = worker.system_access;
      setSystemAccess(worker.system_access ?? "none");
      setUnderstandsFullAccess(false);
    }
  }, [worker.system_access]);
  // Followed the same way: whose word counts as the operator's must not show an
  // old answer (ADR 0274).
  const savedWord = Boolean(worker.operator_word);
  const [operatorWord, setOperatorWord] = useState(savedWord);
  const lastKnownWord = useRef(savedWord);
  useEffect(() => {
    if (savedWord !== lastKnownWord.current) {
      lastKnownWord.current = savedWord;
      setOperatorWord(savedWord);
    }
  }, [savedWord]);
  // And again for the shared-work setting (ADR 0330).
  const savedSharing = Boolean(worker.no_shared_work);
  const [noSharedWork, setNoSharedWork] = useState(savedSharing);
  const lastKnownSharing = useRef(savedSharing);
  useEffect(() => {
    if (savedSharing !== lastKnownSharing.current) {
      lastKnownSharing.current = savedSharing;
      setNoSharedWork(savedSharing);
    }
  }, [savedSharing]);
  // And for loading other MCP servers (ADR 0355).
  const savedOtherMcp = Boolean(worker.other_mcp);
  const [otherMcp, setOtherMcp] = useState(savedOtherMcp);
  const lastKnownOtherMcp = useRef(savedOtherMcp);
  useEffect(() => {
    if (savedOtherMcp !== lastKnownOtherMcp.current) {
      lastKnownOtherMcp.current = savedOtherMcp;
      setOtherMcp(savedOtherMcp);
    }
  }, [savedOtherMcp]);
  // ⚠️ THE SECOND STEP FOR THE TOP LEVEL, and only when RAISING to it. A worker
  // already at Full does not re-confirm on every unrelated edit, or the
  // confirmation becomes something people click past without reading — which is
  // the failure mode a confirmation exists to prevent.
  const [understandsFullAccess, setUnderstandsFullAccess] = useState(false);
  const raisingToFull = systemAccess === "full" && worker.system_access !== "full";
  const [repository, setRepository] = useState(worker.workspace);
  const [allowOutsideRoots, setAllowOutsideRoots] = useState(false);
  const [confirmingRemoval, setConfirmingRemoval] = useState(false);
  const [draftingDescription, setDraftingDescription] = useState(false);
  const [draftError, setDraftError] = useState("");
  const [improvingDescription, setImprovingDescription] = useState(false);
  const [draftStatus, setDraftStatus] = useState("");
  const [draftSource, setDraftSource] = useState<"local" | "claude" | undefined>();
  const [confirmingCancel, setConfirmingCancel] = useState(false);
  const attention = workerAttention(worker);
  const descriptionChanged = description !== (worker.description ?? "");
  const moving = normalizePath(repository.trim()) !== normalizePath(worker.workspace);
  const customRepository = moving && Boolean(repository.trim()) && !workspaces.some((choice) => normalizePath(choice.path) === normalizePath(repository.trim()));
  const repositoryBlocked = moving && (!repository.trim() || (customRepository && !allowOutsideRoots));
  const dirty = name !== worker.name || descriptionChanged || provider !== worker.provider || autostart !== worker.autostart || boardRead !== worker.board_read || operatorWord !== savedWord || noSharedWork !== savedSharing || otherMcp !== savedOtherMcp || systemAccess !== worker.system_access || moving;

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!name.trim() || repositoryBlocked || experimentalBlocked) return;
    setSaveError("");
    // Each sent only when it changed: the word, then sharing, then other servers.
    const changed: [boolean?, boolean?, boolean?] = [
      operatorWord === savedWord ? undefined : operatorWord,
      noSharedWork === savedSharing ? undefined : noSharedWork,
      otherMcp === savedOtherMcp ? undefined : otherMcp,
    ];
    while (changed.length && changed.at(-1) === undefined) changed.pop();
    try {
      if (newExperimentalBinding) await onUpdate(worker.id, name, description, provider, autostart, moving ? repository.trim() : undefined, customRepository && allowOutsideRoots, true, boardRead, systemAccess, ...changed);
      else await onUpdate(worker.id, name, description, provider, autostart, moving ? repository.trim() : undefined, customRepository && allowOutsideRoots, false, boardRead, systemAccess, ...changed);
    } catch (error) {
      setSaveError(error instanceof Error ? error.message : "The worker could not be saved. Your choices are unchanged.");
      return;
    }
    setAllowExperimental(false);
    returnToEdit.current = true;
    setEditing(false);
  }

  function discardEdits() {
    setAllowExperimental(false);
    setSaveError("");
    setName(worker.name);
    setDescription(worker.description ?? "");
    setProvider(worker.provider);
    setAutostart(worker.autostart);
    setBoardRead(worker.board_read);
    setOperatorWord(savedWord);
    setNoSharedWork(savedSharing);
    setOtherMcp(savedOtherMcp);
    // Falling back to "none" rather than undefined: a select whose value matches
    // no option silently displays the FIRST one, which reads as a deliberate
    // setting of "ask me every time" when the truth is that the field is absent.
    setSystemAccess(worker.system_access ?? "none");
    setUnderstandsFullAccess(false);
    setRepository(worker.workspace);
    setAllowOutsideRoots(false);
    setConfirmingRemoval(false);
    setDraftError("");
    setDraftStatus("");
    setDraftSource(undefined);
    setConfirmingCancel(false);
    returnToEdit.current = true;
    setEditing(false);
  }

  function requestCancel() {
    if (dirty) return setConfirmingCancel(true);
    discardEdits();
  }

  async function remove() {
    await onRemove(worker.id);
  }

  async function draftDescription() {
    setDraftingDescription(true);
    setDraftError("");
    setDraftStatus("");
    try {
      setDescription(await onDraftDescription(worker.id));
      setDraftSource("local");
      setDraftStatus("Local draft ready");
    } catch (error) {
      setDraftError(error instanceof Error ? error.message : "Swarm could not draft from this repository. You can still enter the description yourself.");
    } finally {
      setDraftingDescription(false);
    }
  }

  async function improveDescription() {
    if (!onImproveDescription) return;
    setImprovingDescription(true);
    setDraftError("");
    setDraftStatus("");
    try {
      setDescription(await onImproveDescription(worker.id));
      setDraftSource("claude");
      setDraftStatus("Claude draft generated — save to apply it");
    } catch (error) {
      setDraftError(error instanceof Error ? error.message : "Claude could not improve this description. The current editable draft is unchanged.");
    } finally {
      setImprovingDescription(false);
    }
  }

  return (
    <div
      id={workerRowId(worker.id)}
      tabIndex={-1}
      className={`configured-worker${dragging ? " configured-worker-dragging" : ""}${dropTarget ? " drop-target-before" : ""}`}
      role="group"
      aria-label={`Worker ${worker.name}`}
      draggable={!managed && !orderingDisabled && !busy && !editing}
      onDragStart={(event) => { event.dataTransfer.effectAllowed = "move"; event.dataTransfer.setData("text/plain", worker.id); onDragStart(); }}
      onDragEnd={onDragEnd}
      onDragEnter={() => { if (!editing) onDragTarget(); }}
      onDragOver={(event) => { if (!editing) { event.preventDefault(); onDragTarget(); } }}
      onDragLeave={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) onDragLeave(); }}
      onDrop={onDrop}
    >
      {/* The editor has its own bees to choose from, so the row's is left out of it. */}
      {!editing && <span className="worker-settings-bee"><BeeMascot expression={attention.expression} mark={resolveMark(worker.id, worker.mark)} /></span>}
      {editing ? (
        <form className="worker-preference-form" aria-label={`Edit ${worker.name}`} onSubmit={(event) => void save(event)}>
          <div className="worker-field">
            <label htmlFor={`worker-name-${worker.id}`}>Worker name</label>
            <input id={`worker-name-${worker.id}`} value={name} disabled={managed} onChange={(event) => setName(event.target.value)} maxLength={80} autoFocus />
            {managed && <small>Scout is pinned after Queen and keeps ordinary worker authority for deliberate cross-repository work.</small>}
          </div>
          {/* SAVED ON CLICK, not with the form. Everything else here is a draft
              the operator reviews before saving — a name half-typed must not
              reach the roster. A bee is different: the only way to judge one is
              to see it worn, so choosing applies immediately and choosing
              another undoes it. There is nothing to discard. */}
          <fieldset className="worker-field">
            <legend>Bee</legend>
            <div className="worker-mark-choices" role="radiogroup" aria-label={`Bee for ${worker.name}`}>
              {BEE_MARKS.map((choice) => {
                const current = resolveMark(worker.id, worker.mark) === choice;
                return (
                  <button
                    key={choice}
                    type="button"
                    role="radio"
                    aria-checked={current}
                    aria-label={BEE_MARK_LABELS[choice] + (markFor(worker.id) === choice ? " (assigned)" : "")}
                    title={BEE_MARK_LABELS[choice]}
                    className={`worker-mark-choice${current ? " selected" : ""}`}
                    disabled={busy}
                    onClick={() => void onChooseMark(worker.id, choice)}
                  >
                    <BeeMascot expression="available" mark={choice} />
                  </button>
                );
              })}
            </div>
            <small>Assigned from this worker&rsquo;s id so every worker differs without anyone
              choosing. Pick another if you would rather. It is saved when you pick it.</small>
          </fieldset>
          <div className="worker-field">
            <label htmlFor={`worker-repository-${worker.id}`}>Repository</label>
            <input id={`worker-repository-${worker.id}`} value={repository} disabled={worker.running} spellCheck={false} onChange={(event) => setRepository(event.target.value)} placeholder="/home/you/projects/example" />
            <small>{worker.running ? "Put this worker to sleep before moving it to another repository." : moving ? "Moving a worker forgets its saved conversation — the provider keys history by project path, so the old thread belongs to the old repository." : "Where this worker runs. Change it if the repository moved."}</small>
            {customRepository && <label className="worker-check worker-check-warn"><input type="checkbox" checked={allowOutsideRoots} onChange={(event) => setAllowOutsideRoots(event.target.checked)} /><span><strong>Use this path outside discovered project folders</strong><small>Only continue if you recognize and trust this folder. Swarm still requires an existing real directory and blocks files, symlinks, and filesystem roots.</small></span></label>}
          </div>
          <div className="worker-field">
            <label htmlFor={`worker-description-${worker.id}`}>Queen routing description</label>
            <textarea className={draftSource ? "worker-description-generated" : undefined} id={`worker-description-${worker.id}`} value={description} onChange={(event) => { setDescription(event.target.value); setDraftSource(undefined); setDraftStatus(""); }} maxLength={2000} rows={4} placeholder="What this repository owns and when Queen should route work here" />
            <span className="worker-description-actions">
              <button type="button" className="secondary-button" disabled={busy || draftingDescription || improvingDescription} onClick={() => void draftDescription()}>{draftingDescription ? "Reading repository…" : description ? "Refresh local draft" : "Draft locally"}</button>
              {onImproveDescription && <button type="button" className="secondary-button" disabled={busy || draftingDescription || improvingDescription} onClick={() => void improveDescription()}>{improvingDescription ? "Claude is generating…" : draftSource === "claude" ? "Generate again with Claude" : "Generate with Claude"}</button>}
            </span>
            {improvingDescription && <div className="worker-description-progress" role="status" aria-live="polite"><span aria-hidden="true" /><p><strong>Claude is generating a routing draft</strong><small>This usually takes 10–30 seconds. Keep this worker editor open.</small></p></div>}
            {draftStatus && <div className={`worker-description-result ${draftSource === "claude" ? "claude-result" : ""}`} role="status" aria-live="polite"><strong>{draftStatus}</strong><span>Review the editable text, then choose <b>Save description to worker</b>. Queen cannot use this draft until it is saved.</span></div>}
            {draftError && <small className="field-error" role="alert">{draftError}</small>}
            <small>Claude receives only bounded README and manifest metadata in one tool-free turn (up to $0.10). Saving makes the description visible on this worker and available to Queen for routing.</small>
          </div>
          <div className="worker-field">
            <label htmlFor={`worker-provider-${worker.id}`}>Default coding provider</label>
            <select id={`worker-provider-${worker.id}`} value={provider} disabled={worker.running || providerCapabilitiesUnavailable} onChange={(event) => setProvider(event.target.value as ProviderKind)}>
              <ExperimentalProviderOptions selected={provider} current={worker.provider} enabled={allowExperimental} providers={providers} />
              <option value="claude_code" disabled={!providers.claude_code}>Claude Code{providers.claude_code ? "" : " · unavailable"}</option>
              <option value="codex" disabled={!providers.codex}>Codex{providers.codex ? "" : " · unavailable"}</option>
            </select>
            <small>{worker.running ? "Put this worker to sleep before changing provider." : providerCapabilitiesUnavailable ? "Provider availability could not be checked. Refresh Swarm before changing this setting." : "Used the next time this worker wakes. Existing history remains available."}</small>
            {!worker.running && <ExperimentalProviderControl enabled={allowExperimental} onChange={setAllowExperimental} />}
          </div>
          <label className="worker-check"><input type="checkbox" checked={autostart} onChange={(event) => setAutostart(event.target.checked)} /><strong>Keep this worker active automatically</strong></label>
          {!worker.ephemeral && <label className="worker-check"><input type="checkbox" checked={noSharedWork} onChange={(event) => setNoSharedWork(event.target.checked)} /><span><strong>Keep out of shared work</strong><small>Swarm stops handing it its repository&rsquo;s shared tasks and due checks, even while it rests with nothing to do. It still gets the work you give it yourself and finishes what it has started. For a worker you run on a costlier model for one pass.</small></span></label>}
          {/* ⚠️ THE CONTROLS THAT GRANT CAPABILITY, kept together and apart
              from the rest. Everything else in this form names or configures the
              worker; these decide what it may DO. Two of them were first dropped
              loose into the grid with no styles and rendered as a squashed
              column of run-together text. */}
          <fieldset className="worker-capability-group">
            <legend>What this worker may do</legend>
            <label className="worker-check"><input type="checkbox" checked={boardRead} onChange={(event) => setBoardRead(event.target.checked)} /><span><strong>Read the whole board</strong><small>It can see every task and its history, so you can ask it what is happening without spending a Queen turn. It still cannot move, assign or approve anything — what it may act on is its own assignment, exactly as before.</small></span></label>
            {!worker.ephemeral && <label className="worker-check"><input type="checkbox" checked={operatorWord} onChange={(event) => setOperatorWord(event.target.checked)} /><span><strong>Speak for me to Queen</strong><small>Queen does what it tells her as if you had said it: what goes first, who does what, and the go for merges, releases and production changes. When she doubts it, she does it and says so. She holds it and asks you only when it goes against an order or a decision you recorded.</small><small>It is faster, but something this worker misread could reach people before you see it. Your daily notice lists what she did on its word. Cards that ask for your press stay yours, and this worker still changes nothing on the board itself.</small></span></label>}
            {(provider === "claude_code" || otherMcp) && <label className="worker-check"><input type="checkbox" checked={otherMcp} onChange={(event) => setOtherMcp(event.target.checked)} /><span><strong>Load MCP servers besides Swarm&rsquo;s</strong><small>It also loads the servers you added with <code>claude mcp add</code>, in its repository&rsquo;s folder or for everything. Sign in to one with /mcp in its terminal. It can then use every tool that server has, as you.</small><small>{provider === "claude_code" ? "It loads them when it next starts, so restart it after you turn this on or add a server." : "Not in effect: only Claude workers use it."}</small></span></label>}
            <div className="worker-field">
              <label htmlFor={`worker-system-access-${worker.id}`}>Commands it may run without asking</label>
              <select id={`worker-system-access-${worker.id}`} value={systemAccess} onChange={(event) => { setSystemAccess(event.target.value as SystemAccess); setUnderstandsFullAccess(false); }}>
                <option value="none">Ask me every time</option>
                <option value="inspect">Look at the machine — disk, memory, processes, logs</option>
                <option value="services">Look, and restart Swarm&rsquo;s own services</option>
                <option value="full">Every command, including sudo</option>
              </select>
              <small>
                {systemAccess === "none" && "Today's behaviour: anything it has not been granted stops and asks you."}
                {systemAccess === "inspect" && "Read-only. It can investigate a full disk or a slow machine on its own, and cannot change anything. Nothing here uses sudo, so it can never stall on a password prompt."}
                {systemAccess === "services" && "Everything above, plus restarting swarm-api and swarm-terminal-host and reading their journals. Named units only — it cannot touch other services."}
                {systemAccess === "full" && "No command asks first, sudo included. File edits and other tools keep their normal rules. Bounded only by what your sudo rules already permit this account — if that is passwordless sudo, that is the whole machine."}
              </small>
              {/* ⚠️ SAID OUT LOUD BECAUSE REVOCATION IS THE SILENT HALF. The
                  settings file is read once, when the provider starts, so lowering
                  a level does nothing to a worker already running. A control that
                  implied otherwise would be worse than no control. */}
              <small>Takes effect the next time this worker starts. Until then, the left panel lists it as needing a restart.</small>
              {raisingToFull && (
                <label className="worker-check worker-check-danger">
                  <input type="checkbox" checked={understandsFullAccess} onChange={(event) => setUnderstandsFullAccess(event.target.checked)} />
                  <strong>I understand this worker will run any command unattended, without asking.</strong>
                </label>
              )}
            </div>
          </fieldset>
          {saveError && <p role="alert" className="field-error">{saveError}</p>}
          {confirmingCancel ? <UnsavedChangesPrompt label="Discard worker changes?" description="The worker name, repository, provider, activity preference, or routing description has not been saved." onDiscard={discardEdits} onKeep={() => setConfirmingCancel(false)} /> : <span className="worker-edit-actions"><button disabled={busy || !name.trim() || repositoryBlocked || experimentalBlocked || (raisingToFull && !understandsFullAccess)}>{moving ? "Move worker" : descriptionChanged ? "Save description to worker" : "Save worker"}</button><button type="button" className="secondary-button" disabled={busy} onClick={requestCancel}>Cancel</button></span>}
          {!managed && <div className="worker-remove-zone">
            {confirmingRemoval ? <><p><strong>Remove {worker.name} from this Hive?</strong><small>Repository files are untouched. Historical sessions remain, but this worker must be sleeping and have no open assigned tasks.</small></p><span><button type="button" className="danger-button" disabled={busy || worker.running} onClick={() => void remove()}>Confirm removal</button><button type="button" className="secondary-button" disabled={busy} onClick={() => setConfirmingRemoval(false)}>Keep worker</button></span></> : <button type="button" className="danger-link" disabled={busy || worker.running} onClick={() => setConfirmingRemoval(true)}>Remove worker</button>}
          </div>}
        </form>
      ) : (
        <>
          <div className="configured-worker-summary"><strong>{worker.name}</strong><small>{repositoryName(worker.workspace)} · {providerLabel(worker.provider)} · {attention.label}{worker.autostart ? " · always active" : ""}</small><WorkerCapabilities worker={worker} />{worker.description && <small className="worker-routing-summary">{worker.description}</small>}
            {worker.runtime_error && <details className="worker-runtime-explanation"><summary>Why this worker needs attention</summary><p>{worker.runtime_error}</p></details>}
          </div>
          <button ref={editButton} type="button" className="worker-edit-button secondary-button" disabled={busy} onClick={() => setEditing(true)}>Edit</button>
          {!managed && !orderingDisabled && <span className="worker-order-actions">
            <button type="button" className="secondary-button" aria-label={`Move ${worker.name} earlier`} disabled={busy || first} onClick={() => onMove(-1)}>↑</button>
            <button type="button" className="secondary-button" aria-label={`Move ${worker.name} later`} disabled={busy || last} onClick={() => onMove(1)}>↓</button>
          </span>}
        </>
      )}
    </div>
  );
}

function repositoryName(workspace: string): string {
  return workspace.split(/[\\/]/).filter(Boolean).at(-1) ?? workspace;
}

function providerLabel(provider: ProviderKind): string {
  switch (provider) {
    case "claude_code": return "Claude";
    case "codex": return "Codex";
    case "gemini": return "Gemini";
    case "grok": return "Grok";
    case "opencode": return "OpenCode";
    default: return "Unrecognized provider";
  }
}

function workerMatches(worker: Worker, query: string): boolean {
  return [worker.name, worker.workspace, worker.description ?? "", providerLabel(worker.provider)]
    .some((value) => value.toLowerCase().includes(query));
}

function workspaceMatches(choices: WorkspaceChoice[], query: string): WorkspaceChoice[] {
  const normalizedQuery = normalizePath(query.trim());
  if (!normalizedQuery) return choices;
  return choices
    .filter((choice) => normalizePath(choice.path).includes(normalizedQuery) || choice.name.toLowerCase().includes(normalizedQuery))
    .sort((left, right) => workspaceRank(left, normalizedQuery) - workspaceRank(right, normalizedQuery)
      || left.path.localeCompare(right.path));
}

function workspaceRank(choice: WorkspaceChoice, query: string): number {
  const path = normalizePath(choice.path);
  const name = choice.name.toLowerCase();
  if (path === query) return 0;
  if (name.startsWith(query)) return 1;
  if (path.startsWith(query)) return 2;
  return path.indexOf(query) + 3;
}

function normalizePath(path: string): string {
  return path.replaceAll("\\", "/").toLowerCase();
}
