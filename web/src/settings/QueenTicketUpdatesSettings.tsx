import { useCallback, useState } from "react";
import { fetchQueenTicketUpdates, setQueenTicketUpdates } from "../api";
import { useVisiblePolling } from "../runtime/useVisiblePolling";

/**
 * Whether Queen may post a drafted ticket reply that only states a fact (ADR
 * 0258).
 *
 * Off unless the operator turns it on, because the person who raised the
 * ticket reads it before the operator does. The operator chose the option
 * "Yes, facts only", and every other reply stays theirs.
 */
export default function QueenTicketUpdatesSettings({ operatorToken }: { operatorToken: string }) {
  const [enabled, setEnabled] = useState<boolean>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();
  const load = useCallback(async (signal: AbortSignal) => {
    try {
      setEnabled((await fetchQueenTicketUpdates(operatorToken, signal)).enabled);
    } catch {
      if (!signal.aborted) setError("Could not load the ticket update setting. It will retry.");
    }
  }, [operatorToken]);
  useVisiblePolling(load, true, null);

  async function choose(next: boolean) {
    setSaving(true);
    setError(undefined);
    try {
      setEnabled((await setQueenTicketUpdates(operatorToken, next)).enabled);
    } catch {
      setError("The ticket update setting was not saved. Try again.");
    } finally {
      setSaving(false);
    }
  }

  return (
    <section id="settings-queen-ticket-updates" className="settings-card queen-ticket-updates-settings" aria-labelledby="queen-ticket-updates-heading">
      <div><p className="eyebrow">Jira replies</p><h3 id="queen-ticket-updates-heading">Let Queen post replies that only state a fact</h3></div>
      <label className="worker-autostart">
        <input type="checkbox" checked={enabled ?? false} disabled={enabled === undefined || saving} onChange={(event) => void choose(event.target.checked)} />
        <span><strong>Queen posts ticket updates</strong><small>When a worker drafts a reply that only says the work is done, is deployed or needs information, Queen may post it for you, at night too.</small></span>
      </label>
      {enabled === true && (
        <small className="queen-ticket-updates-cost" role="status">The person who raised the ticket may read a reply before you do. Swarm checks the fact: the task is completed, a production deployment is recorded, or the reply asks a question about open work. Queen judges the wording, and posts the worker&rsquo;s words unchanged. Any reply that promises, refuses or apologises stays with you in Needs you, and a ticket you are asked about is still yours to resolve.</small>
      )}
      {enabled === false && (
        <small className="queen-ticket-updates-detail">Off: every reply waits for you in Needs you.</small>
      )}
      <small className="queen-ticket-updates-detail">Queen hears a change at her next review. What she posted is on each task, and counted in her daily summary.</small>
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
