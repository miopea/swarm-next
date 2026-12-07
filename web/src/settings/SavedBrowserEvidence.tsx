import { useCallback, useMemo, useState } from "react";
import { fetchBrowserEvidence, type BrowserEvidenceHour } from "../api";
import { BROWSER_METRICS, type BrowserMetric } from "../runtime/browserPerformance";
import { emptyTimingBuckets, quantileBound, TIMING_BUCKETS, type QuantileBound } from "../runtime/timingBuckets";
import { useVisiblePolling } from "../runtime/useVisiblePolling";
import { browserTimingLabels, browserTimingLimitations } from "./browserTimingLabels";

/** bucketed: how many of count have a histogram in buckets (ADR 0207). */
type MetricSummary = { count: number; total_ms: number; max_ms: number; buckets: number[]; bucketed: number };

export function summarizeBrowserEvidence(captures: BrowserEvidenceHour[]) {
  const builds = new Map<string, { build: string; captures: number; first: number; last: number;
    metrics: Record<BrowserMetric, MetricSummary> }>();
  for (const capture of captures.slice(0, 100)) {
    let summary = builds.get(capture.build);
    if (!summary) {
      summary = { build: capture.build, captures: 0, first: capture.hour, last: capture.hour,
        metrics: Object.fromEntries(BROWSER_METRICS.map((metric) => [metric,
          { count: 0, total_ms: 0, max_ms: 0, buckets: emptyTimingBuckets(), bucketed: 0 }])) as Record<BrowserMetric, MetricSummary> };
      builds.set(capture.build, summary);
    }
    summary.captures++;
    summary.first = Math.min(summary.first, capture.hour);
    summary.last = Math.max(summary.last, capture.hour);
    for (const metric of BROWSER_METRICS) {
      const timing = summary.metrics[metric];
      timing.count += capture[metric].count;
      timing.total_ms += capture[metric].total_ms;
      timing.max_ms = Math.max(timing.max_ms, capture[metric].max_ms);
      const buckets = capture[metric].buckets;
      if (buckets?.length !== TIMING_BUCKETS) continue;
      buckets.forEach((samples, index) => { timing.buckets[index] += samples; });
      timing.bucketed += capture[metric].count;
    }
  }
  return [...builds.values()].sort((a, b) => b.last - a.last);
}

function bound(value: QuantileBound | undefined): string {
  if (!value) return "unknown";
  return "atMostMs" in value ? `≤ ${value.atMostMs} ms` : `> ${value.overMs} ms`;
}

/** Percentiles are bucket upper bounds; say whose samples they cover when not all. */
export function describeTiming(timing: MetricSummary): string {
  if (!timing.count) return "No samples";
  const spread = `mean ${Math.round(timing.total_ms / timing.count)} ms · max ${timing.max_ms} ms`;
  if (!timing.bucketed) return `${timing.count} samples · ${spread} · no percentiles (kept before histograms)`;
  const percentiles = `p50 ${bound(quantileBound(timing.buckets, 0.5))} · p90 ${bound(quantileBound(timing.buckets, 0.9))}`;
  const covered = timing.bucketed === timing.count ? "" : ` of ${timing.bucketed} with histograms`;
  return `${timing.count} samples · ${percentiles}${covered} · ${spread}`;
}

export default function SavedBrowserEvidence({ operatorToken }: { operatorToken: string }) {
  const [captures, setCaptures] = useState<BrowserEvidenceHour[]>();
  const [unavailable, setUnavailable] = useState(false);
  const load = useCallback(async (signal: AbortSignal) => {
    try {
      const result = await fetchBrowserEvidence(operatorToken, signal);
      if (signal.aborted) return;
      setCaptures(result);
      setUnavailable(false);
    } catch {
      if (!signal.aborted || (signal.reason instanceof DOMException && signal.reason.name === "TimeoutError")) setUnavailable(true);
    }
  }, [operatorToken]);
  const refresh = useVisiblePolling(load, Boolean(operatorToken), null);
  const summaries = useMemo(() => summarizeBrowserEvidence(captures ?? []), [captures]);
  return <section aria-labelledby="saved-browser-evidence-title">
    <h4 id="saved-browser-evidence-title">Saved browser evidence by build</h4>
    <p>Latest {captures?.length ?? 0} captures, capped at 100 per read. Hour ranges show observed captures, not continuous coverage or time spent working.</p>
    {unavailable && <p role="status">Saved history is unavailable. Any displayed evidence is last known.</p>}
    {!unavailable && !captures && <p role="status">Loading saved history…</p>}
    {captures?.length === 0 && <p>No saved browser captures yet. Missing evidence is not a healthy result.</p>}
    {summaries.map((summary) => <details key={summary.build}>
      <summary>{summary.build} · {summary.captures} {summary.captures === 1 ? "capture" : "captures"}</summary>
      <p>UTC hours: {new Date(summary.first * 1000).toISOString().slice(0, 16)} to {new Date(summary.last * 1000).toISOString().slice(0, 16)}</p>
      <ul>{BROWSER_METRICS.map((metric) => {
        const timing = summary.metrics[metric];
        return <li key={metric}>{browserTimingLabels[metric]}: {describeTiming(timing)}</li>;
      })}</ul>
      <p>{browserTimingLimitations}</p>
    </details>)}
    <p>These captures may mix devices and workloads. A percentile is the upper edge of the bucket its sample fell in, over the samples with histograms; means and maxima cover every sample. Captures with histograms leave out samples that spanned hidden, frozen or sleeping time, and older captures may include them. A difference between builds does not establish its cause. Compare equivalent workloads before judging a regression.</p>
    <button type="button" onClick={() => void refresh()}>Refresh saved history</button>
  </section>;
}
