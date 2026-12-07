import { useCallback, useState } from "react";
import { fetchCoordinationPasses, type CoordinationPassKind, type CoordinationPassSummary } from "../api/coordinationPasses";
import { useVisiblePolling } from "../runtime/useVisiblePolling";

const kinds: Record<CoordinationPassKind, string> = {
  tick: "Supervisor, on its interval",
  wakeup: "Supervisor, woken for a question",
  deadline: "Supervisor, at a pacing cooldown's end",
  after_change: "Delivery after a change",
};

function timing(row: CoordinationPassSummary["kinds"][number]): string {
  if (row.p50_ms === null) return "no timed passes";
  return `p50 ${row.p50_ms} ms · p90 ${row.p90_ms} ms · max ${row.max_ms} ms`;
}

/** How long Swarm's own coordination passes take on this Hive (ADR 0204). */
export default function CoordinationPasses({ operatorToken }: { operatorToken: string }) {
  const [summary, setSummary] = useState<CoordinationPassSummary>();
  const [unavailable, setUnavailable] = useState(false);
  const load = useCallback(async (signal: AbortSignal) => {
    try {
      const current = await fetchCoordinationPasses(operatorToken, signal);
      if (signal.aborted) return;
      setSummary(current);
      setUnavailable(false);
    } catch {
      if (!signal.aborted || (signal.reason instanceof DOMException && signal.reason.name === "TimeoutError")) setUnavailable(true);
    }
  }, [operatorToken]);
  const refresh = useVisiblePolling(load, Boolean(operatorToken), null);
  const minutes = summary ? Math.round(summary.window_seconds / 60) : 0;
  return <section aria-labelledby="coordination-passes-heading">
    <h4 id="coordination-passes-heading">Coordination passes</h4>
    {unavailable && <p role="status">Pass timing is unavailable on this API. No timing was inferred.</p>}
    {!unavailable && !summary && <p role="status">Loading pass timing…</p>}
    {summary && <>
      <p>The last {minutes} minutes, from up to {summary.capacity.toLocaleString()} passes kept in memory{summary.oldest_at === null ? ". No passes are recorded yet." : ` since ${new Date(summary.oldest_at * 1000).toLocaleTimeString()}.`}</p>
      <ul>{summary.kinds.map(row => <li key={row.kind}>
        {kinds[row.kind]}: {row.passes} {row.passes === 1 ? "pass" : "passes"}
        {row.kind === "after_change" ? ` · ${row.coalesced} covered by a later pass` : ""} · {timing(row)}
      </li>)}</ul>
    </>}
    <small>Server time from each pass's start to its end, nearest-rank percentiles. A supervisor pass includes its own delivery. A restart starts this empty. Not CPU time, and quiet hours here do not establish a healthy Hive.</small>
    <button type="button" onClick={() => void refresh()}>Refresh pass timing</button>
  </section>;
}
