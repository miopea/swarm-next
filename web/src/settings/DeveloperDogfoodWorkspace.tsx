import { useEffect, useState } from "react";
import type { DevelopmentRuntime } from "../api";
import type { DogfoodCollectionStatus } from "../runtime/useDogfoodCollection";
import SavedBrowserEvidence from "./SavedBrowserEvidence";
import QueenRunHistory from "./QueenRunHistory";
import CoordinationPasses from "./CoordinationPasses";
import { BROWSER_METRICS, readBrowserPerformance } from "../runtime/browserPerformance";
import { terminalWorkspace } from "../terminal/TerminalWorkspace";
import { browserTimingLabels, browserTimingLimitations } from "./browserTimingLabels";
import { readBrowserHeapEstimate } from "../runtime/browserHeapEstimate";
import { builtVersion } from "../staleBundle";

export default function DeveloperDogfoodWorkspace({ runtime, version, reachable, collection, operatorToken }: {
  runtime: DevelopmentRuntime | undefined; version: string | undefined; reachable: boolean;
  collection?: DogfoodCollectionStatus;
  operatorToken?: string;
}) {
  const [evidence, setEvidence] = useState(readBrowserPerformance);
  const [preview, setPreview] = useState(false);
  const [retention, setRetention] = useState(() => terminalWorkspace.rendererRetention);
  const [coldRestores, setColdRestores] = useState(() => terminalWorkspace.coldRestoreEvidence);
  const [heap, setHeap] = useState<ReturnType<typeof readBrowserHeapEstimate>>();
  useEffect(() => {
    if (!runtime?.enabled) {
      terminalWorkspace.setWarmPoolExperiment(false);
      setRetention(terminalWorkspace.rendererRetention);
      setColdRestores(terminalWorkspace.coldRestoreEvidence);
    }
  }, [runtime?.enabled]);
  if (!runtime?.enabled) return null;
  return <section id="settings-dogfood" className="settings-card" aria-labelledby="dogfood-heading">
    <div><p className="eyebrow">Developer Dogfood</p><h3 id="dogfood-heading">Evidence from your daily Hive</h3></div>
    <p>Enabled by this Hive’s existing development configuration. These are historical observations, not active alerts.</p>
    {!reachable && <p role="status">Development status is unavailable. Showing the last known build details.</p>}
    <dl>
      <dt>Running build</dt><dd>{version ?? runtime.version}</dd>
      <dt>Checkout revision (may differ from running build)</dt><dd>{runtime.source_revision ?? "Unknown"}{runtime.source_dirty ? " · uncommitted changes" : ""}</dd>
      <dt>Browser collection</dt><dd>{evidence.collection === "active" ? "Active" : "Not installed"}</dd>
      <dt>Native observers</dt><dd>{evidence.supported_observers.join(", ") || "Unavailable in this browser"}</dd>
    </dl>
    <p>Up to one hour of aggregate timings and five incidents, expiring after 24 hours. No terminal text, prompts, filenames, or image contents.</p>
    <ul>{BROWSER_METRICS.map((metric) => {
      const samples = evidence.current.buckets.flatMap((bucket) => bucket.metrics[metric] ? [bucket.metrics[metric]!] : []);
      const count = samples.reduce((sum, sample) => sum + sample.count, 0);
      const total = samples.reduce((sum, sample) => sum + sample.total_ms, 0);
      const maximum = samples.reduce((max, sample) => Math.max(max, sample.max_ms), 0);
      return <li key={metric}>{browserTimingLabels[metric]}: {count ? `${count} samples · mean ${Math.round(total / count)} ms · max ${Math.round(maximum)} ms` : "No samples"}</li>;
    })}</ul>
    <p>Means and maxima are not percentiles. Missing samples do not establish a healthy session.</p>
    <p>{browserTimingLimitations}</p>
    <h4>Private hourly history</h4>
    <p>{collection?.state === "collecting" ? "Collecting while this page is visible, including outside Settings. Uploads use this browser bundle’s build identity." : collection?.state === "unavailable" ? "History upload is unavailable. Pending evidence is bounded and will retry while visible." : "History collection is not enabled; it requires a development Hive and a stamped browser build."}</p>
    <p>{collection?.dropped_samples ?? 0} samples dropped · {collection?.pruned_captures ?? 0} server captures pruned during this collection.</p>
    <small>Up to 24 pending hourly captures are saved in this tab on backgrounding or reload, where browser storage is available. Abrupt browser termination can still lose recent samples. Private Hive storage retains up to 4,096 captures for 90 days. No external publishing.</small>
    {collection?.persistence_unavailable && <p role="status">Pending history could not be restored or saved in this browser. Reload may lose unsaved evidence.</p>}
    {operatorToken && <SavedBrowserEvidence key={operatorToken} operatorToken={operatorToken} />}
    {operatorToken && <QueenRunHistory key={`queen-${operatorToken}`} operatorToken={operatorToken} />}
    {operatorToken && <CoordinationPasses key={`passes-${operatorToken}`} operatorToken={operatorToken} />}
    <h4>Terminal warm-pool experiment</h4>
    <p>Off by default. Retain the active terminal and four recent renderers; colder views reconnect to the engine’s newest snapshot. Workers keep running. This browser only; reload resets the experiment.</p>
    <p>Evaluate repeated cold restores against the 500 ms p95 target before adopting this policy. These counts do not prove restore speed or resource savings.</p>
    <button type="button" aria-pressed={retention.limit !== undefined} onClick={() => {
      terminalWorkspace.setWarmPoolExperiment(retention.limit === undefined);
      setRetention(terminalWorkspace.rendererRetention);
      setColdRestores(terminalWorkspace.coldRestoreEvidence);
    }}>{retention.limit === undefined ? "Try five-renderer pool" : "Stop warm-pool experiment"}</button>
    <p>{retention.retained} retained · {retention.attached} attached · {retention.inactive} inactive · {retention.evictions} evicted</p>
    <button type="button" onClick={() => { setHeap(readBrowserHeapEstimate()); setRetention(terminalWorkspace.rendererRetention); }}>Sample heap estimate</button>
    <p aria-live="polite">{heap === undefined ? "JS heap: not sampled." : heap.available
      ? `JS heap estimate: ${(heap.used_bytes / 1048576).toFixed(1)} MiB used · ${(heap.allocated_bytes / 1048576).toFixed(1)} MiB allocated.`
      : "JS heap estimate unavailable in this browser."}</p>
    <small>On demand only; no heap scan or forced garbage collection. Chromium's legacy estimate may include shared heaps and omit other allocations. Not total browser/GPU memory, not proof of a leak, and not comparable to Edge Task Manager. Compare the same build and workload over repeated samples; verify total memory in browser tools. Not uploaded with hourly history.</small>
    <p>Cold view applied: {coldRestores.samples ? `${coldRestores.samples} ${coldRestores.samples === 1 ? "sample" : "samples"} · p95 ${Math.round(coldRestores.p95_ms!)} ms · max ${Math.round(coldRestores.max_ms!)} ms` : "No completed samples"}.</p>
    {coldRestores.samples > 0 && coldRestores.samples < 20 && <small>Small sample set — not enough for a rollout decision.</small>}
    {coldRestores.slowest && <p>Slowest cold return: {Math.round(coldRestores.slowest.total_ms)} ms total · {coldRestores.slowest.setup_ms === null ? "setup unavailable" : `${Math.round(coldRestores.slowest.setup_ms)} ms renderer setup`} · {coldRestores.slowest.connection_ms === null ? "connection unavailable" : `${Math.round(coldRestores.slowest.connection_ms)} ms connection through applied state`}.</p>}
    {coldRestores.slowest_fit && <p>Setup breakdown for that return: {Math.round(coldRestores.slowest_fit.opening_ms)} ms opening · {Math.round(coldRestores.slowest_fit.font_ms)} ms font readiness · {Math.round(coldRestores.slowest_fit.layout_ms)} ms layout and initial sizing.</p>}
    {coldRestores.slowest_fit?.frame_count !== undefined && <p>Sizing frames for that return: {coldRestores.slowest_fit.frame_count} · longest interval {Math.round(coldRestores.slowest_fit.max_frame_gap_ms!)} ms. Intervals include browser scheduling and preceding measurement work, not CPU time.</p>}
    <small>These phases belong to the same slowest return, not independent maxima or p95 phases. Layout includes animation-frame waits, measurement and initial sizing; a delayed frame does not by itself prove CPU pressure. Font readiness includes fallback after a load failure. Connection includes retries and state application. Neither proves screen paint or input ownership. Missing or interrupted phase evidence is unavailable, not zero.</small>
    <p>{coldRestores.started} attempted · {coldRestores.pending} pending · {coldRestores.interrupted} hidden or abandoned · {coldRestores.failed} failed</p>
    <small>Nearest-rank p95 of up to 200 completed cold returns from the last hour. Measures view attachment through snapshot application, not confirmed screen paint or input ownership. Tracks only the last 64 evicted sessions; first visits are excluded. Failures and interrupted attempts are not included in p95. A new experiment resets these results.</small>
    <small>Stopping keeps already-evicted views cold until opened. Attached views are never evicted; a handoff can briefly exceed the limit.</small>
    <p>{evidence.current.incidents.length} retained incidents. {evidence.before_reload ? "Before-reload evidence is available." : "No before-reload evidence available."}</p>
    <button type="button" onClick={() => { setEvidence(readBrowserPerformance()); setRetention(terminalWorkspace.rendererRetention); setColdRestores(terminalWorkspace.coldRestoreEvidence); }}>Refresh evidence</button>
    <button type="button" aria-expanded={preview} onClick={() => setPreview(!preview)}>Preview browser evidence</button>
    {preview && <pre>{JSON.stringify({ running_version: version ?? runtime.version, browser_version: builtVersion() ?? null, checkout_revision: runtime.source_revision, source_dirty: runtime.source_dirty, browser: evidence, renderer_pool: retention, heap_estimate: heap, cold_view_restores: coldRestores }, null, 2)}</pre>}
    <small>Controlled workload comparisons and instrumentation-overhead validation are still pending. This panel does not publish or cut releases.</small>
  </section>;
}
