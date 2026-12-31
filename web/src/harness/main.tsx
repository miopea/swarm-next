import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

// The app's fonts and terminal stylesheet, in src/main.tsx's order, so the
// components render here as they do in the app. Without them every capture fell
// back to a system font and an unstyled terminal (harnessEntry.test.ts).
import "@fontsource-variable/atkinson-hyperlegible-mono";
import "@fontsource-variable/atkinson-hyperlegible-next";
import "@xterm/xterm/css/xterm.css";
import "../styles.css";
import { FIXTURE_LIFTED, FIXTURE_ORDERS, hiveFixture } from "./hiveFixture";
import { FixtureWebSocket, fixtureTranscript } from "./terminalFixture";
import { SURFACES } from "./surfaces";
import { supportFixtureResponse } from "./SupportFeedbackFixture";
import { taskPreviewFixtureResponse } from "./TaskPreviewFixture";
import { sessionRecoveryResponse } from "./SessionRecoveryFixture";
import type { PresentationPreferences, Task, TaskState } from "../api";

/**
 * A place to LOOK at the interface, with no Hive and no credential.
 *
 * WHY THIS EXISTS. Three UI changes shipped on 2026-08-28 and each handed back
 * the same acceptance line unmet — nobody had seen a roster of 23 bees, nobody
 * knew whether a 64px control was thumb-reachable, and "checked at a narrow
 * width" was declared undone on a task that was entirely about how a page
 * reads. Not because the tooling was missing: seeing the running app needs a
 * sign-in, and an agent will not put the operator token into a login form.
 *
 * So this renders the REAL components against fixture props. Nothing here
 * fetches, authenticates or touches a Hive. Open one surface at a time with
 * ?surface=<id>, which is how a browser can be pointed at exactly one thing.
 *
 * NOTHING REACHES THE NETWORK. Components that read for themselves are the
 * norm, not the exception, and each one that fails a fetch paints its own
 * "could not be refreshed" banner over whatever is being looked at. Handing
 * every such component a loader prop was tried and is the wrong shape: it caps
 * the fetches that exist today and every one added later escapes, which is the
 * same trap the enumerated CSS measure fell into. The network is the boundary,
 * so the network is what gets stubbed — once, here, for everything.
 *
 * IT IS NOT A TEST AND DOES NOT ASSERT. There are no baselines on purpose:
 * a screenshot diff fails on every legitimate change, and this repo had three
 * legitimate changes in one evening. A check that cries wolf gets ignored,
 * which is worse than no check. This is for looking before claiming.
 */
/**
 * Every API call answers empty, and none of them reach a Hive.
 *
 * An empty list is the right default: it is what a component sees on a Hive
 * with nothing in it, so it renders the state the fixture asked for rather than
 * an error about a server that was never there. Anything a surface genuinely
 * needs comes from its fixture props, not from here.
 */
const originalFetch = globalThis.fetch;
const presentationFixtures = new Map<string, PresentationPreferences>();
const json = (body: unknown) =>
  new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } });

// Explicit fictional clipboard failure; never used by the shipped application.
if (new URLSearchParams(location.search).get("clipboard") === "unavailable") {
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: {
    writeText: async () => { throw new Error("Fictional clipboard refusal"); },
  } });
}

globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  // /health is not under /api, and letting it fall through to the dev server
  // returned 500 — which the app reads as "Runtime unavailable" and refuses to
  // render anything useful behind.
  if (!url.startsWith("/api/") && !url.includes("/api/v1/") && !url.endsWith("/health")) {
    return originalFetch(input as RequestInfo, init);
  }
  // A handful of endpoints answer with fixtures rather than nothing, which is
  // what lets the WHOLE APP mount here instead of a single card. Everything
  // else keeps answering empty.
  const path = url.split("?")[0];
  const presentationDevice = /^\/api\/v1\/preferences\/presentation\/(desktop|mobile)$/.exec(path)?.[1] as "desktop" | "mobile" | undefined;
  if (presentationDevice) {
    const current = presentationFixtures.get(presentationDevice) ?? {
      device_class: presentationDevice, configured: true, terminal_keys_visible: true,
      color_theme: new URLSearchParams(location.search).get("theme") === "dark" ? "dark" : "light",
    };
    const next = init?.method === "PUT" && typeof init.body === "string"
      ? { ...current, ...JSON.parse(init.body), configured: true } : current;
    presentationFixtures.set(presentationDevice, next);
    return json(next);
  }
  if (/^\/api\/v1\/workers\/[^/]+\/latest$/.test(path)) {
    const at = Math.floor(Date.now() / 1000);
    return json({ active_since: at - 42 * 60, finished: 5, update: { at: at - 6 * 60, task_id: "fictional", task_title: "Fictional task", note: "Tests pass. Opening the pull request now." } });
  }
  // The lifecycle's moves, as the server serves them (ADR 0239).
  if (path === "/api/v1/tasks/moves") {
    return json({
      moves: {
        draft: ["ready", "blocked", "abandoned"], ready: ["active", "blocked", "abandoned"], active: ["ready", "blocked", "review", "abandoned"],
        blocked: ["ready", "active", "completed", "abandoned"], review: ["ready", "active", "awaiting_release", "completed", "abandoned"],
        awaiting_release: ["active", "completed", "abandoned"], completed: [], abandoned: [],
      },
      wait_seconds: { min: 3_600, max: 30 * 86_400 },
    });
  }
  if (path === "/api/v1/feedback/reports" && new URLSearchParams(location.search).get("savedReports") === "sample") {
    return json([{ id: "fictional-saved-report", expectation: "Keep the selected worker visible.", observation: "Fictional terminal redraw report", created_at: 1789027200,
      diagnostic_bundle: JSON.stringify({ fictional: true, captured_version: "fixture-original-build", note: "Original saved evidence, not regenerated metrics." }, null, 2), attachment_name: null }]);
  }
  if (new URLSearchParams(window.location.search).get("prerequisiteSave") === "held"
    && /^\/api\/v1\/tasks\/[^/]+\/prerequisites$/.test(path) && init?.method === "POST") {
    return new Promise((_resolve, reject) => {
      const abort = () => reject(new DOMException("Fictional prerequisite wait cancelled", "AbortError"));
      if (init.signal?.aborted) abort();
      else init.signal?.addEventListener("abort", abort, { once: true });
    });
  }
  // The board's Lift button (ADR 0288) lifts the fixture's order until the
  // page reloads. Nothing is saved.
  const lift = /^\/api\/v1\/operator-orders\/([^/]+)\/lift$/.exec(path);
  if (lift && init?.method === "POST") {
    const order = FIXTURE_ORDERS.find((candidate) => candidate.id === decodeURIComponent(lift[1]));
    if (order) {
      FIXTURE_LIFTED.set(order.id, Math.floor(Date.now() / 1000));
      return json({ ...order, lifted_at: FIXTURE_LIFTED.get(order.id) });
    }
  }
  // The engine card's switch (ADR 0156) echoes what it was set to.
  if (path === "/api/v1/runtime/worker-engine-auto-update" && init?.method === "PUT" && typeof init.body === "string") {
    return json(JSON.parse(init.body));
  }
  // A move or a wait change from the task view (ADR 0239) lands on the
  // fixture's own task, so the dialog can be seen after a change as well as
  // before it. The wait is the note's text only: parsing it is the store's.
  const taskChange = /^\/api\/v1\/tasks\/([^/]+)\/(state|wait)$/.exec(path);
  if (taskChange && (init?.method === "PATCH" || init?.method === "PUT") && typeof init.body === "string") {
    const tasks = hiveFixture("/api/v1/tasks", new URLSearchParams(url.split("?")[1] ?? "")) as Task[];
    const task = tasks.find((candidate) => candidate.id === decodeURIComponent(taskChange[1]));
    const body = JSON.parse(init.body) as { state?: TaskState; note: string };
    if (task) return json(body.state ? { ...task, state: body.state, lane: undefined, wait: null, blocked_until: null } : { ...task, blocked_note: body.note });
  }
  const recovery = sessionRecoveryResponse(path);
  if (recovery) return recovery;
  const preview = taskPreviewFixtureResponse(path, init);
  if (preview) return preview;
  const support = supportFixtureResponse(path, init);
  if (support) return support;
  const served = hiveFixture(path, new URLSearchParams(url.split("?")[1] ?? ""));
  return served === undefined ? json([]) : json(served);
}) as typeof fetch;

/**
 * A socket is network, so it is stubbed where the network is stubbed.
 *
 * Without this the Workers screen renders an empty black canvas: the terminal
 * asks for an attach grant, dials a WebSocket, and nothing answers. The
 * fixture socket plays an invented session instead — which is the ONLY way a
 * terminal can be photographed at all, because a canvas cannot be scrubbed
 * after the fact the way the DOM can.
 */
const passiveTerminal = new URLSearchParams(window.location.search).get("terminalControl") === "elsewhere";
const snapshotText = fixtureTranscript(new URLSearchParams(window.location.search).get("history") === "large");
globalThis.WebSocket = class extends FixtureWebSocket {
  constructor(url: string, protocols: string[] = []) { super(url, protocols, !passiveTerminal, snapshotText); }
} as unknown as typeof WebSocket;

/**
 * The terminal draws with WebGL when it can, and a WebGL canvas photographs
 * BLANK. Not empty — blank: xterm's buffer held all 35 lines and reported them,
 * aria-busy was down, the canvas was visible at full opacity, and the capture
 * still came back as an unbroken dark rectangle. A screenshot that looks like a
 * dead terminal while the terminal is fine is exactly the kind of evidence that
 * gets believed.
 *
 * XtermSurface already falls back to the DOM renderer when WebGL2 is missing —
 * that path exists for headless environments and GPU denylists. Denying WebGL2
 * here takes it deliberately, so the glyphs are real DOM text that any browser
 * on any machine renders identically. Slower, and nothing here is racing.
 */
const originalGetContext = HTMLCanvasElement.prototype.getContext;
// Explicit opt-in for actual GPU lifecycle checks; photographic fixtures keep
// their deterministic DOM fallback. This entry is never used by the live app.
const allowFixtureGpu = new URLSearchParams(window.location.search).get("gpu") === "enabled";
HTMLCanvasElement.prototype.getContext = function getContext(
  this: HTMLCanvasElement,
  contextId: string,
  ...rest: unknown[]
) {
  if (!allowFixtureGpu && (contextId === "webgl2" || contextId === "webgl" || contextId === "experimental-webgl")) return null;
  return (originalGetContext as (this: HTMLCanvasElement, id: string, ...args: unknown[]) => unknown).call(
    this,
    contextId,
    ...rest,
  );
} as typeof HTMLCanvasElement.prototype.getContext;

const requested = new URLSearchParams(window.location.search).get("surface");
const surface = SURFACES.find((entry) => entry.id === requested);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {surface ? (
      surface.render()
    ) : (
      <main style={{ padding: 24, fontFamily: "system-ui", lineHeight: 1.6 }}>
        <h1>Swarm harness</h1>
        <p>Real components, fixture data, no Hive and no sign-in.</p>
        <ul>
          {SURFACES.map((entry) => (
            <li key={entry.id}>
              <a href={`?surface=${entry.id}`}>{entry.title}</a> — {entry.why}
            </li>
          ))}
        </ul>
      </main>
    )}
  </StrictMode>,
);
