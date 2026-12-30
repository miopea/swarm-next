import { useEffect, useId, useRef, useState } from "react";
import type { OperatorWait } from "../api";
import BeeMascot from "../brand/BeeMascot";
import AnswerImages from "./AnswerImages";
import { MAX_ANSWER_IMAGES, toSentImages, type DraftImage, type SentImage } from "./answerImages";

/** How long a silent wait has gone on, in days once it is a day. */
function waitedFor(since: number, now: number): string {
  const hours = Math.max(0, Math.floor((now / 1000 - since) / 3600));
  if (hours < 24) return hours <= 1 ? "about an hour" : `${hours} hours`;
  const days = Math.floor(hours / 24);
  return days === 1 ? "1 day" : `${days} days`;
}

/** The longest answer the API takes, in characters (ADR 0196). */
const MAX_ANSWER_CHARS = 4000;

type ItemProps = {
  wait: OperatorWait;
  busy?: boolean;
  onDone: (taskId: string) => void;
  /**
   * The operator's answer in their own words instead of Done (ADR 0196).
   * with any screenshots beside them (ADR 0335). Rejects with what went
   * wrong, so the item can keep both.
   */
  onAnswer?: (taskId: string, answer: string, images: SentImage[]) => Promise<void>;
  onOpenTask?: (taskId: string) => void;
  /** Goes to the terminal of the worker that asked. */
  onOpenWorker?: (workerId: string) => void;
  /** Whether that worker sleeps, so opening its terminal wakes it. */
  askerSleeps?: boolean;
  /** The clock silent waits are measured against; the test pins it. */
  now?: number;
};

/**
 * One thing the operator alone can do, as an item in Needs you's one list
 * (ADR 0119, ADR 0255).
 *
 * ⚠️ IT IS A CARD AMONG THE CARDS. "Waiting on you" was a block of its own
 * above them, so one ask reached the operator twice when Queen also filed a
 * card for it, and they chose one list, one item per task (2026-12-12).
 * While a card on the same task is pending, Swarm leaves this out and the
 * card is the item.
 *
 * ⚠️ IT CARRIES WHAT THE WORKER WROTE. Only the Needs line used to reach the
 * operator, so "lots of those done tasks I had to send back because they
 * didn't include enough instructions or context" (operator, 2026-12-12). The
 * rest of the worker's block note is `details`.
 *
 * ⚠️ THE TASK WAITS, NOT THE WORKER. A waiting task frees its worker's Active
 * slot, so the worker carries on with other work (operator, 2026-10-20).
 *
 * ⚠️ IT NAMES WHO ASKED, WHO MAY NOT HOLD THE TASK. The holder's name was
 * blank on an unassigned task, and wrong when Queen had asked. The operator
 * goes to that worker from here (operator, 2026-12-30).
 *
 * ⚠️ DONE IS NOT THE ONLY ANSWER (ADR 0196). Answering in their own words
 * sends the task back with what they said, and the record says they answered
 * rather than did it.
 */
export function OperatorWaitItem({ wait, busy = false, onDone, onAnswer, onOpenTask, onOpenWorker, askerSleeps = false, now = Date.now() }: ItemProps) {
  const boxId = useId();
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const [images, setImages] = useState<DraftImage[]>([]);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string>();
  const answerField = useRef<HTMLTextAreaElement>(null);

  // Opening the box puts the cursor in it; nothing else moves focus.
  useEffect(() => {
    if (open) answerField.current?.focus();
  }, [open]);

  async function send() {
    const answer = draft.trim();
    if (!onAnswer || !answer) return;
    setSending(true);
    setError(undefined);
    try {
      await onAnswer(wait.task_id, answer, toSentImages(images));
      setOpen(false);
      setDraft("");
      setImages([]);
    } catch (failure) {
      setError(`Not sent, and your ${images.length ? "words and screenshots" : "words"} are still here. ${failure instanceof Error ? failure.message : "The request failed."}`);
    } finally {
      setSending(false);
    }
  }

  const silence = wait.silence;
  const asker = wait.asked_by?.name ?? wait.worker_name;
  return (
    <>
      <header>
        <div className="decision-requester">
          <span className="decision-bee"><BeeMascot expression="focused" /></span>
          <div>
            <p className="eyebrow">
              {asker && <><span className="wait-asker">{asker}</span> · </>}
              {silence ? `No answer from ${silence.party}` : "Waiting on you"}
            </p>
            {/* Three Rechecks found no answer from someone off the board
                (ADR 0221). Done says they chased it, and the task keeps
                waiting; an answer is what the party said. */}
            <h4>{silence ? `No answer in ${silence.rechecks} Rechecks over ${waitedFor(wait.waiting_since, now)}: ${wait.needs}` : wait.needs}</h4>
          </div>
        </div>
        <span className="decision-urgency normal">{silence ? "Chase them" : "To do"}</span>
      </header>
      {wait.details && <p className="operator-wait-details">{wait.details}</p>}
      <p className="muted">
        {silence
          ? "Chase them, then press Done; the task waits for its next Recheck. If you have their answer, answer for them and the task goes back to its worker now."
          : "The task is paused, not its worker, who carries on with other work. Done sends it back to its worker."}
      </p>
      <p className="muted">
        Task: {wait.task_title}
        {wait.worker_name && wait.worker_name !== asker ? `, held by ${wait.worker_name}` : ""}
      </p>
      <div className="operator-wait-actions">
        <button type="button" className="primary-button" disabled={busy || sending} onClick={() => onDone(wait.task_id)}>
          {silence ? "Done, I chased them" : "Done"}
        </button>
        {onAnswer && (
          <button
            type="button"
            className="secondary-button"
            aria-expanded={open}
            aria-controls={open ? boxId : undefined}
            disabled={sending}
            onClick={() => setOpen((current) => !current)}
          >
            {silence ? "Answer for them" : "Answer instead"}
          </button>
        )}
        {onOpenWorker && wait.asked_by && (
          <button type="button" className="secondary-button" disabled={busy || sending} onClick={() => onOpenWorker(wait.asked_by!.worker_id)}>
            {askerSleeps ? "Wake" : "Open"} {wait.asked_by.name}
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
          <AnswerImages images={images} onChange={setImages} limit={MAX_ANSWER_IMAGES} disabled={sending}>
            <label>
              <span>{silence ? `What ${silence.party} said` : "Tell the worker what to do instead"}</span>
              <textarea
                ref={answerField}
                rows={3}
                maxLength={MAX_ANSWER_CHARS}
                disabled={sending}
                value={draft}
                placeholder="For example: drive a browser yourself and tell me what you find"
                onChange={(event) => setDraft(event.target.value)}
              />
            </label>
          </AnswerImages>
          <div className="operator-wait-actions">
            <button type="button" className="primary-button" disabled={busy || sending || !draft.trim()} onClick={() => void send()}>
              {sending ? "Sending…" : "Send this instead"}
            </button>
            <button type="button" className="secondary-button" disabled={sending} onClick={() => setOpen(false)}>
              Cancel
            </button>
          </div>
          {error && (
            <p className="field-error" role="alert">
              {error}
            </p>
          )}
        </div>
      )}
    </>
  );
}

type Props = {
  waits: OperatorWait[];
  onOpenTask?: (taskId: string) => void;
  /** The clock waits are measured against; the test pins it. */
  now?: number;
};

/**
 * Queen's drafts and reviews left untouched past her limit (ADR 0249).
 *
 * They owe the operator nothing to press: each goes once she touches it or it
 * moves. So they stay a notice above the list, with no Done, while what the
 * operator must do is an item in it (`OperatorWaitItem`).
 */
export default function OperatorWaitCard({ waits, onOpenTask, now = Date.now() }: Props) {
  const late = waits.filter((wait) => wait.queen_late);
  if (late.length === 0) return null;
  return (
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
  );
}
