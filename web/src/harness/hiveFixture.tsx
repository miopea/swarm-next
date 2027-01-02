import { demoDecision, demoTasks, demoWorkers } from "./productFixtures";
import { LARGE_BOARD_SHARED, LARGE_BOARD_SHARERS, largeBoardChecks, largeBoardSettled, largeBoardTasks } from "./largeBoardFixture";
import type { TaskActivityPage } from "../api";
import type { CoordinationPassSummary } from "../api/coordinationPasses";
import { fixtureSettingsRestart } from "./SettingsRestartFixture";
import { nextMinor } from "./workspaceVersion";

/**
 * Enough of a Hive for the real App to mount against.
 *
 * WHY THIS EXISTS. A harness surface renders one component, which is right for
 * looking at a card while fixing it and useless as a product screenshot: the
 * picture is a panel on a beige field with no rail, no header and no way to
 * tell what application it belongs to. That mistake reached a public README.
 *
 * Extracting the shell out of App.tsx was the obvious alternative and was
 * measured first: 236 lines of JSX, thirty call sites and thirty-four
 * interpolated identifiers — a sixty-prop refactor of the NAVIGATION, risked on
 * the operator's live control room, to produce three pictures. Not worth it.
 *
 * So the App mounts unchanged and the NETWORK answers with fixtures. Nothing in
 * production learns that a harness exists, and the capture is the real shell
 * because it IS the real shell.
 */
const now = Math.floor(Date.now() / 1000);
/** `?workerLines=all`: Orchard API rests with a dated task, Hedgerow is busy with none Active, and Meadow is busy finishing a Review task. */
const WORKER_LINES_RESTING = "0199aaaa-0000-7000-8000-000000000003";
const WORKER_LINES_BUSY = "0199aaaa-0000-7000-8000-000000000006";
const WORKER_LINES_FINISHING = "0199aaaa-0000-7000-8000-000000000005";

/**
 * The release this checkout is, read from Cargo.toml by vite.harness.config.ts,
 * so the rail's Runtime label and the Updates card name the release a capture
 * was taken from. "1.0.0" only where the harness config did not run.
 */
const VERSION = import.meta.env.VITE_SWARM_HARNESS_VERSION ?? "1.0.0";
const OFFERED_VERSION = nextMinor(VERSION);

/** The fixture orders the board's Lift button lifted, until the page reloads. */
export const FIXTURE_LIFTED = new Map<string, number>();

/** Two invented orders in force, for `?orders=on` (ADR 0288). */
export const FIXTURE_ORDERS = [
  { id: "0199aaaa-0000-7000-8000-0000000000e1", words: "Only main workers tonight", recorded_at: 1789020000, ends_at: 1789063200, source: "board", decision_id: null, lifted_at: null },
  { id: "0199aaaa-0000-7000-8000-0000000000e2", words: "No spare workers until the system is shown to work", kind: "no_spare_workers", recorded_at: 1789023600, ends_at: null, source: "card", decision_id: "0199aaaa-0000-7000-8000-0000000000e3", lifted_at: null },
];

export function hiveFixture(path: string, query = new URLSearchParams()): unknown | undefined {
  if (path === "/api/v1/decisions" && new URLSearchParams(window.location.search).get("decisionHistory") === "1") {
    const decisions = [
      { ...demoDecision, id: "fixture-pending", title: "Fixture decision pending" },
      { ...demoDecision, id: "fixture-answered", title: "Fixture decision answered", state: "resolved", resolution_action: "Fixture answer", resolved_at: now },
      { ...demoDecision, id: "fixture-withdrawn", title: "Fixture decision withdrawn", state: "withdrawn", resolved_at: now },
      { ...demoDecision, id: "fixture-waiting", title: "Fixture decision awaiting explanation", clarification: { next_move: "requester" } },
      // Older than the page holds, so only a history search finds it (ADR 0301).
      ...(query.has("history_matching") ? [{ ...demoDecision, id: "fixture-archived", title: "Fixture decision answered last spring", state: "resolved", resolution_action: "Fixture answer", resolved_at: now - 200 * 86_400 }] : []),
    ];
    // The server's history search, by title alone here.
    const matching = query.get("history_matching")?.toLowerCase();
    return matching ? decisions.filter((decision) => decision.state === "pending" || decision.title.toLowerCase().includes(matching)) : decisions;
  }
  // An empty task/attention board is valid even while terminals are in use.
  if (new URLSearchParams(window.location.search).get("emptyWork") === "1"
    && ["/api/v1/tasks", "/api/v1/decisions"].includes(path)) return [];
  const activityTask = /^\/api\/v1\/tasks\/([^/]+)\/activity$/.exec(path);
  if (activityTask && new URLSearchParams(window.location.search).get("taskHistory") === "paged") {
    const before = Number(query.get("before") ?? 76);
    const limit = Math.min(100, Math.max(1, Number(query.get("limit") ?? 30)));
    const end = Math.min(75, before - 1);
    const start = Math.max(1, end - limit + 1);
    return {
      events: Array.from({ length: Math.max(0, end - start + 1) }, (_, index) => ({
        sequence: start + index, task_id: decodeURIComponent(activityTask[1]),
        kind: "details_updated", from_state: null, to_state: null,
        actor_kind: "worker", actor_id: "demo-worker",
        note: `Fictional handoff ${start + index}: verified the next step with Petal.`,
        occurred_at: now - (75 - start - index) * 60,
      })),
      truncated: start > 1,
    } satisfies TaskActivityPage;
  }
  if (activityTask) return {
    events: [
      { sequence: 1, task_id: decodeURIComponent(activityTask[1]), kind: "created",
        from_state: null, to_state: "draft", actor_kind: "operator", actor_id: null,
        note: "Fictional task created for UI verification.", occurred_at: now - 120 },
      { sequence: 2, task_id: decodeURIComponent(activityTask[1]), kind: "details_updated",
        from_state: null, to_state: null, actor_kind: "worker", actor_id: "demo-worker",
        note: "Fictional handoff recorded. No live task was changed.", occurred_at: now - 60 },
    ],
    truncated: false,
  } satisfies TaskActivityPage;
  if (path === "/api/v1/orchestration/coordinator" && new URLSearchParams(window.location.search).get("startHold") === "1") return {
    completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 1,
    stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 0,
    last_action_at: null, automatic_start_admission: "deferred_advisory", automatic_start_batch_limit: 1,
    held: [{ kind: "wake_not_admitted", subject: "wake:fictional-task", worker_name: "Orchard API",
      reason: "Orchard API is waiting for the machine's memory pressure to ease before it can start.",
      first_observed_at: now, observations: 1 }],
  };
  const cpuOnlyPressure = new URLSearchParams(window.location.search).get("machinePressure") === "cpu-only";
  // Read-later notices (ADR 0209): one unread digest on a task, one read heads-up.
  if (path === "/api/v1/notices") return {
    retention_days: 90, max_retained: 1000, retained_count: 2, unread_count: 1, notices: [
      { id: "00000000-0000-7000-8000-00000000a001", title: "Translation proofing digest: 2 values flagged",
        body: "Two values need a second look before they ship:\n- de: library.issues.pdf reads \"Problem\" where an issue is meant\n- es: help.title is in English\n\nEverything else ships as written.",
        task_id: null, task_title: null, posted_by: "fixture-worker", posted_by_name: "Fictional platform worker",
        posted_at: now - 300, read_at: null },
      { id: "00000000-0000-7000-8000-00000000a002", title: "Heads-up: nightly import ran long",
        body: "It finished, 12 minutes later than usual. Nothing to do.", task_id: null, task_title: null,
        posted_by: "fixture-worker", posted_by_name: "Fictional platform worker", posted_at: now - 7200, read_at: now - 3600 },
    ],
  };
  if (path === "/api/v1/runtime/queen-history") return {
    retention_days: 30, max_retained: 4096, retained_count: 2, records: [
      { run_id: "fixture-run-b", finished_on_build: "1.6.0-dev-fictional-run", trigger: "actionable_work", requested_at: now-400, delivered_at: now-396,
        finished_at: now-120, attempts: 1, initial_actionable_count: 1, requested_outcome: "completed", accepted_outcome: "completed",
        compaction: { sent_at: now-110, before_tokens: 312004, compacted_at: null, after_tokens: null, duration_ms: null } },
      { run_id: "fixture-run-a", finished_on_build: "1.6.0-dev-fictional-run", trigger: "actionable_work", requested_at: now-900, delivered_at: now-895,
        finished_at: now-600, attempts: 1, initial_actionable_count: 3, requested_outcome: "completed", accepted_outcome: "completed",
        compaction: { sent_at: now-590, before_tokens: 331502, compacted_at: now-520, after_tokens: 41230, duration_ms: 70400 } },
    ],
    review_returns: { retention_days: 30, max_retained: 4096, retained_count: 200, records: [
      { request_id: "fixture-return-a", returned_on_build: "1.6.0-dev-fictional-review", returned_at: now-120, answered_at: now-60 },
      { request_id: "fixture-return-b", returned_on_build: "1.6.0-dev-fictional-review", returned_at: now-90, answered_at: null },
    ] },
  };
  // Coordination pass timing (ADR 0204); synthetic, and kept in memory on a real Hive.
  if (path === "/api/v1/runtime/coordination-passes") return {
    window_seconds: 3600, capacity: 2048, oldest_at: now - 3000,
    kinds: [
      { kind: "tick", passes: 120, coalesced: 0, p50_ms: 12, p90_ms: 40, max_ms: 180, total_ms: 2400 },
      { kind: "after_change", passes: 30, coalesced: 12, p50_ms: 15, p90_ms: 55, max_ms: 90, total_ms: 600 },
    ],
  } satisfies CoordinationPassSummary;
  if (path === "/api/v1/diagnostics/browser-evidence") {
    const empty = { count: 0, total_ms: 0, max_ms: 0 };
    return ["1.4.1-dev-synthetic-a", "1.4.1-dev-synthetic-b"].map((build, index) => ({
      capture_id: `00000000-0000-0000-0000-00000000000${index + 1}`, build,
      hour: Math.floor(now / 3600) * 3600 - index * 3600, revision: 1,
      // The newer build has a histogram (ADR 0207); the older one predates them.
      route: { count: 10, total_ms: 200 + index * 100, max_ms: 70,
        ...(index === 0 ? { buckets: [0, 2, 5, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] } : {}) },
      long_task: empty, interaction: empty, terminal_render: empty, terminal_reconnect: empty,
      terminal_grant: empty, terminal_socket: empty, terminal_restore: empty,
    }));
  }
  // ?checkGate=locked is a member whose Apiary sets the check gate (ADR 0115).
  if (path === "/api/v1/runtime/check-gate") {
    const locked = new URLSearchParams(window.location.search).get("checkGate") === "locked";
    return { level: "require", set_by_apiary: locked ? "require" : null };
  }
  // ?terminalHistory=locked is a member whose Apiary sets retention, and whose
  // host has not taken it yet (ADR 0118).
  if (path === "/api/v1/runtime/terminal-history") {
    const locked = new URLSearchParams(window.location.search).get("terminalHistory") === "locked";
    return locked
      ? { days: 3, set_by_apiary: 3, host: "awaiting_engine_update", host_max_age_seconds: null }
      : { days: 14, set_by_apiary: null, host: "in_effect", host_max_age_seconds: 14 * 86_400 };
  }
  // ?remoteControl=on is a Hive whose workers connect to Remote Control (ADR 0122).
  if (path === "/api/v1/runtime/worker-remote-control") {
    return { enabled: new URLSearchParams(window.location.search).get("remoteControl") === "on" };
  }
  // The workers started before a setting changed (ADR 0132).
  if (path === "/api/v1/runtime/settings-restart") return fixtureSettingsRestart();
  // ?orders=on is a Hive with two of the operator's orders in force, one of
  // them held to spare workers (ADR 0288). Without it the board has none.
  if (path === "/api/v1/operator-orders") {
    const shown = query.get("orders") === "on" || new URLSearchParams(window.location.search).get("orders") === "on" ? FIXTURE_ORDERS : [];
    return {
      in_force: shown.filter((order) => !FIXTURE_LIFTED.has(order.id)),
      ended: shown.filter((order) => FIXTURE_LIFTED.has(order.id)).map((order) => ({ ...order, lifted_at: FIXTURE_LIFTED.get(order.id) })),
      next_morning: null,
      morning_label: null,
    };
  }
  // The defaults the operator chose for spare workers (ADR 0250).
  if (path === "/api/v1/runtime/spare-workers") {
    return { run_below_percent: 70, stand_down_above_percent: 85 };
  }
  // ?queenReleases=on is a Hive where Queen's review releases code (ADR 0131).
  if (path === "/api/v1/runtime/queen-releases") {
    return { enabled: new URLSearchParams(window.location.search).get("queenReleases") === "on" };
  }
  // ?queenGrants=on is a Hive whose Queen grants command cards for reviewed work (ADR 0158).
  if (path === "/api/v1/runtime/queen-grants") {
    return { enabled: new URLSearchParams(window.location.search).get("queenGrants") === "on" };
  }
  // Swarm's own skills (ADR 0191). ?swarmSkills=off has the operator's
  // checkpoint turned off.
  if (path === "/api/v1/runtime/worker-skills") {
    const checkpoint = new URLSearchParams(window.location.search).get("swarmSkills") !== "off";
    return { skills: [
      { name: "task", summary: "Files work raised in the middle of other work to the board as a draft, so the ask survives and the current work carries on.", roles: ["queen", "worker"], enabled: true },
      { name: "swarm-checkpoint", summary: "Runs the project's checks, then commits only what the worker changed, or commits nothing and says what failed.", roles: ["worker"], enabled: checkpoint },
      { name: "coordinate", summary: "Queen's procedures for triaging, routing and recovering work when she is not in a review, the same ones each review's prompt carries.", roles: ["queen"], enabled: true },
      { name: "verify-premise", summary: "Checks a task's claims against live state before building, so work already done or resting on something no longer true is found in minutes.", roles: ["worker"], enabled: true },
      { name: "decisions", summary: "Writes decision requests whose every option can be defended, and cites a decision only for what the operator decided.", roles: ["queen", "worker"], enabled: true },
      { name: "report-a-finding", summary: "Makes a reported finding checkable by its reader, and rules out the ways a session's own view fakes an absence.", roles: ["queen", "worker"], enabled: true },
    ] };
  }
  // ?promptPasses=on is a Hive where read-only commands pass unasked (ADR 0276).
  if (path === "/api/v1/runtime/prompt-passes") {
    const on = new URLSearchParams(window.location.search).get("promptPasses") === "on";
    return { read_only_commands: { enabled: on, passed_in_7_days: on ? 23 : 0 } };
  }
  // ?taskReads=on is a Hive whose workers read production for their task unasked (ADR 0146).
  if (path === "/api/v1/runtime/task-reads") {
    return { enabled: new URLSearchParams(window.location.search).get("taskReads") === "on" };
  }
  // ?workerModel=locked is a member whose Apiary sets the worker model (ADR 0116).
  if (path === "/api/v1/runtime/worker-model") {
    const locked = new URLSearchParams(window.location.search).get("workerModel") === "locked";
    return { model: "sonnet", set_by_apiary: locked ? "sonnet" : null, workers_short: 3 };
  }
  // The board's review task failed CI, and its independent check went stale
  // when a fix followed it; anything else waiting on review passed both
  // (ADRs 0115 and 0171). ?independentCheck=checked shows that task's check
  // current instead, with a partial verdict, and =unreadable shows a check
  // the Hive could not read. The review task also touched a path it must
  // not touch; the others stayed within theirs (ADR 0172). ?scope=unreadable
  // shows that task's patterns as ones the Hive could not read, and
  // =notCompared as patterns with no recorded commits to compare.
  if (path.startsWith("/api/v1/tasks/") && path.endsWith("/ci")) {
    const failed = path.includes("0199bbbb-0000-7000-8000-000000000004");
    const shown = new URLSearchParams(window.location.search).get("independentCheck");
    const current = shown === "checked";
    return {
      level: "require",
      recorded_commits: 2,
      observation: failed
        ? { commits: "4f2a9c1e,8b7d6e5f", judged: ["8b7d6e5f3a2c1b0e"], outcome: "failed", failing: ["rust", "web"], observed_at: now - 120 }
        : { commits: "1a2b3c4d", judged: ["1a2b3c4d5e6f7a8b"], outcome: "passed", observed_at: now - 600 },
      independent_check: failed && shown === "unreadable"
        ? { state: "unreadable", why: "integrity failure: unknown independent check verdict maybe" }
        : failed && current
        ? { state: "checked", head: "8b7d6e5f3a2c1b0e", verdict: "partial", ran: "npm test (exit 0)", findings: "upload.ts:88 retries without the attachment id.", recorded_at: now - 60 }
        : failed
        ? { state: "stale", head: "4f2a9c1e7d6b5a49", verdict: "partial", recorded_at: now - 900, since: ["8b7d6e5f3a2c1b0e"] }
        : { state: "checked", head: "1a2b3c4d5e6f7a8b", verdict: "pass", ran: "sh scripts/verify.sh all (exit 0)", findings: "", recorded_at: now - 700 },
      must_not_touch: failed && new URLSearchParams(window.location.search).get("scope") === "unreadable"
        ? { state: "unreadable", why: "integrity failure: must-not-touch patterns are not a list" }
        : failed && new URLSearchParams(window.location.search).get("scope") === "notCompared"
        ? { patterns: ["src/billing/**", "migrations/**"], commits_compared: 0, commits_not_compared: 0, crossings: [], more_commits: 0 }
        : failed && new URLSearchParams(window.location.search).get("scope") === "unread"
        ? { patterns: ["src/billing/**", "migrations/**"], commits_compared: 1, commits_not_compared: 1, crossings: [], more_commits: 0 }
        : failed
        ? { patterns: ["src/billing/**", "migrations/**"], commits_compared: 2, commits_not_compared: 0, crossings: [{ commit: "8b7d6e5f3a2c1b0e", paths: [{ path: "migrations/0042_upload_retries.sql", pattern: "migrations/**" }], more_paths: 0 }], more_commits: 0 }
        : { patterns: ["migrations/**"], commits_compared: 1, commits_not_compared: 0, crossings: [], more_commits: 0 },
    };
  }
  // The operator's presence, which the header chip and the phone's System panel
  // name. ?presence=night_watch is a Night Watch set by hand, =away is
  // Reachable after the computer locked, and otherwise the Hive is At Hive.
  if (path === "/api/v1/presence" || path.startsWith("/api/v1/presence/devices/")) {
    const presence = new URLSearchParams(window.location.search).get("presence");
    if (presence === "night_watch") return { mode: "night_watch", manual_mode: "night_watch", source: "manual" };
    if (presence === "away") return { mode: "away", manual_mode: null, source: "screen_locked" };
    return { mode: "at_hive", manual_mode: null, source: "active_device" };
  }
  if (path === "/api/v1/presence/night-watch") {
    // ?apiaryHours=1 is a member whose Apiary sets its hours; =nozone is one
    // that has never chosen a time zone to run them in (ADR 0113).
    const apiaryHours = new URLSearchParams(window.location.search).get("apiaryHours");
    const required = { start_minute: 1320, end_minute: 420 };
    if (apiaryHours === "nozone") return { set_by_apiary: required };
    if (apiaryHours === "1") return { enabled: true, timezone: "America/New_York", ...required, set_by_apiary: required };
    return { enabled: false, timezone: "America/New_York", start_minute: 1320, end_minute: 420, set_by_apiary: null };
  }
  // A terminal attachment asks for a grant at a per-session path, so it cannot
  // be an arm of the switch below. The grant is a fiction like everything else
  // here: FixtureWebSocket never dials the websocket_path it names.
  if (path.startsWith("/api/v1/terminal/sessions/") && path.endsWith("/attach-grants")) {
    return {
      grant: "harness-grant",
      protocol: "swarm-terminal.v4",
      websocket_path: "/api/v1/terminal/attach",
      expires_in_ms: 60_000,
    };
  }
  // ?updates=pending: a worker engine update and an App and API build both
  // waiting on the operator, as the Keeper on 2026-10-12 had them for hours.
  const updatesPending = new URLSearchParams(window.location.search).get("updates") === "pending";
  switch (path) {
    case "/health":
      return { status: "ok", version: VERSION, degraded: [], ...(updatesPending ? { worker_engine_build_id: "engine-new" } : {}) };
    case "/api/v1/runtime/terminal-host":
      return updatesPending
        ? { type: "host_status", status: { protocol_version: 17, host_version: VERSION, host_build_id: "engine-old", draining: false, running_sessions: 8, retained_sessions: 8 } }
        : undefined;
    case "/api/v1/runtime/development":
      return updatesPending
        ? { enabled: true, version: VERSION, state: "idle", reload_available: true, deployed_source_revision: "e46308f51643", source_revision: "f15be478a2c1", source_dirty: false, deployed_source_published: true }
        : undefined;
    // Answering this at all is what unlocks the app: App.tsx restores a browser
    // session before it will render anything but the token form.
    case "/api/v1/auth/session":
      return { authenticated: true };
    case "/api/v1/hive":
      // ?apiary=keeper: this Hive keeps an invented Apiary, which is what puts
      // Apiary among the screens Settings opens.
      if (new URLSearchParams(window.location.search).get("apiary") === "keeper") return {
        operator: { id: "demo-operator", display_name: "You" },
        hive: { id: "demo-hive", name: "Orchard", operator_id: "demo-operator", apiary_id: "demo-apiary" },
        apiary_context: { mode: "federated", local_role: "keeper", apiary: { id: "demo-apiary", name: "Fictional Orchard Apiary", keeper_operator_id: "demo-operator", shared_work_backend: "native" } },
      };
      return {
        operator: { id: "demo-operator", display_name: "You" },
        hive: { id: "demo-hive", name: "Orchard", operator_id: "demo-operator", apiary_id: null },
      };
    // The Updates card as a Hive on the newest release sees it, with automatic
    // install on: the state the operator photographed with a button off the card.
    case "/api/v1/runtime/release": {
      // ?release=protocol offers a release that changes the engine protocol,
      // which the operator accepts and which installs the app first (ADR 0157).
      const protocolOffer = new URLSearchParams(window.location.search).get("release") === "protocol";
      // With it, ?swap=rest is a downloaded release that swaps the engine by
      // itself once every worker rests, ?swap=prepared the same once prepared,
      // and ?swap=attempted one whose swap did not finish (ADR 0169).
      const swap = protocolOffer ? new URLSearchParams(window.location.search).get("swap") : null;
      return {
        available: true,
        mode: "daily",
        auto_install: new URLSearchParams(window.location.search).get("autoInstall") !== "off",
        // ?apiaryRequires=autoInstall shows the card as a Hive whose Apiary locks it.
        auto_install_required_by_apiary: new URLSearchParams(window.location.search).get("apiaryRequires") === "autoInstall",
        current_version: VERSION,
        development_build: false,
        last_checked_at: now - 600,
        last_outcome: protocolOffer ? "offered" : "current",
        offer: protocolOffer ? {
          version: OFFERED_VERSION,
          protocol: "18",
          artifact_url: `https://releases.example.invalid/swarm-${OFFERED_VERSION}-linux-x86_64.tar.gz`,
          artifact_sha256: "0".repeat(64),
          artifact_bytes: 41_000_000,
          worker_engine_build_id: "1".repeat(64),
          notes_url: null,
        } : null,
        upgrade_available: protocolOffer,
        carries_new_worker_engine: protocolOffer,
        carries_protocol_change: protocolOffer,
        engine_swap: swap === "attempted" ? "attempted" : swap ? "waits_for_rest" : protocolOffer ? "waits_for_press" : null,
        commits_ahead_of_release: null,
        downloaded_version: swap ? OFFERED_VERSION : null,
        apply_state: swap === "prepared" || swap === "attempted" ? "deferred" : null,
        apply_reason: null,
        apply_step: null,
        apply_detail: null,
        apply_changed: null,
      };
    }
    case "/api/v1/workers":
      // A briefing Swarm could not confirm, which puts its warning in the
      // phone header beside the worker switcher.
      if (new URLSearchParams(window.location.search).get("briefing") === "unconfirmed") {
        return demoWorkers.map((worker) => ({ ...worker, unconfirmed_delivery: true }));
      }
      // Every line under a worker's name (ADR 0220): one resting with a task
      // that comes back by itself, one busy with no task Active, and one busy
      // finishing Review work that waits on it.
      if (new URLSearchParams(window.location.search).get("workerLines") === "all") {
        return demoWorkers.map((worker) => worker.id === WORKER_LINES_RESTING ? { ...worker, running: true, attention_state: "resting" as const }
          : worker.id === WORKER_LINES_BUSY || worker.id === WORKER_LINES_FINISHING ? { ...worker, running: true, attention_state: "buzzing" as const, turn_failure: undefined, permission_prompt: undefined }
          : worker);
      }
      // Two workers of one repository, which show its shared Ready number.
      // With keptOut=1 the second is kept out of shared work (ADR 0330), and
      // says so in place of the number on the rail and in the phone list.
      // With fable=1 the first replies on a costly model (ADR 0334).
      if (new URLSearchParams(window.location.search).get("board") === "large") {
        const keptOut = new URLSearchParams(window.location.search).get("keptOut") === "1" ? LARGE_BOARD_SHARERS[1] : null;
        const fable = new URLSearchParams(window.location.search).get("fable") === "1" ? LARGE_BOARD_SHARERS[0] : null;
        return demoWorkers.map((worker) => LARGE_BOARD_SHARERS.includes(worker.id)
          ? { ...worker, shared_repository: LARGE_BOARD_SHARED, ...(worker.id === keptOut ? { no_shared_work: true } : {}), ...(worker.id === fable ? { reply_model: "claude-fable-5-2" } : {}) } : worker);
      }
      return demoWorkers;
    // Transcribed from the real measurement that prompted this panel
    // (2026-09-14, 7-day window), not invented: Queen at a third of everything,
    // a 98-99% cache hit rate, and cache reads dwarfing everything else. A
    // fixture with tidy round numbers would render a panel nobody has seen.
    case "/api/v1/usage":
      return usageFixture();
    // The plan's usage beside the heading (ADR 0238). By default the shape
    // measured on an Ultra plan, which has no five-hour window; ?plan=five adds
    // one near its limit, and ?plan=none is a Hive no worker has read it on.
    case "/api/v1/usage/plan": {
      const plan = new URLSearchParams(window.location.search).get("plan");
      if (plan === "none") return { reading: null };
      return { reading: {
        read_at: now - 180,
        seven_day: { used_percent: 19, resets_at: now + 6 * 86_400 + 3_600 },
        ...(plan === "five" ? { five_hour: { used_percent: 91, resets_at: now + 7_800 } } : {}),
        account: "you@example.com",
        plan: plan === "five" ? "Max" : "Ultra",
      }, outlook: {
        seven_day: { state: "lasts_until_reset", points_per_hour: 0.5, over_seconds: 18_000 },
        ...(plan === "five" ? { five_hour: { state: "runs_out", at: now + 1_900, points_per_hour: 17.5, over_seconds: 3_600 } } : {}),
      } };
    }
    // Its use over time (ADR 0365), with a night nobody read and, by default,
    // a week that runs out. ?plan=none is a Hive with no reading.
    case "/api/v1/usage/plan/history": {
      const plan = new URLSearchParams(window.location.search).get("plan");
      if (plan === "none") return {};
      const hour = Math.floor(now / 3600) * 3600;
      const week = [3, 1.2, 0, 0.4, 0.4, 0.4, 0.4, 0.4, 0.4, 2, 4.1, 3.3, 5, 2.6, 1, 2.2, 3.9, 2.4, 2, 1, 0, 0.3, 0.3, 0.3, 0.3, 0.3, 1.8, 3, 4, 2.7, 2.1, 3.4, 2.5, 1.1];
      const hours = week.map((points, index) => ({ starts_at: hour - (week.length - 1 - index) * 3600, points, spread: points > 0 && points < 0.5 }));
      return {
        seven_day: { used_percent: 86, read_at: now - 180, resets_at: hour + 5 * 86_400, recorded_from: hours[0].starts_at + 900,
          outlook: { state: "runs_out", at: now + 6.2 * 3600, points_per_hour: 2.3, over_seconds: 18_000 }, hours },
        ...(plan === "five" ? { five_hour: { used_percent: 91, read_at: now - 180, resets_at: now + 7_800, recorded_from: now - 10_200,
          outlook: { state: "lasts_until_reset", points_per_hour: 3, over_seconds: 3_600 },
          hours: [41, 30, 20].map((points, index) => ({ starts_at: hour - (2 - index) * 3600, points, spread: false })) } } : {}),
      };
    }
    case "/api/v1/workers/conversations":
      return { workers: new URLSearchParams(window.location.search).get("history") === "unknown"
        ? [{ worker_id: "demo-history-worker", name: "Petal", freshness: { state: "unknown", reason: "No readable conversation entry in this synthetic workspace" } }]
        : [] };
    // The lifecycle's moves (ADR 0239), as the API serves them from
    // TaskState::moves.
    case "/api/v1/tasks/moves":
      return {
        moves: {
          draft: ["ready", "blocked", "abandoned"],
          ready: ["active", "blocked", "abandoned"],
          active: ["ready", "blocked", "review", "abandoned"],
          blocked: ["ready", "active", "completed", "abandoned"],
          review: ["ready", "active", "awaiting_release", "completed", "abandoned"],
          awaiting_release: ["active", "completed", "abandoned"],
          completed: [],
          abandoned: [],
        },
        wait_seconds: { min: 3_600, max: 30 * 86_400 },
      };
    case "/api/v1/tasks/settled":
      return new URLSearchParams(window.location.search).get("board") === "large" ? largeBoardSettled(now) : [];
    case "/api/v1/checks":
      return new URLSearchParams(window.location.search).get("board") === "large" ? largeBoardChecks(now) : [];
    case "/api/v1/tasks":
      if (new URLSearchParams(window.location.search).get("board") === "large") return largeBoardTasks(now);
      if (new URLSearchParams(window.location.search).get("workerLines") === "all") return [...demoTasks, {
        ...demoTasks[0], id: "0199bbbb-0000-7000-8000-0000000000f1", title: "Read the export timings after the pacing change",
        state: "blocked" as const, lane: "scheduled" as const, blocked_until: now + 2 * 86_400, wait: null,
        assigned_worker_id: WORKER_LINES_RESTING, assigned_session_id: null, position: 900,
      }, {
        ...demoTasks[0], id: "0199bbbb-0000-7000-8000-0000000000f2", title: "Merge the export pacing change on Queen's GO",
        state: "review" as const, lane: undefined, blocked_until: null, wait: null, next_move_owner: "worker" as const,
        assigned_worker_id: WORKER_LINES_FINISHING, assigned_session_id: null, position: 901, updated_at: now,
      }];
      return new URLSearchParams(window.location.search).get("dependencies") === "linked"
        ? demoTasks.map((task, index) => index === 3 ? { ...task, prerequisites: [{
          task_id: task.id, prerequisite_id: demoTasks[2].id, title: demoTasks[2].title,
          state: demoTasks[2].state, assigned_worker_id: demoTasks[2].assigned_worker_id,
          removed: false, reason: "The API task must finish before this view can consume its contract.", created_at: now,
        }] } : task)
        : demoTasks;
    case "/api/v1/decisions":
      // An EMPTY queue is a poor advertisement for the product's main screen:
      // the first capture showed "Nothing needs your attention", which is true
      // and says nothing about what Swarm does.
      return [demoDecision];
    case "/api/v1/terminal/sessions":
      // Enveloped, unlike the bare arrays around it. These two session ids are
      // the ones demoWorkers carries, so the roster shows running workers and
      // the selected one has a terminal to attach.
      return {
        type: "sessions",
        sessions: [
          { session_id: "session-queen", running: true },
          { session_id: "session-web", running: true },
          { session_id: "session-meadow", running: true },
          { session_id: "session-hedgerow", running: true },
        ],
      };
    case "/api/v1/workspaces":
      return [
        { name: "orchard", path: "/home/you/projects/orchard", kind: "repository", configured_worker_id: null },
        { name: "orchard-web", path: "/home/you/projects/orchard-web", kind: "repository", configured_worker_id: demoWorkers[1].id },
      ];
    case "/api/v1/runtime/resources":
      // Normal, so the header carries no pressure badge in a screenshot.
      return {
        daily_backup: (() => {
          const state = new URLSearchParams(window.location.search).get("backupState");
          return state === "failed" || state === "unavailable" ? { state }
            : state === "ready" ? { state, snapshot_day: "20260904" } : { state: "not_reported" };
        })(),
        sampled_at: now,
        policy: { mode: "observe_only", advisory_percent: 85, critical_percent: 95 },
        api: { resident_memory_bytes: 92 * 1024 * 1024, pressure: "normal" },
        terminal_host: { resident_memory_bytes: 48 * 1024 * 1024, pressure: "normal" },
        machine: {
          memory_total_bytes: 32 * 1024 ** 3,
          memory_available_bytes: 20 * 1024 ** 3,
          memory_used_percent: 37,
          swap_total_bytes: 8 * 1024 ** 3,
          swap_used_bytes: 0,
          swap_used_percent: 0,
          load_average: cpuOnlyPressure ? [18, 8, 4] : [0.9, 0.8, 0.7],
          logical_cpus: 8,
          memory_pressure_avg10: 0,
          cpu_pressure_avg10: cpuOnlyPressure ? 65 : 0.4,
          io_pressure_avg10: 0,
          memory_pressure: "normal",
          memory_stall_pressure: "normal",
          pressure: cpuOnlyPressure ? "critical" : "normal",
        },
      };
    default:
      return undefined;
  }
}


/**
 * The operator's own 7-day figures, so the panel can be looked at against the
 * shape it was built for: one worker taking a third, a very high cache hit rate,
 * and cache reads as the overwhelming majority of the burn.
 */
function usageFixture() {
  const day = (offset: number) =>
    new Date(Date.now() - offset * 86_400_000).toISOString().slice(0, 10);
  const workspaces = [
    { workspace: "/home/you/projects/queen", workers: ["Queen"], weighted: 763_000_000, previous: 675_000_000, messages: 13_999 },
    { workspace: "/home/you/projects/sculpt-studio", workers: ["Sculpt Studio"], weighted: 248_000_000, previous: 70_000_000, messages: 4_248 },
    { workspace: "/home/you/projects/orchard", workers: ["Orchard Web", "Orchard Web · Codex"], weighted: 239_000_000, previous: 290_000_000, messages: 4_463 },
    { workspace: "/home/you/projects/orchard-api", workers: ["Orchard API"], weighted: 205_000_000, previous: 286_000_000, messages: 3_560 },
    { workspace: "/home/you/projects/field-notes", workers: ["Field Notes"], weighted: 175_000_000, previous: 3_000_000, messages: 2_101 },
  ];
  return {
    days: 7,
    last_scan_at: Math.floor(Date.now() / 1000) - 240,
    scanning: false,
    by_workspace: workspaces.map((entry) => ({
      workspace: entry.workspace,
      workers: entry.workers,
      // Cache reads are ~99% of the raw tokens, which is the point of the
      // cached/uncached breakdown.
      input_tokens: Math.round(entry.weighted / 60_000),
      cache_write_tokens: Math.round(entry.weighted / 60),
      cache_read_tokens: Math.round(entry.weighted * 9.2),
      output_tokens: Math.round(entry.weighted / 140),
      messages: entry.messages,
      weighted: entry.weighted,
      weighted_previous: entry.previous,
    })),
    by_day: [6, 5, 4, 3, 2, 1, 0].map((offset, index) => {
      const weighted = [240_580_000, 327_370_000, 357_010_000, 394_620_000, 267_400_000, 318_590_000, 306_660_000][index];
      return {
        day: day(offset),
        input_tokens: Math.round(weighted / 30_000),
        cache_write_tokens: Math.round(weighted / 10),
        cache_read_tokens: Math.round(weighted * 8.2),
        output_tokens: Math.round(weighted / 70),
        weighted,
      };
    }),
    total_weighted: 2_212_000_000,
    total_weighted_previous: 2_325_000_000,
  };
}
