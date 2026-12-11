import { useCallback, useId, useRef, useState, type FormEvent } from "react";
import { fetchSpareWorkerLimits, setSpareWorkerLimits, type SpareWorkerLimits } from "../api";
import { RuntimeRequestError } from "../api/request";
import { useVisiblePolling } from "../runtime/useVisiblePolling";

/** A whole percent from 1 to 100, or undefined for anything else. */
function percent(text: string): number | undefined {
  if (!/^\d{1,3}$/.test(text.trim())) return undefined;
  const value = Number(text);
  return value >= 1 && value <= 100 ? value : undefined;
}

/**
 * The operator's two numbers for spare workers (ADR 0250).
 *
 * A repository's oldest worker is its main worker and always runs. Every
 * later worker of that repository is spare: Swarm wakes one only while the
 * plan's weekly usage is under the first number, and stands resting ones down
 * above the second. The operator chose 70 and 85 as the defaults on
 * 2026-12-11 and keeps both numbers theirs to change.
 */
export default function SpareWorkersSettings({ operatorToken }: { operatorToken: string }) {
  const [saved, setSaved] = useState<SpareWorkerLimits>();
  const [run, setRun] = useState("");
  const [standDown, setStandDown] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();
  const [status, setStatus] = useState<string>();
  // A reload when the page comes back into view must not overwrite numbers
  // the operator is still typing.
  const edited = useRef(false);
  const detailId = useId();
  const load = useCallback(async (signal: AbortSignal) => {
    try {
      const limits = await fetchSpareWorkerLimits(operatorToken, signal);
      setSaved(limits);
      if (!edited.current) {
        setRun(String(limits.run_below_percent));
        setStandDown(String(limits.stand_down_above_percent));
      }
    } catch {
      if (!signal.aborted) setError("Could not load the spare worker limits. It will retry.");
    }
  }, [operatorToken]);
  useVisiblePolling(load, true, null);

  const runValue = percent(run);
  const standDownValue = percent(standDown);
  const problem = runValue === undefined || standDownValue === undefined
    ? "Each limit is a whole percent from 1 to 100."
    : runValue > standDownValue
      ? "The wake limit is at most the stand-down limit; otherwise a spare worker would be woken only to be stood down."
      : undefined;
  const unchanged = saved !== undefined
    && runValue === saved.run_below_percent
    && standDownValue === saved.stand_down_above_percent;

  function edit(set: (value: string) => void, value: string) {
    edited.current = true;
    setStatus(undefined);
    set(value);
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    if (problem || runValue === undefined || standDownValue === undefined) return;
    setSaving(true);
    setError(undefined);
    setStatus(undefined);
    try {
      const limits = await setSpareWorkerLimits(operatorToken, {
        run_below_percent: runValue,
        stand_down_above_percent: standDownValue,
      });
      setSaved(limits);
      setRun(String(limits.run_below_percent));
      setStandDown(String(limits.stand_down_above_percent));
      edited.current = false;
      setStatus("Saved. Swarm uses the new limits from its next pass.");
    } catch (failure) {
      setError(failure instanceof RuntimeRequestError && failure.reason
        ? failure.reason
        : "The spare worker limits were not saved. Try again.");
    } finally {
      setSaving(false);
    }
  }

  return (
    <section id="settings-spare-workers" className="settings-card spare-worker-settings" aria-labelledby="spare-workers-heading">
      <div><p className="eyebrow">Usage</p><h3 id="spare-workers-heading">Spare workers</h3></div>
      <p id={detailId} className="spare-worker-detail">
        Each repository's oldest worker is its main worker and always runs. Its other workers are spare. Swarm wakes a spare worker only when the task waiting longest in its repository's queue has waited two hours, no order of yours says no spare workers, and the plan's weekly usage is under the first number. Above the second, spare workers with no task in progress are stood down.
      </p>
      <form onSubmit={(event) => void save(event)} aria-describedby={detailId}>
        <label>
          <span>Wake spare workers while weekly usage is under</span>
          <span className="spare-worker-percent">
            <input inputMode="numeric" value={run} disabled={saved === undefined || saving} aria-invalid={runValue === undefined} onChange={(event) => edit(setRun, event.target.value)} />%
          </span>
        </label>
        <label>
          <span>Stand resting spare workers down above</span>
          <span className="spare-worker-percent">
            <input inputMode="numeric" value={standDown} disabled={saved === undefined || saving} aria-invalid={standDownValue === undefined} onChange={(event) => edit(setStandDown, event.target.value)} />%
          </span>
        </label>
        {problem && saved !== undefined && <small className="spare-worker-problem">{problem}</small>}
        <button type="submit" disabled={saved === undefined || saving || Boolean(problem) || unchanged}>{saving ? "Saving…" : "Save limits"}</button>
      </form>
      {status && <small role="status">{status}</small>}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
