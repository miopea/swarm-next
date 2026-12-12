import { useEffect, useId, useRef, useState, type FormEvent } from "react";

import { fetchTaskMoves, RuntimeRequestError, type Task, type TaskMoves, type TaskState } from "../api";
import { stateLabels } from "./TaskMetadata";

/** What the operator is changing: a move to another state, or the wait in place. */
type Change = TaskState | "wait";
/** The waits the operator can name: a date, someone off the board, or Queen. */
type WaitKind = "date" | "outside" | "queen";

/**
 * Changes a task's state, or what a Blocked task waits on, from the task
 * itself (ADR 0239).
 *
 * The moves come from the server's lifecycle, so this offers exactly what the
 * store accepts. They are read when the operator asks to change something, not
 * when the dialog opens: most opens are to read or edit the brief.
 *
 * The dialog owns `open`. While it is open the brief and its Save button step
 * aside, so a change chosen here cannot be mistaken as saved by that button.
 */
export default function TaskStatusEditor({ task, operatorToken, busy, open, onOpen, onClose, onMove, onChangeWait }: {
  task: Task;
  operatorToken: string;
  busy: boolean;
  open: boolean;
  onOpen: () => void;
  onClose: () => void;
  onMove: (state: TaskState, note: string) => Promise<void>;
  onChangeWait: (note: string) => Promise<void>;
}) {
  const id = useId();
  const changeSelect = useRef<HTMLSelectElement>(null);
  const changeButton = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(open);
  const [table, setTable] = useState<TaskMoves>();
  const [loadFailed, setLoadFailed] = useState(false);
  const [change, setChange] = useState<Change | "">("");
  const [waitKind, setWaitKind] = useState<WaitKind>("date");
  const [at, setAt] = useState("");
  const [party, setParty] = useState("");
  const [needs, setNeeds] = useState("");
  const [note, setNote] = useState("");
  const [failure, setFailure] = useState<string>();
  const datedWait = task.state === "blocked" && task.wait?.kind === "date";
  const savedDate = datedWait ? currentWait(task).at : "";
  const [date, setDate] = useState<string>();
  const [dateFailure, setDateFailure] = useState<string>();
  const dateShown = date ?? savedDate;

  /**
   * A Scheduled task's date, changed in one step (ADR 0239 amendment). It is
   * the same wait change the form sends, so the store checks it the same way.
   */
  async function changeDate(event: FormEvent) {
    event.preventDefault();
    if (dateShown === "" || dateShown === savedDate) return;
    setDateFailure(undefined);
    try {
      await onChangeWait(`Blocked until: ${rfc3339(dateShown)}`);
      setDate(undefined);
    } catch (error) {
      setDateFailure(reasonOf(error));
    }
  }

  async function start() {
    const wait = currentWait(task);
    setWaitKind(wait.kind);
    setAt(wait.at);
    setParty(wait.party);
    setNeeds(wait.needs);
    setNote("");
    setChange("");
    setFailure(undefined);
    setLoadFailed(false);
    onOpen();
    if (table) return;
    try {
      setTable(await fetchTaskMoves(operatorToken));
    } catch {
      setLoadFailed(true);
    }
  }

  // Focus follows the form: into its first field when it opens, and back to
  // the button that opened it when it closes.
  useEffect(() => {
    if (open && table) changeSelect.current?.focus();
    if (!open && wasOpen.current) changeButton.current?.focus();
    wasOpen.current = open;
  }, [open, table]);

  function cancel() {
    onClose();
    setChange("");
    setFailure(undefined);
  }

  const moves = table?.moves[task.state] ?? [];
  const namesWait = change === "blocked" || change === "wait";
  const setsAside = task.state === "active" && change === "ready";
  const ready = change !== ""
    && (change !== "completed" || note.trim() !== "")
    && (!namesWait || (waitKind === "date" && at !== "")
      || (waitKind === "outside" && party.trim() !== "" && needs.trim() !== "" && at !== "")
      || (waitKind === "queen" && needs.trim() !== ""));

  /** The note the store reads, with the wait in the lines a block takes. */
  function composedNote(): string {
    const lines = note.trim() ? [note.trim()] : [];
    if (!namesWait) return lines.join("\n");
    if (waitKind === "date") lines.push(`Blocked until: ${rfc3339(at)}`);
    if (waitKind === "outside") lines.push(`Waiting on: ${party.trim()}`, `Needs: ${needs.trim()}`, `Recheck: ${rfc3339(at)}`);
    if (waitKind === "queen") lines.push("Waiting on: Queen", `Needs: ${needs.trim()}`);
    return lines.join("\n");
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!ready) return;
    setFailure(undefined);
    try {
      if (change === "wait") await onChangeWait(composedNote());
      else await onMove(change, composedNote());
      onClose();
      setChange("");
    } catch (error) {
      setFailure(reasonOf(error));
    }
  }

  const now = Math.floor(Date.now() / 1000);
  const earliest = table ? localInput(now + table.wait_seconds.min) : undefined;
  const latest = table ? localInput(now + table.wait_seconds.max) : undefined;

  return (
    <section className="task-status-editor" data-open={open || undefined} aria-labelledby={`${id}-heading`}>
      <div className="task-status-editor-head">
        <h3 id={`${id}-heading`}>{open ? "Change status" : "Status"}</h3>
        {!open && <button ref={changeButton} type="button" className="secondary-button" disabled={busy} onClick={() => void start()}>Change status</button>}
      </div>
      {!open && datedWait && (
        <form className="task-date-form" aria-label={`Change the date of ${task.title}`} onSubmit={(event) => void changeDate(event)}>
          <label htmlFor={`${id}-date`}>Comes back on</label>
          <div className="task-date-row">
            <input id={`${id}-date`} type="datetime-local" value={dateShown} onChange={(event) => { setDate(event.target.value); setDateFailure(undefined); }} />
            <button type="submit" className="secondary-button" disabled={busy || dateShown === "" || dateShown === savedDate}>Change date</button>
          </div>
          {dateFailure && <p className="task-detail-save-error" role="alert">{dateFailure}</p>}
        </form>
      )}
      {open && !table && !loadFailed && <p className="task-detail-loading">Reading the moves…</p>}
      {open && loadFailed && (
        <div className="task-detail-error" role="alert">
          <span>The moves could not be read. Nothing changed.</span>
          <button type="button" onClick={() => void start()}>Try again</button>
          <button type="button" onClick={cancel}>Back</button>
        </div>
      )}
      {open && table && moves.length === 0 && task.state !== "blocked" && (
        <>
          <p className="field-help">{stateLabels[task.state]} is final: nothing moves it from here.</p>
          <div className="task-status-actions"><button type="button" className="secondary-button" onClick={cancel}>Back</button></div>
        </>
      )}
      {open && table && (moves.length > 0 || task.state === "blocked") && (
        <form className="task-status-form" aria-label={`Change the status of ${task.title}`} onSubmit={(event) => void submit(event)}>
          <label htmlFor={`${id}-change`}>Change</label>
          <select ref={changeSelect} id={`${id}-change`} value={change} onChange={(event) => { setChange(event.target.value as Change | ""); setFailure(undefined); }}>
            <option value="">Choose a change</option>
            {task.state === "blocked" && <option value="wait">Change what it waits on</option>}
            {moves.map((state) => <option key={state} value={state}>Move to {stateLabels[state]}</option>)}
          </select>
          {namesWait && (
            <fieldset className="task-wait-editor">
              <legend>What it waits on</legend>
              <div className="task-wait-kinds" role="radiogroup" aria-label="What it waits on">
                {waitKinds.map((kind) => (
                  <label key={kind.id}>
                    <input type="radio" name={`${id}-wait-kind`} value={kind.id} checked={waitKind === kind.id} onChange={() => setWaitKind(kind.id)} />
                    {kind.label}
                  </label>
                ))}
              </div>
              {waitKind === "outside" && (
                <>
                  <label htmlFor={`${id}-party`}>Who</label>
                  <input id={`${id}-party`} value={party} onChange={(event) => setParty(event.target.value)} maxLength={120} placeholder="A supplier · a reviewer · a customer" />
                </>
              )}
              {waitKind !== "date" && (
                <>
                  <label htmlFor={`${id}-needs`}>{waitKind === "queen" ? "What Queen must decide" : "What they must do"}</label>
                  <input id={`${id}-needs`} value={needs} onChange={(event) => setNeeds(event.target.value)} maxLength={1000} />
                </>
              )}
              {waitKind !== "queen" && (
                <>
                  <label htmlFor={`${id}-at`}>{waitKind === "date" ? "Comes back on" : "Look again on"}</label>
                  <input id={`${id}-at`} type="datetime-local" value={at} min={earliest} max={latest} onChange={(event) => setAt(event.target.value)} aria-describedby={`${id}-at-help`} />
                  <small id={`${id}-at-help`} className="field-help">
                    {waitKind === "date" ? "It comes back to its worker by itself then." : "It comes back to its worker then, to check."} Between 1 hour and {Math.round((table?.wait_seconds.max ?? 0) / 86_400)} days from now.
                  </small>
                </>
              )}
            </fieldset>
          )}
          {change !== "" && (
            <>
              <label htmlFor={`${id}-note`}>{change === "completed" ? "Completion evidence" : namesWait ? "Why (optional)" : setsAside ? "What goes first (optional)" : "Note (optional)"}</label>
              <textarea
                id={`${id}-note`}
                value={note}
                onChange={(event) => setNote(event.target.value)}
                maxLength={3000}
                rows={3}
                placeholder={change === "completed" ? "What shows it is done and running" : setsAside ? "Shown on the task until it starts again" : "Kept in the task's history"}
              />
            </>
          )}
          {failure && <p className="task-detail-save-error" role="alert">{failure}</p>}
          <div className="task-status-actions">
            <button type="button" className="secondary-button" onClick={cancel}>Cancel</button>
            <button type="submit" disabled={busy || !ready}>{change === "wait" ? "Change the wait" : change ? `Move to ${stateLabels[change]}` : "Choose a change"}</button>
          </div>
        </form>
      )}
    </section>
  );
}

const waitKinds: Array<{ id: WaitKind; label: string }> = [
  { id: "date", label: "A date" },
  { id: "outside", label: "Someone off the board" },
  { id: "queen", label: "Queen" },
];

/** The wait the form starts from: the task's own, when it has one. */
function currentWait(task: Task): { kind: WaitKind; at: string; party: string; needs: string } {
  const wait = task.wait;
  if (wait?.kind === "outside") {
    return { kind: "outside", at: wait.resume_at ? localInput(wait.resume_at) : "", party: wait.party ?? "", needs: wait.needs };
  }
  if (wait?.kind === "queen") return { kind: "queen", at: "", party: "", needs: wait.needs };
  const at = wait?.resume_at ?? task.blocked_until ?? null;
  return { kind: "date", at: at ? localInput(at) : "", party: "", needs: "" };
}

/** A `datetime-local` value for Unix seconds, in this browser's time zone. */
export function localInput(seconds: number): string {
  const date = new Date(seconds * 1000);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** The RFC 3339 time a Blocked note takes, for a `datetime-local` value. */
export function rfc3339(value: string): string {
  return new Date(value).toISOString().replace(/\.\d{3}Z$/, "Z");
}

/** The server's own reason for a refusal, without the status line. */
function reasonOf(error: unknown): string {
  if (error instanceof RuntimeRequestError && error.reason) return error.reason;
  return error instanceof Error ? error.message : "The change was not saved. Nothing changed.";
}
