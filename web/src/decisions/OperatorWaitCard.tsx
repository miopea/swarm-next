import { useEffect, useId, useRef, useState } from "react";
import type { OperatorWait } from "../api";

/** How long a silent wait has gone on, in days once it is a day. */
function waitedFor(since: number, now: number): string {
  const hours = Math.max(0, Math.floor((now / 1000 - since) / 3600));
  if (hours < 24) return hours <= 1 ? "about an hour" : `${hours} hours`;
  const days = Math.floor(hours / 24);
  return days === 1 ? "1 day" : `${days} days`;
}

/** The longest answer the API takes, in characters (ADR 0196). */
const MAX_ANSWER_CHARS = 4000;

type Props = {
  waits: OperatorWait[];
  busy?: boolean;
  onDone: (taskId: string) => void;
  /**
   * The operator's answer in their own words instead of Done (ADR 0196).
   * Rejects with what went wrong, so the card can keep the words.
   */
  onAnswer?: (taskId: string, answer: string) => Promise<void>;
  onOpenTask?: (taskId: string) => void;
  /** The clock silent waits are measured against; the test pins it. */
  now?: number;
};

/**
 * Work that cannot move until the operator does something (ADR 0119).
 *
 * ⚠️ THIS IS WHY THE BADGE READ 0 WHILE FOUR TASKS WAITED ON THEM. A worker
 * that needed the operator to sign in somewhere had no way to say so except in
 * prose, so the work sat Active or Blocked and nothing reached this page. Each
 * item here is one thing the operator alone can do, and Done sends the task
 * straight back to its worker.
 *
 * ⚠️ THE TASK WAITS, NOT THE WORKER. A waiting task frees its worker's Active
 * slot, so the worker carries on with other work. Each item used to open with
 * "<worker> is waiting on you:", which read as an idle worker while RCG
 * Networks was busy (operator, 2026-10-20).
 *
 * ⚠️ DONE IS NOT THE ONLY ANSWER (ADR 0196). A third of these asked the
 * operator to say something, and some they would rather not do at all: "drive
 * a browser yourself". Answering in their own words sends the task back with
 * what they said, and the record says they answered rather than did it.
 */
export default function OperatorWaitCard({ waits, busy = false, onDone, onAnswer, onOpenTask, now = Date.now() }: Props) {
  const idPrefix = useId();
  const [answering, setAnswering] = useState<string>();
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [sending, setSending] = useState<string>();
  const [errors, setErrors] = useState<Record<string, string>>({});
  const answerField = useRef<HTMLTextAreaElement>(null);

  // Opening the box puts the cursor in it; nothing else moves focus.
  useEffect(() => {
    if (answering) answerField.current?.focus();
  }, [answering]);

  if (waits.length === 0) return null;
  // Queen's late drafts and reviews (ADR 0249) owe the operator nothing to
  // press: each goes once she touches it or it moves. So they get their own
  // list, with no Done.
  const owed = waits.filter((wait) => !wait.queen_late);
  const late = waits.filter((wait) => wait.queen_late);

  async function send(taskId: string) {
    const answer = (drafts[taskId] ?? "").trim();
    if (!onAnswer || !answer) return;
    setSending(taskId);
    setErrors((current) => Object.fromEntries(Object.entries(current).filter(([id]) => id !== taskId)));
    try {
      await onAnswer(taskId, answer);
      setAnswering((current) => (current === taskId ? undefined : current));
      setDrafts((current) => Object.fromEntries(Object.entries(current).filter(([id]) => id !== taskId)));
    } catch (error) {
      setErrors((current) => ({
        ...current,
        [taskId]: `Not sent, and your words are still here. ${error instanceof Error ? error.message : "The request failed."}`,
      }));
    } finally {
      setSending(undefined);
    }
  }

  return (
    <>
      {owed.length > 0 && (
        <section className="queen-attention-card operator-wait-card" aria-labelledby="operator-wait-heading">
          <div>
            <p className="eyebrow">Waiting on you</p>
            <h3 id="operator-wait-heading">
              {owed.length === 1 ? "1 task needs you to do something" : `${owed.length} tasks need you to do something`}
            </h3>
            <p className="muted">
              The tasks are paused, not their workers, who carry on with other work. Done sends a task back to its worker.
              {onAnswer ? " To tell its worker something else instead, answer in your own words." : null}
            </p>
            <ul className="operator-wait-list">
              {owed.map((wait, index) => {
                const open = answering === wait.task_id;
                const sendingThis = sending === wait.task_id;
                const draft = drafts[wait.task_id] ?? "";
                const boxId = `${idPrefix}-answer-${index}`;
                return (
                  <li key={wait.task_id}>
                    {/* Three Rechecks found no answer from someone off the board
                        (ADR 0221). Done says they chased it, and the task keeps
                        waiting; an answer is what the party said. */}
                    {wait.silence ? (
                      <>
                        <p>
                          <strong>No answer from {wait.silence.party}</strong> in {wait.silence.rechecks} Rechecks over {waitedFor(wait.waiting_since, now)}: {wait.needs}
                        </p>
                        <p className="muted">Chase them, then press Done; the task waits for its next Recheck. If you have their answer, answer for them and the task goes back to its worker now.</p>
                      </>
                    ) : (
                      <p>
                        <strong>Needed from you:</strong> {wait.needs}
                      </p>
                    )}
                    <p className="muted">{wait.worker_name ? `${wait.worker_name} · ${wait.task_title}` : wait.task_title}</p>
                    <div className="operator-wait-actions">
                      <button type="button" className="primary-button" disabled={busy || sending !== undefined} onClick={() => onDone(wait.task_id)}>
                        {wait.silence ? "Done, I chased them" : "Done"}
                      </button>
                      {onAnswer && (
                        <button
                          type="button"
                          className="secondary-button"
                          aria-expanded={open}
                          aria-controls={open ? boxId : undefined}
                          disabled={sendingThis}
                          onClick={() => setAnswering(open ? undefined : wait.task_id)}
                        >
                          {wait.silence ? "Answer for them" : "Answer instead"}
                        </button>
                      )}
                      {onOpenTask && (
                        <button type="button" className="secondary-button" onClick={() => onOpenTask(wait.task_id)}>
                          Open the task
                        </button>
                      )}
                    </div>
                    {open && (
                      <div id={boxId} className="operator-wait-answer" role="group" aria-label="Answer in your own words">
                        <label>
                          <span>{wait.silence ? `What ${wait.silence.party} said` : "Tell the worker what to do instead"}</span>
                          <textarea
                            ref={answerField}
                            rows={3}
                            maxLength={MAX_ANSWER_CHARS}
                            disabled={sendingThis}
                            value={draft}
                            placeholder="For example: drive a browser yourself and tell me what you find"
                            onChange={(event) => setDrafts((current) => ({ ...current, [wait.task_id]: event.target.value }))}
                          />
                        </label>
                        <div className="operator-wait-actions">
                          <button
                            type="button"
                            className="primary-button"
                            disabled={busy || sendingThis || !draft.trim()}
                            onClick={() => void send(wait.task_id)}
                          >
                            {sendingThis ? "Sending…" : "Send this instead"}
                          </button>
                          <button type="button" className="secondary-button" disabled={sendingThis} onClick={() => setAnswering(undefined)}>
                            Cancel
                          </button>
                        </div>
                        {errors[wait.task_id] && (
                          <p className="field-error" role="alert">
                            {errors[wait.task_id]}
                          </p>
                        )}
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        </section>
      )}
      {late.length > 0 && (
        <section className="queen-attention-card operator-wait-card" aria-labelledby="queen-late-heading">
          <div>
            <p className="eyebrow">Past Queen&apos;s limit</p>
            <h3 id="queen-late-heading">
              {late.length === 1 ? "Queen has left 1 task untouched" : `Queen has left ${late.length} tasks untouched`}
            </h3>
            <p className="muted">
              Her limit on a draft or review is 2 hours by day, or an hour after the night ends. Each goes from here once she touches it or it moves.
            </p>
            <ul className="operator-wait-list">
              {late.map((wait) => (
                <li key={wait.task_id}>
                  <p>
                    <strong>{wait.queen_late?.state === "draft" ? "Draft" : "Review"} untouched for {waitedFor(wait.waiting_since, now)}:</strong> {wait.task_title}
                  </p>
                  <p className="muted">{wait.worker_name ? `${wait.worker_name} · ${wait.needs}` : wait.needs}</p>
                  {onOpenTask && (
                    <div className="operator-wait-actions">
                      <button type="button" className="secondary-button" onClick={() => onOpenTask(wait.task_id)}>
                        Open the task
                      </button>
                    </div>
                  )}
                </li>
              ))}
            </ul>
          </div>
        </section>
      )}
    </>
  );
}
