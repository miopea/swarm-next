import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

vi.mock("./terminal/XtermSurface", () => ({ XtermSurface: class {} }));
vi.mock("./terminal/TerminalView", () => ({ default: ({ session, onRefresh }: { session?: { session_id: string }; onRefresh?: () => void }) => <div data-testid="terminal-view" data-session-id={session?.session_id}>Terminal ready<button onClick={onRefresh}>Fixture reload terminal</button></div> }));
vi.mock("./presence/PresenceController", () => ({
  deviceClass: () => "desktop",
  presenceDeviceId: () => "019fedfc-1c30-70e1-a5e2-9a3c94268093",
  PresenceController: class {
    setPresence() {}
    start() {}
    stop() {}
    async enableLockDetection() { return false; }
  },
}));

vi.mock("./notifications/NotificationController", () => ({
  NotificationController: class {
    async start() {}
    stop() {}
    async enable() { return true; }
    async disable() {}
    async changePolicy() {}
    async test() {}
  },
}));
import { App, shouldFocusTerminalInput } from "./App";
import { terminalWorkspace } from "./terminal/TerminalWorkspace";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  terminalWorkspace.logout();
  window.sessionStorage.clear();
  window.localStorage.clear();
  window.history.replaceState({}, "", "/");
  delete document.documentElement.dataset.theme;
  document.documentElement.style.colorScheme = "";
  vi.unstubAllGlobals();
});

/** The header's rarely used tools are behind its Menu button (ADR 0356). */
function pressMenu(item: string) {
  fireEvent.click(screen.getByRole("button", { name: "Menu" }));
  fireEvent.click(within(screen.getByRole("menu", { name: "Menu" })).getByRole("menuitem", { name: item }));
}

test("applies and remembers the selected color theme", async () => {
  window.localStorage.setItem("swarm-next.color-theme.v1", "dark");
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(ok({ status: "ok", version: "0.1.0" })));

  render(<App />);

  expect(document.documentElement).toHaveAttribute("data-theme", "dark");
  pressMenu("Light theme");
  expect(document.documentElement).toHaveAttribute("data-theme", "light");
  expect(window.localStorage.getItem("swarm-next.color-theme.v1")).toBe("light");
});

test("Night Watch dresses the Control room corner, and its moon ends one turned on by hand", async () => {
  const boot = bootFetch();
  let manual: string | null = "night_watch";
  let reported = false;
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.includes("/api/v1/control-room/events")) {
      if (reported) return new Promise(() => {});
      reported = true;
      return Promise.resolve(ok({ cursor: 1, reset_required: false, events: [{ sequence: 1, kind: "presence_changed", entity_id: "p1", occurred_at: 1 }] }));
    }
    if (!url.endsWith("/api/v1/presence")) return boot(input);
    if (init?.method === "PUT") manual = null;
    return Promise.resolve(ok({ mode: manual ?? "at_hive", manual_mode: manual, source: manual ? "manual" : "active_device" }));
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  expect(await screen.findByRole("heading", { name: "Night Watch", level: 1 })).toBeVisible();
  await waitFor(() => expect(screen.getByRole("button", { name: "End Night Watch" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "End Night Watch" }));
  expect(await screen.findByRole("heading", { name: "Control room", level: 1 })).toBeVisible();
  expect(screen.queryByRole("button", { name: "End Night Watch" })).not.toBeInTheDocument();
});

test("reports the connected runtime version", async () => {
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => Promise.resolve(
    String(input) === "/health" ? ok({ status: "ok", version: "0.1.0" }) : unauthorized(),
  )));
  render(<App />);
  expect(await screen.findByText("Runtime 0.1.0")).toBeInTheDocument();
  expect(screen.getByText("Unlock this runtime to access tasks and workers.")).toBeInTheDocument();
});

test("makes runtime failure visible", async () => {
  vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new Error("offline")));
  render(<App />);
  expect(await screen.findByText("Runtime unavailable")).toBeInTheDocument();
});

test("refreshes the runtime evidence after returning without reloading the app", async () => {
  vi.stubEnv("VITE_SWARM_BUILD_VERSION", "0.1.0");
  let version = "0.1.0";
  let unavailable = false;
  let visibility: DocumentVisibilityState = "visible";
  const visibilitySpy = vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibility);
  const base = bootFetch();
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => String(input) === "/health"
    ? unavailable ? Promise.reject(new Error("offline")) : Promise.resolve(ok({ status: "ok", version }))
    : base(input)));
  try {
    render(<App />);
    await screen.findByText("Runtime 0.1.0");
    const returnToApp = async () => {
      visibility = "hidden";
      await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
      visibility = "visible";
      await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    };
    version = "0.2.0";
    await returnToApp();
    await screen.findByText("Runtime 0.2.0");
    expect(within(screen.getByRole("region", { name: "Runtime and system status" })).getByText("Browser update ready")).toBeVisible();
    expect(screen.getByRole("button", { name: "Reload this tab" })).toBeVisible();
    unavailable = true;
    await returnToApp();
    expect(screen.getByText("Runtime 0.2.0")).toBeInTheDocument();
    unavailable = false;
    version = "0.3.0";
    await returnToApp();
    await screen.findByText("Runtime 0.3.0");
  } finally {
    cleanup();
    visibilitySpy.mockRestore();
    vi.unstubAllEnvs();
  }
});

test("Needs You sends its rendered question snapshot and does not retry a stale answer", async () => {
  const base = bootFetch();
  const questions = [{ header: "Scope", question: "Which fictional scope?", options: ["Narrow", "Broad"], option_descriptions: { Narrow: "No deployment." } }];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    if (url === "/api/v1/decisions") return Promise.resolve(ok([{
      id: "described-decision", hive_id: "h", requesting_worker_id: "queen", task_id: null,
      kind: "input", urgency: "normal", title: "Fictional scope", summary: "Choose the scope", reason: "", risk: "", evidence: "",
      suggested_action: "Narrow", allowed_actions: [], questions, state: "pending", deadline: null,
      resolution_action: null, resolution_note: "", resolved_by_operator_id: null, created_at: 1, updated_at: 1, resolved_at: null, delivery_state: null,
    }]));
    if (url === "/api/v1/decisions/described-decision/resolution" && init?.method === "PATCH") return Promise.resolve(new Response(
      JSON.stringify({ error: "decision_question_snapshot_mismatch", message: "Review the current request" }), { status: 409 },
    ));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Narrow No deployment." }));
  fireEvent.click(screen.getByRole("button", { name: "Send answers" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Send answers" })).toBeEnabled());
  const sent = fetch.mock.calls.filter(([url, init]) => String(url).endsWith("/described-decision/resolution") && init?.method === "PATCH");
  expect(sent).toHaveLength(1);
  expect(JSON.parse(String(sent[0][1]?.body))).toEqual({ answers: { Scope: ["Narrow"] }, questions, note: "", surface: "inbox_interview" });
  expect(screen.getByRole("heading", { name: "Fictional scope" })).toBeInTheDocument();
});

test("routes database recovery to attention without creating a stored decision and clears after recovery", async () => {
  let recovery = true;
  let visibility: DocumentVisibilityState = "visible";
  const visibilitySpy = vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibility);
  const base = bootFetch();
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => String(input) === "/health"
    ? Promise.resolve(ok({ status: recovery ? "degraded" : "ok", version: "0.1.0", database_recovery_required: recovery }))
    : base(input)));
  try {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Database recovery required" }));
    expect(await screen.findByRole("heading", { name: "Swarm needs a verified database restore" })).toBeInTheDocument();
    expect(screen.queryByText("Nothing needs your attention")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Needs you 1 waiting for you/ })).toBeInTheDocument();
    recovery = false;
    visibility = "hidden";
    await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    visibility = "visible";
    await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Swarm needs a verified database restore" })).not.toBeInTheDocument());
    expect(screen.queryByRole("button", { name: "Database recovery required" })).not.toBeInTheDocument();
  } finally { cleanup(); visibilitySpy.mockRestore(); }
});

test("creates a durable browser session without storing the operator token", async () => {
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(ok({ status: "ok", version: "0.1.0" }))
    .mockResolvedValueOnce(unauthorized())
    .mockResolvedValueOnce(ok({}))
    .mockResolvedValueOnce(ok(hiveIdentity()))
    .mockResolvedValueOnce(ok({ type: "sessions", sessions: [] }))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValue(ok({}));
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  fireEvent.change(await screen.findByLabelText("Operator token"), { target: { value: "secret" } });
  fireEvent.click(screen.getByRole("button", { name: "Unlock Swarm" }));

  expect(await screen.findByRole("heading", { name: "Task board" })).toBeInTheDocument();
  expect(await screen.findByRole("heading", { name: "What should the Hive take on next?" })).toBeInTheDocument();
  expect(fetch).toHaveBeenCalledWith(
    "/api/v1/tasks",
    expect.objectContaining({ cache: "no-store" }),
  );
  expect(screen.queryByDisplayValue("secret")).not.toBeInTheDocument();
  expect(fetch).toHaveBeenCalledWith(
    "/api/v1/auth/session",
    expect.objectContaining({
      method: "POST",
      credentials: "same-origin",
      headers: expect.any(Headers),
    }),
  );
  const sessionRequest = fetch.mock.calls.find(
    ([url, init]) => url === "/api/v1/auth/session" && (init as RequestInit | undefined)?.method === "POST",
  );
  expect((sessionRequest?.[1]?.headers as Headers).get("Authorization")).toBe("Bearer secret");
  expect(JSON.stringify({ local: { ...window.localStorage }, session: { ...window.sessionStorage } })).not.toContain("secret");

  // Locking is reachable rather than resident now: it left every header, where
  // it cost permanent room to offer something rarely wanted, and lives in the
  // command palette and Settings instead.
  fireEvent.click(screen.getByRole("button", { name: "Open quick navigation" }));
  fireEvent.click(screen.getByRole("option", { name: /Lock Swarm/ }));
  await waitFor(() => expect(screen.getByLabelText("Operator token")).toBeInTheDocument());
  expect(fetch).toHaveBeenCalledWith(
    "/api/v1/auth/session",
    expect.objectContaining({ method: "DELETE", credentials: "same-origin" }),
  );
});

test.each(["restored", "signed-out", "failed"])("does not ask for credentials while session restoration is pending: %s", async (outcome) => {
  const normal = bootFetch();
  let settle!: (response: Response) => void;
  const pending = new Promise<Response>((resolve) => { settle = resolve; });
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) =>
    String(input) === "/api/v1/auth/session" ? pending : normal(input),
  ));
  render(<App />);
  expect(screen.getByRole("status", { name: "Restoring Hive session" })).toBeVisible();
  expect(screen.queryByLabelText("Operator token")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Use a passkey" })).not.toBeInTheDocument();
  await act(async () => { settle(new Response("{}", { status: outcome === "restored" ? 200 : outcome === "signed-out" ? 401 : 403 })); });
  await waitFor(() => expect(screen.queryByRole("status", { name: "Restoring Hive session" })).not.toBeInTheDocument());
  if (outcome === "restored") {
    expect(screen.queryByLabelText("Operator token")).not.toBeInTheDocument();
  } else if (outcome === "signed-out") {
    expect(screen.getByLabelText("Operator token")).toBeVisible();
  } else {
    expect(screen.queryByLabelText("Operator token")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try reconnecting" })).toBeVisible();
    fireEvent.click(screen.getByText("Connection details"));
    expect(screen.getByText(/Runtime request returned 403/)).toBeVisible();
  }
});

test("restores tasks and workers after a refresh", async () => {
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(ok({ status: "ok", version: "0.1.0" }))
    .mockResolvedValueOnce(ok({}))
    .mockResolvedValueOnce(ok(hiveIdentity()))
    .mockResolvedValueOnce(ok({ type: "sessions", sessions: [{ session_id: "019fedfc-1c30-70e1-a5e2-9a3c94268093", running: true }] }))
    .mockResolvedValueOnce(ok([{
      id: "worker-queen", name: "Queen", role: "queen", provider: "claude_code", workspace: "/workspace/queen", autostart: true, position: 0,
      active_session_id: "019fedfc-1c30-70e1-a5e2-9a3c94268093", running: true, created_at: 1, updated_at: 1,
    }]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([{ id: "task-1", title: "Stable reload", workspace: "/workspace", state: "active", assigned_session_id: "019fedfc-1c30-70e1-a5e2-9a3c94268093", created_at: 1, updated_at: 1 }]))
    .mockResolvedValueOnce(ok([]));
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  // Active work is under its tab (ADR 0211).
  fireEvent.click(await screen.findByRole("tab", { name: "Active 1 task" }));
  fireEvent.click(screen.getByRole("button", { name: "Stable reload" }));
  expect(await screen.findByRole("article", { name: "Stable reload" })).toBeInTheDocument();
  expect(screen.queryByLabelText("Operator token")).not.toBeInTheDocument();
  const sessionRequestHeaders = fetch.mock.calls[1]?.[1]?.headers as Headers;
  expect(sessionRequestHeaders.get("Authorization")).toBeNull();
  expect(fetch.mock.calls[1]?.[1]).toEqual(expect.objectContaining({ credentials: "same-origin" }));

  expect(screen.getByRole("button", { name: "Workers, 1 active of 1" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Settings" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Settings 3" })).not.toBeInTheDocument();
});

test("gives a Keeper a first-class Apiary control-room surface", async () => {
  let directoryName = "Meadow Hive";
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok({
      operator: { id: "operator-1", display_name: "Bea" },
      hive: { id: "hive-1", name: "Meadow Hive", operator_id: "operator-1", apiary_id: "apiary-1" },
      apiary_context: { mode: "federated", apiary: { id: "apiary-1", name: "Grand Garden", keeper_operator_id: "operator-1", shared_work_backend: "jira" }, local_role: "keeper" },
    }));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    if (url === "/api/v1/integrations/jira/bindings") return Promise.resolve(ok([]));
    if (url === "/api/v1/apiary/join-links") return Promise.resolve(ok([]));
    if (url === "/api/v1/integrations/jira/readiness") return Promise.resolve(ok({ configured: false, connection: "not_connected", account_name: null }));
    if (url === "/api/v1/integrations/email/readiness") return Promise.resolve(ok({ configured: false, connection: "not_connected", account_name: null }));
    if (url.includes("/api/v1/feedback/reports")) return Promise.resolve(ok([]));
    if (url === "/api/v1/terminal-host") return Promise.resolve(ok({ type: "host_status", status: { protocol_version: 7, host_version: "0.1.0", draining: false, running_sessions: 0, retained_sessions: 0 } }));
    if (url === "/api/v1/runtime/development") return Promise.resolve(ok({ enabled: false, version: "0.1.0", state: "idle", reload_available: false, source_revision: null, source_dirty: false }));
    if (url === "/api/v1/runtime/resources") return Promise.resolve(ok({ sampled_at: 1, policy: { mode: "observe_only", advisory_bytes: 268435456, critical_bytes: 536870912 }, api: { resident_memory_bytes: 1, pressure: "normal" }, terminal_host: { resident_memory_bytes: 1, pressure: "normal" } }));
    if (url === "/api/v1/terminal/history/diagnostics") return Promise.resolve(ok({ type: "history_diagnostics", diagnostics: null }));
    if (url.endsWith("/apiary/members")) return Promise.resolve(ok([{ hive_id: "hive-1", hive_name: directoryName, operator_id: "operator-1", operator_display_name: "Bea", role: "keeper", is_local: true }]));
    if (url.endsWith("/apiary/jira-projects") || url.endsWith("/apiary/shared-work") || url.endsWith("/apiary/stewardships") || url.endsWith("/apiary/steward-task-audit") || url.endsWith("/apiary/tasks") || url.endsWith("/apiary/handoffs")) return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/orchestration/coordinator")) return Promise.resolve(ok({ completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 0, stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 0, last_action_at: null, automatic_start_admission: "allowed", automatic_start_batch_limit: 1, held: [] }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/integrations/jira/task-links")) return Promise.resolve(ok([]));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  const apiary = await openFromSettings("Apiary");
  // In an Apiary too, the navigation holds neither; Settings opens both. Read
  // after Apiary is listed, so the Hive is known to be in one.
  expect(within(screen.getByRole("navigation", { name: "Primary" })).queryByRole("button", { name: /Apiary|Queues/ })).not.toBeInTheDocument();

  expect(await screen.findByRole("heading", { name: "Grand Garden" })).toBeInTheDocument();
  expect(apiary).toHaveAttribute("aria-current", "page");
  expect(screen.getByText("Registration, not live presence")).toBeInTheDocument();
  directoryName = "Updated directory Hive";
  fireEvent.click(screen.getByRole("button", { name: "Refresh everything" }));
  expect(await screen.findByText("Updated directory Hive")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Manage Apiary" }));
  expect(await screen.findByRole("button", { name: "Back to Apiary overview" })).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Settings" })).not.toBeInTheDocument();
  expect(apiary).toHaveAttribute("aria-current", "page");

  fireEvent.click(screen.getByRole("button", { name: "Edit names" }));
  const nameInput = screen.getByRole("textbox", { name: "Hive name" });
  fireEvent.change(nameInput, { target: { value: "Unsaved Hive name" } });
  directoryName = "Refreshed management Hive";
  fireEvent.click(screen.getByRole("button", { name: "Refresh everything" }));
  expect(await screen.findByText("Refreshed management Hive")).toBeInTheDocument();
  expect(nameInput).toBeInTheDocument();
  expect(nameInput).toHaveValue("Unsaved Hive name");

  cleanup();
  window.sessionStorage.clear();
  render(<App />);
  await openFromSettings("Apiary");
  expect(await screen.findByRole("heading", { name: "Grand Garden" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Manage Apiary" })).toBeInTheDocument();
});

test("gives a Member Hive a first-class Apiary membership surface", async () => {
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok({
      operator: { id: "operator-2", display_name: "Cora" },
      hive: { id: "hive-2", name: "Clover Hive", operator_id: "operator-2", apiary_id: "apiary-1" },
      apiary_context: { mode: "federated", apiary: { id: "apiary-1", name: "Grand Garden", keeper_operator_id: "operator-1", shared_work_backend: "jira" }, local_role: "member" },
    }));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    if (url.endsWith("/apiary/members")) return Promise.resolve(ok([
      { hive_id: "hive-1", hive_name: "Meadow Hive", operator_id: "operator-1", operator_display_name: "Bea", role: "keeper", is_local: false },
      { hive_id: "hive-2", hive_name: "Clover Hive", operator_id: "operator-2", operator_display_name: "Cora", role: "member", is_local: true },
    ]));
    if (url.endsWith("/apiary/shared-work")) return Promise.resolve(ok([]));
    if (url.endsWith("/apiary/sync-health")) return Promise.resolve(ok({ condition: "idle", last_attempt_at: null, last_success_at: null, consecutive_failures: 0, next_attempt_at: null }));
    if (url.endsWith("/apiary/tasks")) return Promise.resolve(ok([]));
    if (url.endsWith("/apiary/tasks/local-executions")) return Promise.resolve(ok([]));
    if (url.endsWith("/apiary/task-sync-status")) return Promise.resolve(ok({ cursor: 0, task_count: 0, last_applied_at: null }));
    if (url.endsWith("/apiary/task-outbox")) return Promise.resolve(ok([]));
    if (url.endsWith("/apiary/task-outbox-status")) return Promise.resolve(ok({ queued_count: 0, conflict_count: 0, rejected_count: 0, last_attempt_at: null }));
    if (url.endsWith("/apiary/catalog-readiness")) return Promise.resolve(ok({ acknowledgement: null, jira_connection: "ready", projects: [], blockers: ["catalog_missing"] }));
    if (url.endsWith("/apiary/steward/assists")) return Promise.resolve(ok({
      incoming: [{
        id: "019fedfc-1c30-70e1-a5e2-9a3c94268094",
        apiary_id: "apiary-1",
        source_hive_id: "hive-1",
        target_hive_id: "hive-2",
        message: "I can help review the release decision.",
        state: "pending",
        created_at: 100,
        resolved_at: null,
      }],
      sent: [],
      outbox: [],
    }));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/integrations/jira/task-links")) return Promise.resolve(ok([]));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  const needsYou = await screen.findByRole("button", { name: /^Needs you 1/ });
  // A queue holding work must not look like an empty one. The operator: "I
  // sometimes don't realize I have something pending which is slowing the whole
  // system down" — and every item here is something only they can clear, so a
  // silent queue stalls the fleet at its one irreplaceable participant.
  expect(within(needsYou).getByText("1")).toHaveAttribute("data-waiting");
  // Not colour alone: WCAG 2.1 AA, and it has to survive greyscale and forced
  // colours. The state reaches a screen reader as words.
  expect(needsYou).toHaveAccessibleName(/waiting for you/);
  // The tab title is the only part of this that reaches an operator who is not
  // looking at the page. A browser notification cannot serve the case they
  // reported, because push is deliberately suppressed while they are AT the
  // Hive — and being at the Hive is exactly when they missed it.
  await waitFor(() => expect(document.title).toBe("(1) Swarm"));
  fireEvent.click(needsYou);
  expect(await screen.findByRole("heading", { name: "A trusted Steward offered help" })).toBeInTheDocument();
  expect(screen.getByText(/Nothing was sent to a worker or terminal/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Review in Apiary" }));
  expect(await screen.findByRole("heading", { name: "Member Hive" })).toBeInTheDocument();
  // Apiary opens from Settings, and its entry there still counts the offer.
  const apiaryEntry = within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("button", { name: /^Apiary/ });
  expect(apiaryEntry).toHaveAttribute("aria-current", "page");
  expect(within(apiaryEntry).getByLabelText("1 pending help offer")).toBeInTheDocument();

  await openFromSettings("Apiary");
  expect(await screen.findByRole("heading", { name: "Grand Garden" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Member Hive" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Manage membership" })).toBeInTheDocument();
});

test("recovers runtime status and saved authentication after an update handoff", async () => {
  let healthAttempts = 0;
  let sessionAttempts = 0;
  const fetch = vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(healthAttempts++ === 0 ? badGateway() : ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(sessionAttempts++ === 0 ? badGateway() : ok({}));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    return Promise.resolve(ok({}));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  expect(await screen.findByText("Runtime 0.1.0")).toBeInTheDocument();
  await waitFor(() => expect(screen.queryByRole("status", { name: "Restoring Hive session" })).not.toBeInTheDocument());
  // Both calls failed once and were retried: the first attempt of each is the
  // gateway error. Not an exact count — the app also polls health on an
  // interval, so pinning a total here fails whenever a poll lands inside the
  // test rather than after it, which is scheduling, not behaviour.
  expect(healthAttempts).toBeGreaterThanOrEqual(2);
  expect(sessionAttempts).toBeGreaterThanOrEqual(2);
});

test("restores the saved session after a rolling API interruption", async () => {
  // Answered by URL rather than by call order. Chaining `mockResolvedValueOnce`
  // assumes the app issues one fixed sequence of requests, so a change in
  // scheduling handed the wrong payload to the wrong call and failed a test
  // about session recovery for reasons that had nothing to do with it.
  let sessionAttempts = 0;
  const fetch = vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(sessionAttempts++ === 0 ? badGateway() : ok({}));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    return Promise.resolve(ok({}));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  await waitFor(() => expect(screen.queryByRole("status", { name: "Restoring Hive session" })).not.toBeInTheDocument());
  expect(screen.getByRole("heading", { name: "Task board" })).toBeInTheDocument();
  // The saved session was rejected once by the interruption and retried, which
  // is the recovery this test is about.
  expect(sessionAttempts).toBeGreaterThanOrEqual(2);
});

test.each(["/api/v1/auth/session", "/api/v1/tasks"])("offers saved-session recovery, not a token prompt, when %s fails", async (failedPath) => {
  const base = bootFetch();
  let unavailable = true;
  const fetch = vi.fn((input: string | URL | Request) => {
    if (String(input) === failedPath && unavailable) {
      return Promise.resolve({ ok: false, status: 500, json: async () => ({ message: "Fictional service unavailable; reference 4010" }) });
    }
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  await screen.findByRole("heading", { name: "We couldn’t reconnect to your Hive" });
  expect(screen.queryByLabelText("Operator token")).not.toBeInTheDocument();
  expect(screen.queryByText("Unlock this runtime to access tasks and workers.")).not.toBeInTheDocument();
  expect(screen.getByText("Waiting to reconnect to your Hive.")).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Try reconnecting" }));
  await screen.findByRole("heading", { name: "We couldn’t reconnect to your Hive" });
  expect(screen.queryByLabelText("Operator token")).not.toBeInTheDocument();

  unavailable = false;
  fireEvent.click(screen.getByRole("button", { name: "Try reconnecting" }));
  await waitFor(() => expect(screen.queryByRole("status", { name: "Restoring Hive session" })).not.toBeInTheDocument());
  expect(screen.queryByRole("button", { name: "Try reconnecting" })).not.toBeInTheDocument();
  expect(screen.queryByLabelText("Operator token")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Open quick navigation" })).toBeInTheDocument();
  expect(fetch.mock.calls.filter(([url]) => String(url).includes("/auth/session")).length).toBe(3);
});

test("offers unlocking when retry proves the saved session has expired", async () => {
  let unavailable = true;
  const base = bootFetch();
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => String(input) === "/api/v1/auth/session"
    ? unavailable ? Promise.reject(new Error("Session check unavailable")) : Promise.resolve(unauthorized())
    : base(input)));
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Try reconnecting" }));
  await screen.findByRole("button", { name: "Try reconnecting" });
  unavailable = false;
  fireEvent.click(screen.getByRole("button", { name: "Try reconnecting" }));
  await screen.findByLabelText("Operator token");
  expect(screen.queryByRole("button", { name: "Try reconnecting" })).not.toBeInTheDocument();
  expect(screen.getByText("Unlock this runtime to access tasks and workers.")).toBeInTheDocument();
});

test("restores the worker surface after a refresh", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const fetch = bootFetch();
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  expect(await screen.findByRole("heading", { name: "Worker terminal" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Workers, 0 active of 0" })).toHaveAttribute("aria-current", "page");
  expect(screen.queryByRole("heading", { name: "Task board" })).not.toBeInTheDocument();
  expect(window.sessionStorage.getItem("swarm-next.surface.v1")).toBe("workers");
});

test("restores the last selected live worker after reload", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268081";
  const daisySession = "019fedfc-1c30-70e1-a5e2-9a3c94268082";
  window.localStorage.setItem("swarm-next.active-session.v1", daisySession);
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(ok({ status: "ok", version: "0.1.0" }))
    .mockResolvedValueOnce(ok({}))
    .mockResolvedValueOnce(ok(hiveIdentity()))
    .mockResolvedValueOnce(ok({ type: "sessions", sessions: [
      { session_id: queenSession, running: true },
      { session_id: daisySession, running: true },
    ] }))
    .mockResolvedValueOnce(ok([
      { id: "queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code", workspace: "/queen", autostart: true, position: 0, active_session_id: queenSession, running: true, attention_state: "buzzing", created_at: 1, updated_at: 1 },
      { id: "daisy", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/daisy", autostart: false, position: 1, active_session_id: daisySession, running: true, attention_state: "with_operator", created_at: 1, updated_at: 1 },
    ]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]));
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  expect(await screen.findByRole("heading", { name: "Daisy" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^Daisy/ })).toHaveAttribute("aria-current", "page");
});

test.each([["refresh", false], ["events", false], ["events", true]] as const)("keeps worker identity through an engine gap via %s, operator switch %s", async (source, switchAway) => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  window.localStorage.setItem("swarm-next.terminal-selection.v2", JSON.stringify({ workerId: "daisy", sessionId: "old" }));
  let phase: "before" | "gap" | "returned" = "before";
  let sendEvent: ((response: Response) => void) | undefined;
  let sequence = 0;
  const base = bootFetch();
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    const daisySession = phase === "gap" ? null : phase === "before" ? "old" : "replacement";
    if (url.includes("/control-room/events")) return new Promise<Response>((resolve, reject) => {
      sendEvent = resolve;
      init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true });
    });
    if (url === "/api/v1/workers") return Promise.resolve(ok([
      { id: "queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code", workspace: "/queen", autostart: true, position: 0, active_session_id: "q", running: true, attention_state: "resting", created_at: 1, updated_at: 1 },
      { id: "daisy", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/daisy", autostart: false, position: 1, active_session_id: daisySession, running: !!daisySession, attention_state: "resting", created_at: 1, updated_at: 1 },
    ]));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: ["q", ...(daisySession ? [daisySession] : [])].map((session_id) => ({ session_id, running: true })) }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  const refresh = async () => {
    if (source === "refresh") {
      fireEvent.click(screen.getByRole("button", { name: "Refresh everything" }));
      return;
    }
    await waitFor(() => expect(sendEvent).toBeDefined());
    await act(async () => {
      const send = sendEvent!;
      sendEvent = undefined;
      sequence++;
      send(new Response(JSON.stringify({ events: [{ sequence, kind: "sessions_changed", occurred_at: 1 }], next_cursor: sequence, reset_required: false }), { status: 200 }));
    });
  };
  render(<App />);
  await waitFor(() => expect(screen.getByTestId("terminal-view")).toHaveAttribute("data-session-id", "old"));
  phase = "gap";
  await refresh();
  expect(await screen.findByRole("heading", { name: "Daisy has no active terminal" })).toBeInTheDocument();
  expect(screen.queryByTestId("terminal-view")).not.toBeInTheDocument();
  // The external roster snapshot renders before the selection persistence
  // effect commits. Wait for that observable outcome, not an arbitrary delay.
  await waitFor(() => expect(JSON.parse(window.localStorage.getItem("swarm-next.terminal-selection.v2")!)).toEqual({ workerId: "daisy" }));
  if (switchAway) fireEvent.click(screen.getByRole("button", { name: /^Queen Resting/ }));
  phase = "returned";
  await refresh();
  await waitFor(() => expect(screen.getByTestId("terminal-view")).toHaveAttribute("data-session-id", switchAway ? "q" : "replacement"));
  expect(fetch.mock.calls.some(([url]) => /\/(start|stop)$/.test(String(url)))).toBe(false);
});

test("removes completed assignments from the live worker roster", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const workerSession = "019fedfc-1c30-70e1-a5e2-9a3c94268083";
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(ok({ status: "ok", version: "0.1.0" }))
    .mockResolvedValueOnce(ok({}))
    .mockResolvedValueOnce(ok(hiveIdentity()))
    .mockResolvedValueOnce(ok({ type: "sessions", sessions: [{ session_id: workerSession, running: true }] }))
    .mockResolvedValueOnce(ok([{
      id: "daisy", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/daisy",
      autostart: false, position: 1, active_session_id: workerSession, running: true, attention_state: "buzzing", created_at: 1, updated_at: 1,
    }]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([{
      id: "task-1", title: "Already shipped", workspace: "/daisy", state: "completed", assigned_session_id: workerSession,
      created_at: 1, updated_at: 2,
    }]))
    .mockResolvedValueOnce(ok([]));
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  // Busy with nothing Active, since its only task is finished (ADR 0220).
  expect(await screen.findByRole("button", { name: /^Daisy/ })).toHaveTextContent("Working with no task Active");
  expect(screen.queryByText("Already shipped")).not.toBeInTheDocument();
});

test("filters sleeping workers and remembers the choice on this device", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268094";
  const workers = [
    {
      id: "worker-queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code",
      workspace: "/workspace/queen", autostart: true, position: 0, active_session_id: queenSession,
      running: true, attention_state: "resting", created_at: 1, updated_at: 1,
    },
    {
      id: "worker-platform", hive_id: "hive-1", name: "Platform", role: "worker", provider: "claude_code",
      workspace: "/workspace/platform", autostart: false, position: 1, active_session_id: null,
      running: false, attention_state: "sleeping", created_at: 1, updated_at: 1,
    },
  ];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: queenSession, running: true }] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok(workers));
    if (url === "/api/v1/workspaces" || url === "/api/v1/tasks" || url === "/api/v1/decisions") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) {
      return new Promise((_, reject) => init?.signal?.addEventListener(
        "abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true },
      ));
    }
    return Promise.resolve(ok({}));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);
  expect(await screen.findByRole("button", { name: /^Platform/ })).toBeInTheDocument();
  const visibility = screen.getByRole("group", { name: "Workers shown" });
  fireEvent.click(within(visibility).getByRole("button", { name: "Awake" }));

  expect(screen.queryByRole("button", { name: /^Platform/ })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^Queen/ })).toBeInTheDocument();
  expect(window.localStorage.getItem("swarm-next.worker-visibility.v1")).toBe("awake");

  cleanup();
  render(<App />);
  expect(await screen.findByRole("button", { name: /^Queen/ })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /^Platform/ })).not.toBeInTheDocument();
  expect(within(screen.getByRole("group", { name: "Workers shown" })).getByRole("button", { name: "Awake" })).toHaveAttribute("aria-pressed", "true");
});

test("opens the mobile worker picker without raising the keyboard over it", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268094";
  const workers = [
    {
      id: "worker-queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code",
      workspace: "/workspace/queen", autostart: true, position: 0, active_session_id: queenSession,
      running: true, attention_state: "resting", created_at: 1, updated_at: 1,
    },
    {
      id: "worker-platform", hive_id: "hive-1", name: "Platform API", role: "worker", provider: "claude_code",
      workspace: "/workspace/rcg-platform-api", autostart: false, position: 1, active_session_id: null,
      running: false, attention_state: "sleeping", created_at: 1, updated_at: 1,
    },
    {
      id: "worker-sculpt", hive_id: "hive-1", name: "Sculpt Studio", role: "worker", provider: "claude_code",
      workspace: "/workspace/sculpt-studio", autostart: false, position: 2, active_session_id: null,
      running: false, attention_state: "sleeping", created_at: 1, updated_at: 1,
    },
    {
      // A running worker that is not the Queen, so the picker has one it can
      // actually offer to sleep. Added rather than waking an existing worker,
      // because the Awake toggle below asserts that Sculpt Studio drops out.
      id: "worker-realtruth", hive_id: "hive-1", name: "Realtruth", role: "worker", provider: "claude_code",
      workspace: "/workspace/rcg-realtruth", autostart: false, position: 3, active_session_id: "realtruth-session",
      running: true, attention_state: "buzzing", created_at: 1, updated_at: 1,
    },
  ];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: queenSession, running: true }] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok(workers));
    if (url === "/api/v1/workspaces" || url === "/api/v1/tasks" || url === "/api/v1/decisions") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) {
      return new Promise((_, reject) => init?.signal?.addEventListener(
        "abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true },
      ));
    }
    return Promise.resolve(ok({}));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Switch worker, current Queen, Resting" }));
  const dialog = screen.getByRole("dialog", { name: "Where do you want to work?" });

  // The picker carried a search field that took focus on open, so asking to see
  // the roster covered it with a keyboard. There is no field on the phone now,
  // and nothing here focuses a text control.
  expect(within(dialog).queryByRole("searchbox")).not.toBeInTheDocument();
  expect(document.activeElement?.tagName).not.toBe("INPUT");
  expect(document.activeElement?.tagName).not.toBe("TEXTAREA");

  // The whole roster is reachable by scrolling instead.
  expect(within(dialog).getByRole("button", { name: /Platform API/ })).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: /Sculpt Studio/ })).toBeInTheDocument();

  // THE PICKER SHOWS EACH WORKER'S OWN STATE, which is what the operator
  // reported by email on 2026-08-24: "It does not seem like worker's state is
  // being updated in mobile on the picker."
  //
  // The mobile picker built its own row and passed BeeMascot only an
  // expression — no role and no mark — so every worker there wore the default
  // bee and the Queen was drawn as a worker, whatever their actual state. It
  // reads from the same roster as the rail now, through the shared avatar.
  const queenBee = within(dialog).getByRole("button", { name: /Queen/ }).querySelector(".bee-mascot");
  expect(queenBee?.getAttribute("class")).toContain("bee-queen");
  expect(queenBee?.getAttribute("class")).toContain("bee-available");

  const platformBee = within(dialog).getByRole("button", { name: /^Platform API/ }).querySelector(".bee-mascot");
  expect(platformBee?.getAttribute("class")).toContain("bee-worker");
  expect(platformBee?.getAttribute("class")).toContain("bee-sleeping");
  // Two different workers, two different bees — the point of the marks.
  expect(platformBee?.getAttribute("class")).not.toBe(queenBee?.getAttribute("class"));

  // TWO ACTIONS ON THE PHONE, NOT THE RAIL'S SIX, decided rather than defaulted.
  // Waking is the row's own tap; sleeping earns a target because noticing from
  // away that something is running is the mobile case. It is a sibling button
  // rather than a nested one, which HTML does not allow.
  // Queen is never offered sleep, the same as on the rail.
  expect(within(dialog).queryByRole("button", { name: /Put Queen to sleep/ })).not.toBeInTheDocument();
  // A sleeping worker has nothing to stop, so it is not offered either.
  expect(within(dialog).queryByRole("button", { name: /Put Platform API to sleep/ })).not.toBeInTheDocument();
  // A running worker that is not the Queen is.
  expect(within(dialog).getByRole("button", { name: "Put Realtruth to sleep" })).toBeInTheDocument();

  // AND THE ROW YOU ARE ON SAYS SO, IN WORDS.
  //
  // The operator photographed this picker with the worker they were on
  // highlighted and asked "Shouldn't it be showing that I'm on that worker
  // currently?" It was showing it — with aria-current="page" and a faint green
  // tint, which tells a screen reader and leaves a sighted operator to infer a
  // colour convention. A label they can read costs nothing and needs no
  // learning.
  //
  // Exactly one row carries it, or it says nothing at all.
  const here = within(dialog).getAllByText(/You’re here/);
  expect(here).toHaveLength(1);
  expect(within(dialog).getByRole("button", { name: /^Queen/ })).toContainElement(here[0]);

  // AND THE FOUR THAT STAY ON THE DESK SAY SO. An operator who goes looking for
  // a control and cannot find it learns nothing about whether it exists.
  expect(within(dialog).getByText(/on the desktop roster/)).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: /^Queen/ })).toBeInTheDocument();

  // Narrowing it is the Awake toggle's job, which needs no typing.
  fireEvent.click(within(dialog).getByRole("button", { name: "Awake" }));
  expect(within(dialog).getByRole("button", { name: /^Queen/ })).toBeInTheDocument();
  expect(within(dialog).queryByRole("button", { name: /Sculpt Studio/ })).not.toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: "All" }));
  expect(within(dialog).getByRole("button", { name: /Sculpt Studio/ })).toBeInTheDocument();

  // ⚠️ AND THE STATE IS SOMETHING TO SEE, NOT ONLY SOMETHING TO READ.
  //
  // Operator, emailed from a phone 2026-09-13: "We may have fixed the state
  // reporting issue, but what workers are doing is still not obvious on mobile.
  // You have to look specifically at the word buzzing or idle or resting or
  // whatnot. Visually it should be distinct."
  //
  // They were right about both halves. The state WAS being reported here — the
  // line under each name has said it since 2026-08-24 — and it was the only
  // channel saying it. The picker's dot was painted from `running` alone, so a
  // buzzing worker, a blocked one and a resting one all drew the same green,
  // and the rail's state language never reached the phone because the rail's
  // rows are display:none below 680px.
  //
  // What the row carries now is what the stylesheet keys off: the state class
  // that sets --worker-state, the dot's own presence class, and the state word
  // as a pill rather than the first token of a sentence.
  const rowFor = (name: RegExp) => within(dialog).getByRole("button", { name });
  const queenRow = rowFor(/^Queen/);
  const realtruthRow = rowFor(/^Realtruth/);
  const sleepingRow = rowFor(/^Platform API/);

  expect(queenRow).toHaveClass("worker-state-resting");
  expect(realtruthRow).toHaveClass("worker-state-buzzing");
  expect(sleepingRow).toHaveClass("worker-state-sleeping");

  // Three states, three different dots. Before this the first two were the same
  // element with the same class, which is the defect in one line.
  expect(queenRow.querySelector(".presence")).toHaveClass("online");
  expect(realtruthRow.querySelector(".presence")).toHaveClass("online");
  expect(sleepingRow.querySelector(".presence")).toHaveClass("offline");

  // The word is still there and still first — nothing was taken away — but it
  // is its own element now, so the stylesheet can fill it the way the rail's is.
  expect(queenRow.querySelector(".worker-attention-label")).toHaveTextContent("Resting");
  expect(realtruthRow.querySelector(".worker-attention-label")).toHaveTextContent("Buzzing");
  expect(sleepingRow.querySelector(".worker-attention-label")).toHaveTextContent("Sleeping");
  // And the rest of the line is unchanged: a sleeping worker still says how to
  // start it, which used to ride in the same string.
  expect(sleepingRow).toHaveTextContent("tap to wake");
});

test("a worker kept out of shared work says so in the phone worker list too", async () => {
  // The rail said it and the phone list did not: the check on the first fix
  // read "Shared: N" on every kept-out worker in the phone list, because that
  // list draws its own row and was never handed the setting.
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268094";
  const workers = [
    {
      id: "worker-queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code",
      workspace: "/workspace/queen", autostart: true, position: 0, active_session_id: queenSession,
      running: true, attention_state: "resting", created_at: 1, updated_at: 1,
    },
    {
      id: "worker-orchard", hive_id: "hive-1", name: "Orchard", role: "worker", provider: "claude_code",
      workspace: "/workspace/orchard", autostart: false, position: 1, active_session_id: null,
      running: false, attention_state: "sleeping", created_at: 1, updated_at: 1,
    },
    {
      id: "worker-orchard-review", hive_id: "hive-1", name: "Orchard Review", role: "worker", provider: "claude_code",
      workspace: "/workspace/orchard", autostart: false, position: 2, active_session_id: null,
      running: false, attention_state: "sleeping", created_at: 1, updated_at: 1, no_shared_work: true,
    },
  ];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: queenSession, running: true }] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok(workers));
    if (url === "/api/v1/tasks") return Promise.resolve(ok([{
      id: "task-orchard", hive_id: "hive-1", title: "Prune the orchard", description: "", operator_instruction: "",
      workspace: "/workspace/orchard", state: "ready", priority: "normal", position: 0, created_at: 1, updated_at: 1,
      assigned_worker_id: null, assigned_session_id: null,
    }]));
    if (url === "/api/v1/workspaces" || url === "/api/v1/decisions") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) {
      return new Promise((_, reject) => init?.signal?.addEventListener(
        "abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true },
      ));
    }
    return Promise.resolve(ok({}));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Switch worker, current Queen, Resting" }));
  const dialog = screen.getByRole("dialog", { name: "Where do you want to work?" });

  const keptOut = within(dialog).getByRole("button", { name: /^Orchard Review/ });
  await waitFor(() => expect(keptOut).toHaveTextContent("Kept out of shared work"));
  expect(keptOut).not.toHaveTextContent("Shared:");
  // Its repository's other worker still counts the work it shares.
  expect(within(dialog).getByRole("button", { name: /^Orchard(?! Review)/ })).toHaveTextContent("Shared: 1 waiting");
});

test("a worker on a costly model shows it beside its name in the terminal header and the phone switcher", async () => {
  // ADR 0334. The phone's header row stays the name and Work here (decision
  // 01a04edb), so the model is in the switcher's rows, not on its trigger.
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268094";
  const workers = [
    {
      id: "worker-queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code",
      workspace: "/workspace/queen", autostart: true, position: 0, active_session_id: queenSession,
      running: true, attention_state: "resting", created_at: 1, updated_at: 1, reply_model: "claude-fable-5-2",
    },
    {
      id: "worker-orchard", hive_id: "hive-1", name: "Orchard", role: "worker", provider: "claude_code",
      workspace: "/workspace/orchard", autostart: false, position: 1, active_session_id: "orchard-session",
      running: true, attention_state: "buzzing", created_at: 1, updated_at: 1, reply_model: "claude-opus-5-5",
    },
  ];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: queenSession, running: true }] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok(workers));
    if (url === "/api/v1/workspaces" || url === "/api/v1/tasks" || url === "/api/v1/decisions") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) {
      return new Promise((_, reject) => init?.signal?.addEventListener(
        "abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true },
      ));
    }
    return Promise.resolve(ok({}));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);
  await waitFor(() => expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(/^Queen$/));
  expect(within(screen.getByRole("region", { name: "Worker" })).getByText("Fable 5.2")).toHaveClass("costly");

  fireEvent.click(await screen.findByRole("button", { name: "Switch worker, current Queen, Resting" }));
  const dialog = screen.getByRole("dialog", { name: "Where do you want to work?" });
  expect(within(dialog).getByRole("button", { name: /^Queen/ })).toHaveTextContent("(Fable 5.2)");
  expect(within(dialog).getByRole("button", { name: /^Orchard/ })).not.toHaveTextContent("(");
});

test("switching workers releases only the previously selected engagement", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268091";
  const workerSession = "019fedfc-1c30-70e1-a5e2-9a3c94268092";
  const workers = [
    {
      id: "worker-queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code",
      workspace: "/workspace/queen", autostart: true, position: 0, active_session_id: queenSession,
      running: true, attention_state: "with_operator", engagement_expires_at: Math.floor(Date.now() / 1000) + 300, created_at: 1, updated_at: 1,
    },
    {
      id: "worker-daisy", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code",
      workspace: "/workspace/daisy", autostart: false, position: 1, active_session_id: workerSession,
      running: true, attention_state: "buzzing", created_at: 1, updated_at: 1,
    },
  ];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [
      { session_id: queenSession, running: true }, { session_id: workerSession, running: true },
    ] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok(workers));
    if (url === "/api/v1/workspaces" || url === "/api/v1/tasks" || url === "/api/v1/decisions") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) {
      return new Promise((_, reject) => init?.signal?.addEventListener(
        "abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true },
      ));
    }
    if (url.includes(`/api/v1/terminal/sessions/${queenSession}/engagements/`)) {
      return Promise.resolve(ok({}));
    }
    if (url.includes("/api/v1/runtime/tunnel")) {
      return Promise.resolve(ok({ available: false, running: false, serving: false, error: null, url: null, started_at: null, qr_svg: null }));
    }
    throw new Error(`Unexpected request: ${url}`);
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Daisy/ }));

  await waitFor(() => expect(fetch).toHaveBeenCalledWith(
    `/api/v1/terminal/sessions/${queenSession}/engagements/019fedfc-1c30-70e1-a5e2-9a3c94268093`,
    expect.objectContaining({ method: "DELETE", credentials: "same-origin" }),
  ));
  expect(screen.getByRole("button", { name: /^Daisy/ })).toHaveAttribute("aria-current", "page");
});

test("notification navigation overrides a previously saved surface", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  window.history.replaceState({}, "", "/?surface=decisions");
  const fetch = bootFetch();
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  expect(await screen.findByRole("heading", { name: "Needs you" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Needs you 0" })).toHaveAttribute("aria-current", "page");
});

/**
 * The operator kept seeing "Queen needs you", opened her, and found nothing.
 * This fixture is exactly that state: a review finished reporting
 * needs_operator, with no pending request from Queen anywhere.
 *
 * It used to produce a card saying she had filed a request and stopped. It
 * should produce nothing, because there is nothing to resolve.
 */
test("does not invent a Queen request that was never filed", async () => {
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268093";
  const queen = {
    id: "worker-queen",
    hive_id: "hive-1",
    name: "Queen",
    role: "queen",
    provider: "claude_code",
    workspace: "/workspace/queen",
    autostart: true,
    position: 0,
    active_session_id: queenSession,
    running: true,
    attention_state: "resting",
    created_at: 1,
    updated_at: 1,
  };
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: queenSession, running: true }] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok([queen]));
    if (url.startsWith("/api/v1/orchestration/coordinator")) return Promise.resolve(ok({ held: [], held_briefings: [], blocked_escalations: [] }));
    if (url === "/api/v1/workspaces" || url === "/api/v1/tasks" || url === "/api/v1/decisions" || url === "/api/v1/integrations/jira/task-links") return Promise.resolve(ok([]));
    if (url === "/api/v1/orchestration/queen-policy") return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url === "/api/v1/orchestration/queen-automation") return Promise.resolve(ok({
      enabled: true,
      state: "completed",
      run_id: "run-1",
      trigger: "actionable_work",
      actionable_count: 1,
      attempts: 1,
      requested_at: 1,
      delivered_at: 2,
      finished_at: 3,
      outcome: "needs_operator",
      waiting_reason: null,
    }));
    if (url === "/api/v1/providers") return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url === "/api/v1/preferences/presentation/desktop") return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/runtime/tunnel")) {
      return Promise.resolve(ok({ available: false, running: false, serving: false, error: null, url: null, started_at: null, qr_svg: null }));
    }
    throw new Error(`Unexpected request: ${url}`);
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  // Nothing is waiting, so the queue says so rather than counting a phantom.
  const needsYou = await screen.findByRole("button", { name: "Needs you 0" });
  // And it carries no waiting state: an empty queue must not look like a full
  // one, in either direction.
  expect(within(needsYou).getByText("0")).not.toHaveAttribute("data-waiting");
  expect(needsYou).toHaveAccessibleName("Needs you 0");
  await waitFor(() => expect(document.title).toBe("Swarm"));
  fireEvent.click(needsYou);
  expect(await screen.findByRole("heading", { name: "Nothing needs your attention" })).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Queen needs you" })).not.toBeInTheDocument();
});
test("keyboard shortcuts switch workspaces but pause while editing a field", async () => {
  // Deliberately not bootFetch: this test navigates into Settings, which calls
  // endpoints this file does not model. Answering those with an empty object
  // is worse than not answering them, because Settings then renders against
  // shapes it cannot read.
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(ok({ status: "ok", version: "0.1.0" }))
    .mockResolvedValueOnce(ok({}))
    .mockResolvedValueOnce(ok(hiveIdentity()))
    .mockResolvedValueOnce(ok({ type: "sessions", sessions: [] }))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]))
    .mockResolvedValueOnce(ok([]));
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  expect(await screen.findByRole("heading", { name: "Task board" })).toBeInTheDocument();
  // The board heading renders before its controls do, so this waits rather
  // than assuming the two arrive together.
  fireEvent.click(await screen.findByRole("button", { name: "Write task" }));
  const taskTitle = screen.getByLabelText("Task title");
  taskTitle.focus();
  fireEvent.keyDown(taskTitle, { key: "4", altKey: true });
  expect(screen.getByRole("heading", { name: "Task board" })).toBeInTheDocument();
  fireEvent.keyDown(taskTitle, { key: "k", altKey: true });
  expect(screen.queryByRole("dialog", { name: "Where would you like to go?" })).not.toBeInTheDocument();

  fireEvent.keyDown(screen.getByRole("button", { name: "Tasks 0" }), { key: "k", altKey: true });
  expect(screen.getByRole("dialog", { name: "Where would you like to go?" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: /Add worker Configure a repository worker/ })).toBeInTheDocument();
  // Buttons and the dialog container are not typing fields. They must still own
  // interaction rather than letting a global shortcut replace the workspace.
  fireEvent.keyDown(screen.getByRole("dialog", { name: "Where would you like to go?" }), { key: "4", altKey: true });
  expect(screen.getByRole("heading", { name: "Task board" })).toBeInTheDocument();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog", { name: "Where would you like to go?" })).not.toBeInTheDocument();

  // Settings and the worker terminal are lazy surfaces, so reaching them waits
  // on a dynamic import as well as a render. The default one-second budget is
  // a statement about machine speed, not about whether navigation works.
  fireEvent.keyDown(screen.getByRole("button", { name: "Tasks 0" }), { key: "4", altKey: true });
  expect(await screen.findByRole("heading", { name: "Settings" }, { timeout: 5_000 })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Settings" })).toHaveAttribute("aria-current", "page");

  fireEvent.keyDown(screen.getByRole("button", { name: "Settings" }), { key: "3", altKey: true });
  expect(await screen.findByRole("heading", { name: "Worker terminal" }, { timeout: 5_000 })).toBeInTheDocument();
});

test("quietly returns to unlock when the server has no trusted cookie", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn()
      .mockResolvedValueOnce(ok({ status: "ok", version: "0.1.0" }))
      .mockResolvedValue({ ok: false, status: 401, json: async () => ({ message: "expired" }) }),
  );

  render(<App />);

  expect(await screen.findByLabelText("Operator token")).toBeInTheDocument();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

test("creates a persisted task draft from the task board", async () => {
  const task = { id: "task-1", title: "Prove two workers", workspace: "/workspace", state: "draft", assigned_worker_id: null, assigned_session_id: null, created_at: 1, updated_at: 1 };
  const worker = {
    id: "worker-1", name: "Budget Bee", role: "worker", provider: "claude_code", workspace: task.workspace,
    autostart: false, position: 1, active_session_id: null, running: false, created_at: 1, updated_at: 1,
  };
  const responses = [
    unauthorized(),
    ok({}),
    ok(hiveIdentity()),
    ok({ type: "sessions", sessions: [] }),
    ok([worker]),
    ok([{ name: "workspace", path: task.workspace, kind: "repository", configured_worker_id: worker.id }]),
    ok([]),
    ok([]),
    ok([]),
    ok(task),
    ok({ ...task, assigned_worker_id: worker.id }),
  ];
  const fetch = vi.fn((url: string | URL | Request, init?: RequestInit) => {
    if (String(url).includes("/api/v1/control-room/events")) {
      return new Promise((_, reject) => {
        init?.signal?.addEventListener(
          "abort",
          () => reject(new DOMException("Aborted", "AbortError")),
          { once: true },
        );
      });
    }
    // Answered by URL rather than from the ordered queue below: this notice
    // polls app-wide, so letting it take a positional slot would desynchronise
    // every response after it.
    if (String(url).includes("/api/v1/apiary/watched-by")) {
      return Promise.resolve(ok([]));
    }
    if (String(url).includes("/api/v1/notices")) {
      return Promise.resolve(ok({ notices: [], unread_count: 0, retained_count: 0, max_retained: 1000, retention_days: 90 }));
    }
    if (String(url).includes("/api/v1/outgoing-drafts")) {
      return Promise.resolve(ok({ drafts: [], mailboxes: [] }));
    }
    // The header's plan reading is read with the roster, so it too is
    // answered by URL rather than taking a positional slot.
    if (String(url).includes("/api/v1/usage/plan")) {
      return Promise.resolve(ok({ reading: null }));
    }
    if (String(url).includes("/api/v1/apiary/takeovers")) {
      return Promise.resolve(ok({ holding_me: [], held_by_me: [] }));
    }
    if (String(url).includes("/api/v1/orchestration/queen-policy")) {
      return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    }
    if (String(url).includes("/api/v1/orchestration/coordinator")) {
      return Promise.resolve(ok({ completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 0, stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 0, last_action_at: null, automatic_start_admission: "allowed", automatic_start_batch_limit: 1, held: [] }));
    }
    if (String(url).includes("/api/v1/orchestration/queen-automation")) {
      return Promise.resolve(ok({
        enabled: false,
        state: "idle",
        run_id: null,
        trigger: null,
        actionable_count: 0,
        attempts: 0,
        requested_at: null,
        delivered_at: null,
        finished_at: null,
        outcome: null,
        waiting_reason: null,
      }));
    }
    if (String(url).includes("/api/v1/providers")) {
      return Promise.resolve(ok({ claude_code: true, codex: false }));
    }
    if (String(url).includes("/api/v1/preferences/presentation/desktop")) {
      return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    }
    if (String(url).includes("/api/v1/integrations/jira/readiness")) {
      return Promise.resolve(ok({ configured: false, connection: "not_connected", account_name: null }));
    }
    if (String(url).endsWith("/api/v1/integrations/jira/bindings")) {
      return Promise.resolve(ok([]));
    }
    if (String(url).endsWith("/api/v1/integrations/email/task-links")) {
      return Promise.resolve(ok([]));
    }
    if (String(url).endsWith("/api/v1/tasks/removed")) {
      return Promise.resolve(ok([]));
    }
    // The board's orders band (ADR 0288) reads on its own, so it is answered
    // by URL rather than taking a positional slot.
    if (String(url).endsWith("/api/v1/operator-orders")) {
      return Promise.resolve(ok({ in_force: [], ended: [], next_morning: null, morning_label: null }));
    }
    // The runtime indicator polls these on its own schedule, so they must not
    // draw from the ordered list below — an extra poll would shift every
    // remaining response onto the wrong request.
    if (String(url) === "/health") {
      return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    }
    if (String(url).includes("/api/v1/runtime/terminal-host")) {
      return Promise.resolve(ok({ type: "host_status", status: { host_version: "0.1.0", draining: false } }));
    }
    if (String(url).includes("/api/v1/runtime/settings-restart")) {
      return Promise.resolve(ok({ workers: [] }));
    }
    // The header reads machine pressure so a Hive cannot quietly run the box
    // out of memory. Named here for the same reason as every branch around it:
    // the queue below is consumed in call order, and leaving this one unnamed
    // shifted every queued response by one — this test then failed on a
    // heading several calls away from the cause, exactly as the note below
    // says the what's-new request once did.
    if (String(url).includes("/api/v1/runtime/resources")) {
      return Promise.resolve(ok({
        sampled_at: 1,
        policy: { mode: "observe_only", advisory_percent: 85, critical_percent: 95 },
        api: { resident_memory_bytes: 1, pressure: "normal" },
        terminal_host: { resident_memory_bytes: 1, pressure: "normal" },
      }));
    }
    if (String(url).endsWith("/integrations/email/awaiting-reply")) {
      return Promise.resolve(ok([]));
    }
    // Polled app-wide like the replies above, so it is answered by name.
    if (String(url).endsWith("/integrations/jira/resolutions")) {
      return Promise.resolve(ok([]));
    }
    // Polled app-wide too (ADR 0177).
    if (String(url).endsWith("/integrations/jira/replies")) {
      return Promise.resolve(ok([]));
    }
    // Polled app-wide too (ADR 0175), so answered by name for the same reason.
    if (String(url).endsWith("/integrations/github/reviews-owed")) {
      return Promise.resolve(ok([]));
    }
    if (String(url).includes("/api/v1/runtime/development")) {
      return Promise.resolve(ok({ enabled: false, version: "0.1.0", state: "idle", reload_available: false, source_revision: null, source_dirty: false }));
    }
    // Answered by name rather than from the queue below: that queue is consumed
    // in call order, so an unnamed endpoint silently takes another request's
    // response.
    //
    // The what's-new notes are exactly that hazard realised: adding the request
    // to App shifted every queued response by one and this test failed on a
    // heading four calls away from the cause.
    if (String(url).includes("/api/v1/runtime/release/notes")) {
      return Promise.resolve(ok({ running_version: "0.1.0", releases: [] }));
    }
    if (String(url).includes("/api/v1/preferences/start-surface")) {
      return Promise.resolve(ok({ start_surface: "tasks" }));
    }
    // The rail reads this on every surface to say whether the Hive is on the
    // internet. Named here for the same reason as the two above: the queue is
    // consumed in call order.
    if (String(url).includes("/api/v1/runtime/tunnel")) {
      return Promise.resolve(ok({ available: false, running: false, serving: false, error: null, url: null, started_at: null, qr_svg: null }));
    }
    // Settled work loads once per session, outside the control-room snapshot.
    // Named here for the reason the comment above gives: the queue is consumed
    // in call order, so an unnamed request shifts every response after it.
    if (String(url).includes("/api/v1/tasks/settled")) {
      return Promise.resolve(ok([]));
    }
    if (String(url).includes("/api/v1/checks")) {
      return Promise.resolve(ok([]));
    }
    // Conversation freshness reads Claude's transcripts, outside the control
    // room snapshot. Named for the same reason as the routes above: the queue
    // is consumed in call order.
    if (String(url).includes("/api/v1/workers/conversations")) {
      return Promise.resolve(ok({ workers: [] }));
    }
    const response = responses.shift();
    if (!response) throw new Error(`Unexpected request: ${String(url)}`);
    return Promise.resolve(response);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  fireEvent.change(await screen.findByLabelText("Operator token"), { target: { value: "secret" } });
  fireEvent.click(screen.getByRole("button", { name: "Unlock Swarm" }));

  fireEvent.click(await screen.findByRole("button", { name: "Write task" }));
  fireEvent.change(await screen.findByLabelText("Task title"), { target: { value: task.title } });
  fireEvent.change(screen.getByLabelText("Who should handle this?"), { target: { value: worker.id } });
  fireEvent.click(screen.getByRole("button", { name: "Create draft" }));

  // The new draft shows: its tab chosen and its card open, with the form still there.
  expect(await screen.findByRole("article", { name: task.title })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "Draft 1 task" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByLabelText("Task title")).toHaveValue("");
  expect(fetch).toHaveBeenCalledWith(
    "/api/v1/tasks",
    expect.objectContaining({ method: "POST", body: JSON.stringify({ title: task.title, description: "", priority: "normal", workspace: task.workspace }) }),
  );
  expect(fetch).toHaveBeenCalledWith(
    `/api/v1/tasks/${task.id}/assignment`,
    expect.objectContaining({ method: "PUT", body: JSON.stringify({ worker_id: worker.id }) }),
  );
});

test("waking a task worker assigns the stable worker rather than its new session", async () => {
  const sessionId = "019fedfc-1c30-70e1-a5e2-9a3c94268123";
  const worker = {
    id: "worker-daisy", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/daisy",
    autostart: false, position: 1, active_session_id: null, running: false, attention_state: "sleeping", created_at: 1, updated_at: 1,
  };
  const task = {
    id: "task-wake", title: "Resume durable work", workspace: worker.workspace, state: "ready",
    assigned_worker_id: worker.id, assigned_session_id: null, created_at: 1, updated_at: 1,
  };
  const runningWorker = { ...worker, active_session_id: sessionId, running: true, attention_state: "buzzing" };
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: method === "GET" && fetch.mock.calls.some(([called]) => String(called).endsWith(`/workers/${worker.id}/start`)) ? [{ session_id: sessionId, running: true }] : [] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok(fetch.mock.calls.some(([called]) => String(called).endsWith(`/workers/${worker.id}/start`)) ? [runningWorker] : [worker]));
    if (url === "/api/v1/workspaces") return Promise.resolve(ok([{ name: "daisy", path: worker.workspace, kind: "repository", configured_worker_id: worker.id }]));
    if (url === "/api/v1/tasks") return Promise.resolve(ok([task]));
    if (url === "/api/v1/decisions") return Promise.resolve(ok([]));
    if (url.endsWith(`/workers/${worker.id}/start`)) return Promise.resolve(ok(runningWorker));
    if (url.endsWith(`/tasks/${task.id}/assignment`)) return Promise.resolve(ok({ ...task, assigned_session_id: sessionId }));
    if (url.endsWith(`/tasks/${task.id}/state`)) return Promise.resolve(ok({ ...task, state: "active", assigned_session_id: sessionId }));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Open quick navigation" }));
  expect(screen.getByRole("option", { name: /Daisy Wake sleeping worker/ })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  fireEvent.click(await screen.findByRole("button", { name: task.title }));
  fireEvent.click(await screen.findByRole("button", { name: "Wake Daisy" }));

  await waitFor(() => expect(fetch).toHaveBeenCalledWith(
    `/api/v1/tasks/${task.id}/assignment`,
    expect.objectContaining({ method: "PUT", body: JSON.stringify({ worker_id: worker.id }) }),
  ));
});

test("quick navigation opens Queues by keyboard with the waiting count Settings shows", async () => {
  vi.stubGlobal("fetch", bootFetch());
  render(<App />);
  fireEvent.click(within(await screen.findByRole("navigation", { name: "Primary" })).getByRole("button", { name: "Settings" }));
  const count = queuesEntry().textContent?.match(/\d+/)?.[0];
  fireEvent.click(await screen.findByRole("button", { name: "Open quick navigation" }));
  const search = screen.getByRole("combobox", { name: "Find work, decisions, or workers" });
  fireEvent.change(search, { target: { value: "Queues" } });
  expect(screen.getByRole("option", { name: `Go to Queues ${count} waiting · who has the next move` })).toBeVisible();
  fireEvent.keyDown(search, { key: "Enter" });
  expect(await screen.findByRole("heading", { name: "Queues", level: 2 })).toBeVisible();
  expect(screen.queryByRole("dialog", { name: "Where would you like to go?" })).not.toBeInTheDocument();
});

test("Queues opens from Settings, not the navigation, so the worker list keeps the room", async () => {
  // The operator, 2026-12-03: "move the Queues and Apiary details to the
  // settings page. It will give more worker space."
  vi.stubGlobal("fetch", bootFetch());
  render(<App />);
  const primary = await screen.findByRole("navigation", { name: "Primary" });
  expect(within(primary).queryByRole("button", { name: /Queues/ })).not.toBeInTheDocument();
  expect(within(primary).queryByRole("button", { name: /Apiary/ })).not.toBeInTheDocument();

  const queues = await openFromSettings("Queues");
  expect(await screen.findByRole("heading", { name: "Queues", level: 2 })).toBeVisible();
  // Settings stays lit while one of its screens is open, and only that screen
  // is current in its list. Queues is the one current page; Settings is marked
  // current as its group, so a screen reader does not hear two pages.
  expect(within(primary).getByRole("button", { name: "Settings" })).toHaveAttribute("aria-current", "true");
  expect(queues).toHaveAttribute("aria-current", "page");
  expect(document.querySelectorAll('[aria-current="page"]')).toHaveLength(1);
  const list = screen.getByRole("navigation", { name: "Settings sections" });
  expect(within(list).getAllByRole("button")[0]).toBe(queues);
  expect(within(list).getByRole("button", { name: "Your Hive" })).not.toHaveAttribute("aria-current");
  // A Hive in no Apiary has no Apiary screen to open.
  expect(within(list).queryByRole("button", { name: /^Apiary/ })).not.toBeInTheDocument();

  // The Settings page draws the matches, so a search typed on Queues goes there.
  fireEvent.change(screen.getByRole("searchbox", { name: "Find a setting" }), { target: { value: "backup" } });
  expect(await screen.findByRole("heading", { name: "Settings", level: 2 })).toBeVisible();
  expect(queues).not.toHaveAttribute("aria-current");

  // Queues still opens in a window of its own, from beside its entry.
  const popup = { closed: false, focus: vi.fn() };
  const open = vi.spyOn(window, "open").mockReturnValue(popup as unknown as Window);
  fireEvent.click(within(list).getByRole("button", { name: "Open Queues in a new window" }));
  expect(open).toHaveBeenCalledWith(expect.stringContaining("?surface=queues&detached=1"), "swarm-next-queues", expect.any(String));
  expect(popup.focus).toHaveBeenCalled();
  // Closed, so no later test finds Queues already open elsewhere.
  popup.closed = true;
  open.mockRestore();
});

test("a detached Settings window lists no Queues, so it cannot leave Settings for it", async () => {
  // A detached window shows one surface and has no navigation. Queues opened
  // from its list would leave that window with no way back to Settings.
  window.history.replaceState({}, "", "/?surface=settings&detached=1");
  vi.stubGlobal("fetch", bootFetch());
  render(<App />);
  const list = await screen.findByRole("navigation", { name: "Settings sections" });
  expect(within(list).getByRole("button", { name: "Your Hive" })).toBeInTheDocument();
  expect(within(list).queryByRole("button", { name: /Queues|Apiary/ })).not.toBeInTheDocument();
});

function hiveIdentity() {
  return { operator: { id: "operator-1", display_name: "Operator" }, hive: { id: "hive-1", name: "My Hive", operator_id: "operator-1", apiary_id: null } };
}

function ok(payload: unknown) {
  return { ok: true, status: 200, json: async () => payload };
}

function unauthorized() {
  return { ok: false, status: 401, json: async () => ({ message: "not unlocked" }) };
}

function badGateway() {
  return { ok: false, status: 502, json: async () => ({}) };
}

/**
 * Opens one of the screens Settings lists above its sections. Queues and
 * Apiary moved there from the navigation on 2026-12-03, so the way to them is
 * the Settings button and then the screen's own entry.
 */
async function openFromSettings(name: "Queues" | "Apiary") {
  fireEvent.click(within(await screen.findByRole("navigation", { name: "Primary" })).getByRole("button", { name: "Settings" }));
  // Found, not got: Apiary is listed once the Hive's identity says it is in
  // one, and that read can land after Settings opens.
  const entry = await within(await screen.findByRole("navigation", { name: "Settings sections" })).findByRole("button", { name: new RegExp(`^${name}`) });
  fireEvent.click(entry);
  return entry;
}

/** The Queues entry Settings lists, which carries the waiting count. */
function queuesEntry() {
  return within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("button", { name: /^Queues/ });
}

/**
 * Answers the App's start-up requests by URL rather than by call order.
 *
 * Chaining `mockResolvedValueOnce` assumes the app issues one fixed sequence of
 * requests. A change in scheduling then hands the wrong payload to the wrong
 * call, and tests fail for reasons that have nothing to do with what they
 * assert.
 */
test("the phone names the task its worker is carrying, without taking a row for it", async () => {
  // A phone could see which worker was selected and nothing about its work: the
  // context bar's task chip is hidden there, because a row of chips returns the
  // vertical space the phone layout reclaimed. The task takes the small line the
  // Hive indicator was using instead of adding one.
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const queenSession = "019fedfc-1c30-70e1-a5e2-9a3c94268094";
  const workers = [{
    id: "worker-queen", hive_id: "hive-1", name: "Queen", role: "queen", provider: "claude_code",
    workspace: "/workspace/queen", autostart: true, position: 0, active_session_id: queenSession,
    running: true, attention_state: "buzzing", created_at: 1, updated_at: 1,
  }];
  const tasks = [{
    id: "task-1", hive_id: "hive-1", title: "Render content blocks", description: "", operator_instruction: "",
    priority: "normal", workspace: "/workspace/queen", state: "active", assigned_worker_id: "worker-queen",
    assigned_session_id: queenSession, position: 0, created_at: 1, updated_at: 1,
  }];
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: queenSession, running: true }] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok(workers));
    if (url === "/api/v1/tasks") return Promise.resolve(ok(tasks));
    if (url === "/api/v1/workspaces" || url === "/api/v1/decisions") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) {
      return new Promise((_, reject) => init?.signal?.addEventListener(
        "abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true },
      ));
    }
    return Promise.resolve(ok({}));
  }));

  render(<App />);

  const trigger = await screen.findByRole("button", { name: /Switch worker, current Queen/ });
  // The state is in the name because it is also in the control's colour, and
  // colour on its own reaches nobody who cannot use it.
  expect(trigger).toHaveAccessibleName("Switch worker, current Queen, Buzzing, carrying Render content blocks");
  expect(trigger).toHaveTextContent("Render content blocks");
  expect(trigger).toHaveTextContent("Queen");
});

test("a detached window shows its surface and nothing else", async () => {
  // Popping out produced a second copy of the whole app, which is
  // indistinguishable from another window of the same thing. A window opened
  // for one surface shows that surface, without navigation and without the
  // control to pop out again.
  window.history.replaceState({}, "", "/?surface=tasks&detached=1");
  vi.stubGlobal("fetch", bootFetch());

  render(<App />);

  expect(await screen.findByRole("heading", { name: "Task board" })).toBeInTheDocument();
  expect(screen.queryByRole("navigation", { name: "Swarm navigation" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /Open .* in a new window/ })).not.toBeInTheDocument();
});

test.each([true, false])("conversation review opens the actual terminal (already awake: %s)", async (awake) => {
  const baseFetch = bootFetch();
  const worker = { id: "worker-scout", name: "Scout", role: "worker", provider: "claude_code", workspace: "/scout", position: 1, autostart: false };
  const sessionId = "session-scout";
  let running = awake;
  const profile = () => ({ ...worker, running, active_session_id: running ? sessionId : null, attention_state: running ? "resting" : "sleeping" });
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === `/api/v1/workers/${worker.id}/start`) { running = true; return Promise.resolve(ok(profile())); }
    if (url === "/api/v1/workers") return Promise.resolve(ok([profile()]));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: running ? [{ session_id: sessionId, running: true }] : [] }));
    if (url === "/api/v1/workers/conversations") return Promise.resolve(ok({ workers: [{ worker_id: worker.id, name: worker.name, freshness: { state: "stale", newest_conversation: "other", pinned_last_entry: null, newest_last_entry: "2026-09-02T00:00:00Z" } }] }));
    if (url === "/api/v1/preferences/start-surface") return Promise.resolve(ok({ start_surface: "decisions" }));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    return baseFetch(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  const summary = await screen.findByText("Newer conversation history · 1");
  const details = summary.closest("details")!;
  expect(screen.queryByRole("article", { name: "Worker conversations" })).not.toBeInTheDocument();
  expect(fetch.mock.calls.filter(([url]) => String(url).endsWith(`/workers/${worker.id}/start`))).toHaveLength(0);
  fireEvent.click(summary);
  fireEvent.click(within(details).getByRole("button", { name: "Scout" }));
  await waitFor(() => expect(screen.getByTestId("terminal-view")).toHaveAttribute("data-session-id", sessionId));
  const starts = fetch.mock.calls.filter(([url]) => String(url).endsWith(`/workers/${worker.id}/start`));
  expect(starts).toHaveLength(awake ? 0 : 1);
});

test.each(["pending", "resolved", "withdrawn", "other-task", "worker-owned"])("queue navigation follows only the matching pending operator decision: %s", async (scenario) => {
  const originalScroll = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, value: vi.fn() });
  try {
  const base = bootFetch();
  const fetch = vi.fn((input: string | URL | Request, _init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "queues" }));
    if (url === "/api/v1/tasks") return Promise.resolve(ok([{
      id: "task-queue", hive_id: "h", title: "Queue navigation fixture", description: "", operator_instruction: "",
      workspace: "/fixture", state: "blocked", priority: "normal", position: 0, created_at: 1, updated_at: 1,
      assigned_worker_id: null, assigned_session_id: null, next_move_owner: scenario === "worker-owned" ? "worker" : "operator",
      blocked_note: "Waiting on the operator is not enough to infer a decision",
    }]));
    if (url === "/api/v1/decisions") return Promise.resolve(ok([{
      id: "decision-queue", hive_id: "h", requesting_worker_id: "queen", task_id: scenario === "other-task" ? "unrelated" : "task-queue",
      kind: "approval", urgency: "normal", title: "Choose a queue route", summary: "Choose a route", reason: "Two routes", risk: "", evidence: "",
      suggested_action: "Keep context", allowed_actions: ["Keep context", "Hold"], deadline: null,
      state: scenario === "resolved" || scenario === "withdrawn" ? scenario : "pending",
      resolution_action: null, resolution_note: "", resolved_by_operator_id: null, created_at: 1, updated_at: 1, resolved_at: null, delivery_state: null,
    }]));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  await openFromSettings("Queues");
  fireEvent.click(await screen.findByRole("button", { name: /^Queue navigation fixture/ }));
  if (scenario === "pending") {
    expect(await screen.findByRole("heading", { name: "Needs you" })).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Choose a queue route" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Task board" })).not.toBeInTheDocument();
  } else expect(await screen.findByRole("heading", { name: "Task board" })).toBeInTheDocument();
  expect(fetch.mock.calls.some(([url, init]) => init?.method && !["GET", "HEAD"].includes(init.method) && /decisions/.test(String(url)))).toBe(false);
  expect(fetch.mock.calls.some(([url]) => /\/(resolve|answer|dismiss|start)$/.test(String(url)))).toBe(false);
  if (scenario === "pending") await waitFor(() => expect(document.activeElement).toHaveAttribute("data-decision-id", "decision-queue"));
  } finally {
    cleanup();
    if (originalScroll) Object.defineProperty(HTMLElement.prototype, "scrollIntoView", originalScroll);
    else Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  }
});

test("experimental temporary handoff sends consent only after confirmation and keeps failures in the dialog", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const parent = { id: "parent", hive_id: "hive", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/demo", position: 0, autostart: false, running: false, active_session_id: null, attention_state: "sleeping", created_at: 1, updated_at: 1 };
  const base = bootFetch();
  let attempts = 0;
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.includes("/control-room/events")) return new Promise<Response>((_, reject) => {
      init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true });
    });
    if (url === "/api/v1/workers") return Promise.resolve(ok([parent]));
    if (url === "/api/v1/providers") return Promise.resolve(ok({ claude_code: true, codex: true, experimental: { gemini: true, grok: false, opencode: false } }));
    if (url === "/api/v1/workers/parent/temporary") {
      attempts += 1;
      return Promise.resolve(attempts === 1
        ? new Response(JSON.stringify({ message: "Engine unavailable" }), { status: 503, headers: { "content-type": "application/json" } })
        : ok({ ...parent, id: "temporary", name: "Daisy · Gemini", provider: "gemini", ephemeral: true }));
    }
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Actions for Daisy" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "Try this with Gemini (alpha)" }));
  let dialog = screen.getByRole("dialog", { name: "Try Gemini alongside Daisy" });
  expect(attempts).toBe(0);
  expect(within(dialog).getByRole("button", { name: "Create temporary worker" })).toBeDisabled();
  fireEvent.click(within(dialog).getByRole("checkbox"));
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Create temporary worker" })).toBeEnabled());
  fireEvent.click(within(dialog).getByRole("button", { name: "Create temporary worker" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("503");
  const request = fetch.mock.calls.find(([input]) => String(input).endsWith("/parent/temporary"));
  expect(JSON.parse(request![1]!.body as string)).toMatchObject({ provider: "gemini", acknowledge_experimental_provider: true });
  expect(within(dialog).getByRole("checkbox")).toBeChecked();
  fireEvent.click(within(dialog).getByRole("button", { name: "Create temporary worker" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Try Gemini alongside Daisy" })).not.toBeInTheDocument());
  expect(attempts).toBe(2);
  expect(fetch.mock.calls.some(([, init]) => init?.method === "PATCH")).toBe(false);
});

function bootFetch() {
  return vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok(hiveIdentity()));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) {
      return Promise.resolve(ok([]));
    }
    return Promise.resolve(ok({}));
  });
}

test.each(["runtime_changed", "tasks_changed", "sessions_changed", "decisions_changed", "presence_changed", "workers_changed", "runtime_retry"])("refreshes Queen's Queue explanation on %s without reload", async (scenario) => {
  const kind = scenario === "runtime_retry" ? "runtime_changed" : scenario;
  window.sessionStorage.setItem("swarm-next.surface.v1", "queues");
  const base = bootFetch();
  let sendEvent: ((response: Response) => void) | undefined;
  let waitingReason: string | null = null;
  let failNextRead = false;
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.includes("/control-room/events")) return new Promise<Response>((resolve, reject) => {
      sendEvent = resolve;
      init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true });
    });
    if (url === "/api/v1/orchestration/queen-automation" && failNextRead) {
      failNextRead = false;
      return Promise.reject(new Error("Temporary status read failure"));
    }
    if (url === "/api/v1/orchestration/queen-automation") return Promise.resolve(ok({
      enabled: true, state: "queued", run_id: "run", trigger: "actionable_work",
      actionable_count: 1, attempts: 0, requested_at: 1, delivered_at: null,
      finished_at: null, outcome: null, waiting_reason: waitingReason,
    }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  await screen.findByRole("heading", { name: "Queues" });
  const publish = async (sequence: number) => {
    await waitFor(() => expect(sendEvent).toBeDefined());
    await act(async () => {
      const send = sendEvent!;
      sendEvent = undefined;
      send(new Response(JSON.stringify({ events: [{ sequence, kind, occurred_at: 1 }], next_cursor: sequence, reset_required: false }), { status: 200 }));
    });
  };
  waitingReason = "Last delivery check found unsent text at Queen's prompt; automatic delivery will not alter it";
  failNextRead = scenario === "runtime_retry";
  await publish(1);
  if (scenario === "runtime_retry") {
    // The feed retries the same unacknowledged event rather than losing the
    // invalidation and waiting for a later worker change or manual reload.
    await publish(1);
  }
  expect(await screen.findByText(waitingReason)).toBeVisible();
  const oldReason = waitingReason;
  waitingReason = null;
  await publish(2);
  await waitFor(() => expect(screen.queryByText(oldReason)).not.toBeInTheDocument());
});

test("a worker change re-reads which workers run behind the installed release", async () => {
  // ADR 0142: activity flips are worker changes now. A worker restarting onto
  // the installed release is one, and the Settings card must follow it.
  window.sessionStorage.setItem("swarm-next.surface.v1", "settings");
  window.history.replaceState(null, "", "#settings-runtime");
  const base = bootFetch();
  let sendEvent: ((response: Response) => void) | undefined;
  let superseded: unknown[] = [];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.includes("/control-room/events")) return new Promise<Response>((resolve, reject) => {
      sendEvent = resolve;
      init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true });
    });
    if (url === "/api/v1/providers") return Promise.resolve(ok({ claude_code: true, codex: false, superseded }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Local system" });
    expect(screen.queryByLabelText("Provider release status")).not.toBeInTheDocument();
    superseded = [{ provider: "claude_code", version: "9.9.9", installed_at: 1, worker_ids: ["daisy"], worker_names: { daisy: "Daisy" }, in_place_worker_ids: [], asked_worker_ids: [] }];
    // A worker change is held, then read again from the same cursor.
    for (let read = 0; read < 2; read += 1) {
      await waitFor(() => expect(sendEvent).toBeDefined());
      await act(async () => {
        const send = sendEvent!;
        sendEvent = undefined;
        send(new Response(JSON.stringify({ events: [{ sequence: 1, kind: "workers_changed", occurred_at: 1 }], next_cursor: 1, reset_required: false }), { status: 200 }));
      });
    }
    expect(await screen.findByLabelText("Provider release status")).toBeVisible();
  } finally {
    window.history.replaceState(null, "", "/");
  }
});

test.each(["Fixture reload terminal", "Refresh everything"])("%s resets the selected renderer without waiting for API reads", async (action) => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const sessionId = "019fedfc-1c30-70e1-a5e2-9a3c94268082";
  const base = bootFetch();
  let holdReads = false;
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.includes("/control-room/events") || holdReads) return new Promise<Response>((_, reject) => {
      init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true });
    });
    if (url === "/api/v1/workers") return Promise.resolve(ok([{ id: "daisy", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/daisy", autostart: false, position: 0, active_session_id: sessionId, running: true, attention_state: "resting", created_at: 1, updated_at: 1 }]));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: sessionId, running: true }] }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  const reset = vi.spyOn(terminalWorkspace, "resetSessionRenderer");
  try {
    // Flush the immediately resolved bootstrap chain and its React effects
    // before attributing any request to redraw. Seeing TerminalView alone can
    // precede authenticated startup effects on a busy CI runner.
    await act(async () => { render(<App />); });
    await screen.findByTestId("terminal-view");
    const previous = screen.getByTestId("terminal-view");
    fetch.mockClear();
    holdReads = true;
    if (action === "Refresh everything") fireEvent.click(screen.getByRole("button", { name: action }));
    else fireEvent.click(screen.getByRole("button", { name: action }));
    expect(reset).toHaveBeenCalledOnce();
    expect(reset).toHaveBeenCalledWith(sessionId);
    // The local reset is synchronous. Yielding here lets unrelated bootstrap
    // reads enter the spy and incorrectly attributes them to the redraw click.
    // Requiring replacement before any await also proves it cannot await API IO.
    expect(screen.getByTestId("terminal-view")).not.toBe(previous);
    expect(screen.getByTestId("terminal-view")).toHaveAttribute("data-session-id", sessionId);
    if (action === "Fixture reload terminal") expect(fetch).not.toHaveBeenCalled();
    expect(fetch.mock.calls.some(([url]) => /\/(start|stop)$/.test(String(url)))).toBe(false);
  } finally { reset.mockRestore(); }
});

test.each(["busy", "malformed"])("conversation scan %s stays in runtime status and clears on recovery", async (failure) => {
  const baseFetch = bootFetch();
  let healthy = false;
  let reads = 0;
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => {
    if (String(input).endsWith("/workers/conversations")) {
      reads += 1;
      return Promise.resolve(healthy ? ok({ workers: [] }) : failure === "busy"
        ? new Response(JSON.stringify({ code: "conversation_scan_busy", message: "busy" }), { status: 503 })
        : ok({}));
    }
    return baseFetch(input);
  }));
  render(<App />);
  const notice = await screen.findByText("Conversation checks unavailable");
  expect(within(screen.getByRole("region", { name: "Runtime and system status" })).getByText("Conversation checks unavailable")).toBe(notice);
  expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent("0");
  healthy = true;
  fireEvent.click(screen.getByRole("button", { name: "Retry conversation checks" }));
  await waitFor(() => expect(screen.queryByText("Conversation checks unavailable")).not.toBeInTheDocument());
  expect(reads).toBe(2);
});

test("workers with nothing to check are counted, not listed one by one", async () => {
  // THE REPORTED SYMPTOM, 2026-09-11: four sleeping workers each got a line
  // saying "this workspace has no Claude conversations yet", pushing the one
  // real signal down the panel. NeverRun and NoTranscripts are explicitly not
  // faults — a worker that has never run has no transcript to check.
  const baseFetch = bootFetch();
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url.endsWith("/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    if (url.endsWith("/workers/conversations")) return Promise.resolve(ok({ workers: [
      { worker_id: "a", name: "ShotCraft", freshness: { state: "unknown", reason: "this workspace has no Claude conversations yet", cause: { kind: "no_transcripts", fault: false } } },
      { worker_id: "b", name: "Aria", freshness: { state: "unknown", reason: "this workspace has no Claude conversations yet", cause: { kind: "never_run", fault: false } } },
      { worker_id: "c", name: "Nexus", freshness: { state: "unknown", reason: "the transcript directory could not be read", cause: { kind: "transcripts_unreadable", fault: true } } },
    ] }));
    return baseFetch(input);
  }));
  render(<App />);

  const summary = await screen.findByText("Conversation history unconfirmed · 1");
  const details = summary.closest("details")!;
  fireEvent.click(summary);
  // The real problem is named...
  expect(within(details).getByText("Nexus")).toBeInTheDocument();
  // ...the two that have nothing to check are not, but are still accounted for,
  // so the panel does not quietly disagree with the diagnostics page.
  expect(within(details).queryByText("ShotCraft")).not.toBeInTheDocument();
  expect(within(details).queryByText("Aria")).not.toBeInTheDocument();
  expect(within(details).getByText(/2 other workers have no transcript to check yet/)).toBeInTheDocument();
});

test("unknown conversation history stays in runtime details and clears without acknowledgement", async () => {
  const baseFetch = bootFetch();
  let recovered = false;
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url.endsWith("/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    if (url.endsWith("/workers/conversations")) return Promise.resolve(ok({ workers: recovered ? [] : [{ worker_id: "new-worker", name: "Petal", freshness: { state: "unknown", reason: "No readable conversation entry" } }] }));
    return baseFetch(input);
  }));
  render(<App />);
  const summary = await screen.findByText("Conversation history unconfirmed · 1");
  const details = summary.closest("details")!;
  expect(details).not.toHaveAttribute("open");
  expect(screen.getByRole("region", { name: "Runtime and system status" })).toContainElement(details);
  expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent("0");
  expect(screen.queryByRole("article", { name: "Worker conversations" })).not.toBeInTheDocument();
  const system = screen.getByRole("button", { name: "System" });
  expect(system).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(system);
  expect(system).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("region", { name: "Runtime and system status" })).toHaveClass("mobile-open");
  fireEvent.click(summary);
  expect(within(details).getByText(/No readable conversation entry/)).toBeInTheDocument();
  recovered = true;
  fireEvent.click(within(details).getByRole("button", { name: "Retry conversation checks" }));
  await waitFor(() => expect(screen.queryByText("Conversation history unconfirmed · 1")).not.toBeInTheDocument());
  fireEvent.click(system);
  expect(system).toHaveAttribute("aria-expanded", "false");
  expect(screen.getByRole("region", { name: "Runtime and system status" })).not.toHaveClass("mobile-open");
});

test.each([false, true])("newer history is runtime evidence while filesystem fault attention is %s", async (fault) => {
  const base = bootFetch();
  let recovered = false;
  const fetch = vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url.endsWith("/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    if (url.endsWith("/workers/conversations")) return Promise.resolve(ok({ workers: recovered ? [] : [
      { worker_id: "stale", name: "Older default", freshness: { state: "stale", newest_conversation: "newer", pinned_last_entry: "2026-09-01T12:00:00Z", newest_last_entry: "2026-09-05T12:00:00Z" } },
      ...(fault ? [{ worker_id: "fault", name: "Unreadable history", freshness: { state: "unknown", cause: { kind: "filesystem", fault: true }, reason: "History cannot be read" } }] : []),
    ] }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);
  const summary = await screen.findByText("Newer conversation history · 1");
  const details = summary.closest("details")!;
  expect(details).not.toHaveAttribute("open");
  expect(screen.getByRole("region", { name: "Runtime and system status" })).toContainElement(details);
  expect(within(details).getByText("Older default")).toBeInTheDocument();
  expect(within(details).getByText(/does not prove the saved conversation is wrong/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent(fault ? "1" : "0");
  const card = screen.queryByRole("article", { name: "Worker conversations" });
  if (fault) {
    expect(card).toHaveTextContent("Unreadable history");
    expect(card).not.toHaveTextContent("Older default");
  } else expect(card).not.toBeInTheDocument();
  recovered = true;
  fireEvent.click(within(details).getByRole("button", { name: "Retry conversation checks" }));
  await waitFor(() => expect(screen.queryByText("Newer conversation history · 1")).not.toBeInTheDocument());
  expect(screen.queryByRole("article", { name: "Worker conversations" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent("0");
  expect(fetch.mock.calls.some(([url]) => /\/(start|stop|resume)$/.test(String(url)))).toBe(false);
});

test("hidden windows defer transcript scans and background status polls until visible", async () => {
  let visibility: DocumentVisibilityState = "hidden";
  const visibilitySpy = vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibility);
  const baseFetch = bootFetch();
  const eventSignals: AbortSignal[] = [];
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    if (String(input).includes("/control-room/events")) {
      const signal = init!.signal!;
      eventSignals.push(signal);
      return new Promise<Response>((_, reject) => signal.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    }
    return baseFetch(input);
  });
  vi.stubGlobal("fetch", fetch);
  try {
    render(<App />);
    await screen.findByRole("button", { name: "Open quick navigation" });
    expect(eventSignals).toHaveLength(0);
    expect(fetch.mock.calls.some(([url]) => String(url).endsWith("/workers/conversations"))).toBe(false);
    expect(fetch.mock.calls.some(([url]) => String(url).endsWith("/runtime/tunnel"))).toBe(false);
    for (const endpoint of ["/runtime/resources", "/orchestration/coordinator", "/integrations/email/awaiting-reply"]) {
      expect(fetch.mock.calls.some(([url]) => String(url).split("?")[0].endsWith(endpoint))).toBe(false);
    }
    visibility = "visible";
    await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(eventSignals).toHaveLength(1);
    expect(eventSignals[0].aborted).toBe(false);
    expect(fetch.mock.calls.some(([url]) => String(url).endsWith("/workers/conversations"))).toBe(true);
    expect(fetch.mock.calls.some(([url]) => String(url).endsWith("/runtime/tunnel"))).toBe(true);
    for (const endpoint of ["/runtime/resources", "/orchestration/coordinator", "/integrations/email/awaiting-reply"]) {
      expect(fetch.mock.calls.some(([url]) => String(url).split("?")[0].endsWith(endpoint))).toBe(true);
    }
    visibility = "hidden";
    await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(eventSignals[0].aborted).toBe(true);
    expect(eventSignals).toHaveLength(1);
    visibility = "visible";
    await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(eventSignals).toHaveLength(2);
    expect(eventSignals[1].aborted).toBe(false);
    cleanup();
    expect(eventSignals[1].aborted).toBe(true);
  } finally {
    cleanup();
    visibilitySpy.mockRestore();
  }
});

test("diagnostics is a single labeled control in the runtime area", async () => {
  const baseFetch = bootFetch();
  let resourceReads = 0;
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) =>
    String(input).endsWith("/runtime/resources")
      ? (resourceReads++, Promise.reject(new Error("Metrics unavailable in this fixture")))
      : String(input).includes("/feedback/reports")
        ? Promise.resolve(ok([]))
        : baseFetch(input)));
  render(<App />);
  const diagnostics = await screen.findByRole("button", { name: "Open diagnostics" });
  expect(screen.getAllByRole("button", { name: "Open diagnostics" })).toHaveLength(1);
  expect(within(screen.getByRole("region", { name: "Runtime and system status" }))
    .getByRole("button", { name: "Open diagnostics" })).toBe(diagnostics);
  expect(diagnostics).toHaveTextContent("Diagnostics");
  await waitFor(() => expect(resourceReads).toBe(1));
  const system = screen.getByRole("button", { name: "System" });
  fireEvent.click(system);
  expect(system).toHaveAttribute("aria-expanded", "true");
  fireEvent.click(diagnostics);
  expect(system).toHaveAttribute("aria-expanded", "false");
  expect(screen.getByRole("region", { name: "Runtime and system status" })).not.toHaveClass("mobile-open");
  expect(await screen.findByRole("heading", { name: "Settings" })).toBeInTheDocument();
  await screen.findByRole("heading", { name: "Know which layer needs attention" });
  const diagnosticHeading = screen.getByRole("heading", { name: "Know which layer needs attention" });
  const backupHeading = screen.getByRole("heading", { name: "Carry your Hive safely" });
  expect(diagnosticHeading.compareDocumentPosition(backupHeading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  await waitFor(() => expect(resourceReads).toBe(2)); // One owner changes to the diagnostic cadence.
  fireEvent.click(screen.getByRole("button", { name: "Refresh now" }));
  await waitFor(() => expect(resourceReads).toBe(3)); // No second read inside Diagnostics.
  fireEvent.change(screen.getByRole("searchbox", { name: "Find a setting" }), { target: { value: "backup" } });
  expect(screen.queryByRole("heading", { name: "Know which layer needs attention" })).not.toBeInTheDocument();
  fireEvent.click(system);
  expect(system).toHaveAttribute("aria-expanded", "true");
  fireEvent.click(diagnostics);
  expect(system).toHaveAttribute("aria-expanded", "false");
  expect(screen.getByRole("searchbox", { name: "Find a setting" })).toHaveValue("");
  await screen.findByRole("heading", { name: "Know which layer needs attention" });
  fireEvent.click(system);
  // The Queues entry itself, from the Settings list already on screen: going
  // through the Settings button would close the panel before Queues was asked.
  fireEvent.click(queuesEntry());
  expect(system).toHaveAttribute("aria-expanded", "false");
  expect(await screen.findByRole("heading", { name: "Queues", level: 2 })).toBeInTheDocument();
});

test("a detached window keeps the controls belonging to what it shows", async () => {
  // The operator: "while secondary screens don't need to show the control areas
  // (needs you, tasks, etc) it still needs the filters, worker picker, etc.
  // This is the popped out worker panel with no way to change workers."
  //
  // So the rail survives detachment carrying the surface's own controls, and
  // loses the navigation between surfaces — which is what it was detached from.
  window.history.replaceState({}, "", "/?surface=workers&detached=1");
  const fetch = bootFetch();
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  await screen.findByRole("complementary", { name: "Workers controls" });
  // Navigation between surfaces is gone: this window is one surface.
  expect(screen.queryByRole("navigation", { name: "Primary" })).not.toBeInTheDocument();
});

/**
 * Held work has to disappear when the hold does.
 *
 * It was read once at sign-in, under a comment claiming it was polled. So a
 * card outlived the thing it described by an hour: every refusal in the
 * database was cleared, Queen was working, and "Needs you" still said she could
 * not review. An attention queue that shows resolved items is worse than an
 * empty one, because the next real item looks exactly like the stale one.
 */
test("stops showing held work once the coordinator is holding none", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let holding = true;
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok({
      operator: { id: "operator-1", display_name: "Bea" },
      hive: { id: "hive-1", name: "Meadow Hive", operator_id: "operator-1", apiary_id: null },
    }));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    if (url === "/api/v1/integrations/jira/bindings") return Promise.resolve(ok([]));
    if (url === "/api/v1/apiary/join-links") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/orchestration/coordinator")) return Promise.resolve(ok({
      completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 0,
      stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 0,
      last_action_at: null, automatic_start_admission: "allowed", automatic_start_batch_limit: 1,
      held: holding
        ? [{ kind: "delivery_held_unsent_text", subject: "queen-review", worker_name: null, reason: "Queen's prompt holds text that was typed but never sent", first_observed_at: 1_787_402_241, observations: 172 }]
        : [],
    }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/integrations/jira/task-links")) return Promise.resolve(ok([]));
    if (url.includes("/api/v1/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  await screen.findByRole("heading", { name: "Nothing needs your attention" });
  expect(screen.queryByText(/Queen cannot review/)).not.toBeInTheDocument();
  await openFromSettings("Queues");
  expect(await screen.findByText("Last observed hold: unsent text")).toBeInTheDocument();

  // Queen's prompt is cleared and the delivery lands; the coordinator holds
  // nothing. Nothing else in the page changes.
  holding = false;
  await vi.advanceTimersByTimeAsync(21_000);

  await waitFor(() => expect(screen.queryByText("Last observed hold: unsent text")).not.toBeInTheDocument());
  vi.useRealTimers();
});

/**
 * "It says (0) needs you items when that is on the page."
 *
 * Ordinary held work now belongs to Queues. It must leave both the attention
 * page and its badge, without disappearing from the system's waiting evidence.
 */
test.each(["delivery_held_open_prompt", "wake_not_admitted"])("%s remains visible without inflating Needs you attention", async (kind) => {
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok({
      operator: { id: "operator-1", display_name: "Bea" },
      hive: { id: "hive-1", name: "Meadow Hive", operator_id: "operator-1", apiary_id: null },
    }));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    if (url === "/api/v1/integrations/jira/bindings") return Promise.resolve(ok([]));
    if (url === "/api/v1/apiary/join-links") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/orchestration/coordinator")) return Promise.resolve(ok({
      completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 0,
      stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 0,
      last_action_at: null, automatic_start_admission: "allowed", automatic_start_batch_limit: 1,
      held: [{ kind, subject: "task-brief:t1", worker_name: "Claude Shared Config", reason: "a briefing is waiting", first_observed_at: 1_787_402_241, observations: 4 }],
    }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/integrations/jira/task-links")) return Promise.resolve(ok([]));
    if (url.includes("/api/v1/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  await screen.findByRole("heading", { name: "Nothing needs your attention" });
  await waitFor(() => expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent("0"));
  expect(screen.queryByText(/has work waiting behind a prompt/)).not.toBeInTheDocument();
  if (kind === "wake_not_admitted") {
    const runtime = screen.getByRole("region", { name: "Runtime and system status" });
    expect(within(runtime).getByLabelText("Worker start safeguards")).toBeInTheDocument();
    expect(screen.queryByLabelText("Work held by system safeguards")).not.toBeInTheDocument();
    return;
  }
  await openFromSettings("Queues");
  expect(await screen.findByText("Last observed hold: prompt not ready")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Claude Shared Config" })).toBeInTheDocument();
});

test("a blocked task's age stays in Queues without operator attention", async () => {
  // THE BADGE MUST NOT DISAGREE WITH THE PAGE. The escalation was computed,
  // handed to the inbox as additionalPendingCount, and left out of the count —
  // so its card rendered while "Needs you" read 0. A badge that disagrees with
  // the page teaches the operator to stop believing the badge, which is the one
  // thing it has to do. It also silenced the push for it, because the watermark
  // only quiets sources the count knows about.
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok({
      operator: { id: "operator-1", display_name: "Bea" },
      hive: { id: "hive-1", name: "Meadow Hive", operator_id: "operator-1", apiary_id: null },
    }));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    if (url === "/api/v1/integrations/jira/bindings") return Promise.resolve(ok([]));
    if (url === "/api/v1/apiary/join-links") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/orchestration/coordinator")) return Promise.resolve(ok({
      completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 0,
      stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 0,
      last_action_at: null, automatic_start_admission: "allowed", automatic_start_batch_limit: 1,
      held: [],
      blocked_escalations: [{ task_id: "019fedfc-1c30-70e1-a5e2-9a3c94268099", title: "A task nobody has come back to", worker_name: "Platform", workspace: "/workspace/platform", blocked_for_seconds: 50_400 }],
    }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/integrations/jira/task-links")) return Promise.resolve(ok([]));
    if (url.includes("/api/v1/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  await screen.findByRole("button", { name: /^Needs you/ });
  expect(screen.queryByText(/A task nobody has come back to/)).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent("0");
  await openFromSettings("Queues");
  expect(await screen.findByText("A task nobody has come back to")).toBeInTheDocument();
  expect(screen.getByText(/Age alone does not require your approval/)).toBeInTheDocument();
});

test.each([
  ["reload", "queues", true],
  ["back_forward", "queues", true],
  ["navigate", "queues", false],
  ["reload", null, false],
  ["reload", "invalid", false],
] as const)("opening preference respects %s restoration with saved page %s", async (type, saved, preserved) => {
  const navigationSpy = vi.spyOn(window.performance, "getEntriesByType").mockReturnValue([
    { type } as PerformanceNavigationTiming,
  ]);
  if (saved) window.sessionStorage.setItem("swarm-next.surface.v1", saved);
  const base = bootFetch();
  let finishPreference: ((response: ReturnType<typeof ok>) => void) | undefined;
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => {
    if (String(input).includes("/preferences/start-surface")) {
      return new Promise<ReturnType<typeof ok>>((resolve) => { finishPreference = resolve; });
    }
    return base(input);
  }));
  try {
    render(<App />);
    await waitFor(() => expect(finishPreference).toBeDefined());
    await act(async () => { finishPreference!(ok({ start_surface: "decisions" })); });
    expect(screen.getByRole("heading", { name: preserved ? "Queues" : "Needs you", level: 2 })).toBeVisible();
    expect(screen.queryByTestId("terminal-view")).not.toBeInTheDocument();
  } finally {
    cleanup();
    navigationSpy.mockRestore();
  }
});

test("a late opening-screen preference cannot undo explicit Queue navigation", async () => {
  const base = bootFetch();
  let finishPreference: ((response: ReturnType<typeof ok>) => void) | undefined;
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => {
    if (String(input).includes("/preferences/start-surface")) {
      return new Promise<ReturnType<typeof ok>>((resolve) => { finishPreference = resolve; });
    }
    return base(input);
  }));
  render(<App />);
  await screen.findByRole("button", { name: /^Needs you/ });
  await waitFor(() => expect(finishPreference).toBeDefined());
  await openFromSettings("Queues");
  expect(await screen.findByRole("heading", { name: "Queues", level: 2 })).toBeVisible();
  await act(async () => { finishPreference!(ok({ start_surface: "decisions" })); });
  expect(screen.getByRole("heading", { name: "Queues", level: 2 })).toBeVisible();
});

test("a queued briefing is shown but does not inflate the Needs you count", async () => {
  // THE DESIGN DECISION THIS HOLDS. Every reason a briefing is held is a queue
  // behaving correctly, and they clear themselves — two on this Hive went to
  // zero within minutes with nothing done about them. Badging a self-resolving
  // state is how an operator learns to distrust the badge, and the badge only
  // works while they believe it. So it renders, and the count stays 0.
  let coordinatorState: "ready" | "failed" | "empty" = "ready";
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok({
      operator: { id: "operator-1", display_name: "Bea" },
      hive: { id: "hive-1", name: "Meadow Hive", operator_id: "operator-1", apiary_id: null },
    }));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (["/api/v1/workers", "/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    if (url === "/api/v1/integrations/jira/bindings") return Promise.resolve(ok([]));
    if (url === "/api/v1/apiary/join-links") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/orchestration/coordinator") && coordinatorState === "failed") return Promise.reject(new Error("offline"));
    if (url.includes("/api/v1/orchestration/coordinator") && coordinatorState === "empty") return Promise.resolve(ok({ held: [], held_briefings: [], blocked_escalations: [], recovery: { items: [], truncated: false } }));
    if (url.includes("/api/v1/orchestration/coordinator")) return Promise.resolve(ok({
      completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 0,
      stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 0,
      last_action_at: null, automatic_start_admission: "allowed", automatic_start_batch_limit: 1,
      held: [], blocked_escalations: [],
      held_briefings: [{ task_id: "019fedfc-1c30-70e1-a5e2-9a3c94268099", title: "Reconcile the household roster", worker_id: "w1", worker_name: "Platform", queued_at: Math.floor(Date.now() / 1000) - 7_200, reason: "waiting_its_turn", blocked_by: "Backfill the contact index" }],
    }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/integrations/jira/task-links")) return Promise.resolve(ok([]));
    if (url.includes("/api/v1/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  // NOT ON NEEDS YOU. The card's own text is "Nothing is wrong with these —
  // Swarm is holding them until the worker is free", printed under a heading
  // promising things that need the operator. Their words on seeing it: "some of
  // this is queue items not needs you items."
  await screen.findByRole("button", { name: /^Needs you/ });
  expect(screen.queryByText("One briefing is queued")).not.toBeInTheDocument();
  // The badge is unmoved, which was this test's original claim and still holds.
  expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent("0");

  // STILL DISCOVERABLE, on the surface whose docstring says it exists to hold
  // exactly this. Deleting it would trade one defect for a blind spot: nothing
  // else under web/src reads held briefings.
  // Queues opens from Settings now; the entry there carries the count.
  // ⚠️ AWAITED, NOT READ AT ONCE. The poll starts when the session token
  // arrives, and the Needs you button does not wait for it, so on a slow
  // runner the button can be there before the request is. Read at once, this
  // failed CI on 2026-10-19 (run 39308736690) and 4 of 12 runs on one core.
  await waitFor(() => expect(fetch.mock.calls.some(([url]) => String(url) === "/api/v1/orchestration/coordinator?include_review=false")).toBe(true));
  await openFromSettings("Queues");
  expect(await screen.findByText("One briefing is queued")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Queues", level: 2 })).toBeVisible();
  expect(screen.getByText("Who has the next move")).toBeVisible();
  expect(queuesEntry()).toHaveTextContent("1");
  await waitFor(() => expect(fetch.mock.calls.some(([url]) => String(url) === "/api/v1/orchestration/coordinator")).toBe(true));

  const refresh = async () => {
    await act(async () => {
      Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
      document.dispatchEvent(new Event("visibilitychange"));
      Object.defineProperty(document, "visibilityState", { configurable: true, value: "visible" });
      document.dispatchEvent(new Event("visibilitychange"));
    });
  };
  coordinatorState = "failed";
  await refresh();
  expect(await screen.findByText(/Coordination status could not refresh/)).toBeInTheDocument();
  expect(screen.getByText("One briefing is queued")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /^Needs you/ }));
  expect(screen.getByText(/Coordination status could not refresh/)).toBeInTheDocument();
  expect(screen.queryByText("Nothing needs your attention")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^Needs you/ })).toHaveTextContent("0");

  coordinatorState = "empty";
  // SYNCHRONOUSLY, both clicks. Opening Queues starts its own read of the
  // coordinator, and any await here lets that read land and clear the failure
  // before Retry is looked for; awaiting openFromSettings did exactly that.
  fireEvent.click(within(screen.getByRole("navigation", { name: "Primary" })).getByRole("button", { name: "Settings" }));
  fireEvent.click(queuesEntry());
  const requestsBeforeRetry = fetch.mock.calls.length;
  fireEvent.click(await screen.findByRole("button", { name: "Retry queue details" }));
  expect(await screen.findByText("Nothing is waiting on anyone.")).toBeInTheDocument();
  // Only the coordinator's: other surfaces keep polling, and on a slow runner
  // /api/v1/apiary/takeovers landed in this window in 4 of 7 runs on one core.
  // The claim is that Retry asks once, not that nothing else does.
  const retryRequests = fetch.mock.calls
    .slice(requestsBeforeRetry)
    .filter(([url]) => String(url).includes("/api/v1/orchestration/coordinator"));
  expect(retryRequests).toHaveLength(1);
  expect(String(retryRequests[0][0])).toContain("/api/v1/orchestration/coordinator");
  expect(retryRequests[0][1]?.method ?? "GET").toBe("GET");
  expect(screen.queryByRole("button", { name: "Retry queue details" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /^Needs you/ }));
  expect(await screen.findByText("Nothing needs your attention")).toBeInTheDocument();
  expect(screen.queryByText(/Coordination status could not refresh/)).not.toBeInTheDocument();
  await openFromSettings("Queues");
  expect(await screen.findByText("Nothing is waiting on anyone.")).toBeInTheDocument();
  expect(screen.queryByText("One briefing is queued")).not.toBeInTheDocument();
  expect(queuesEntry()).toHaveTextContent("0");
});

/**
 * The Needs you button for a worker that never started must actually start it.
 *
 * The operator routed two tasks to a sleeping Voice Bridge worker, saw the
 * "assigned work that never started" card, pressed its button, and reported:
 * "there was an option in needs you to open it and that did nothing either."
 *
 * It did nothing for two reasons on one line. App called
 * openWorker(worker.id) — openWorker takes a SESSION id, and every other call
 * site passes active_session_id — and a sleeping worker has no session, so the
 * correct id would have been undefined too. The card's own sentence is "Wake it
 * yourself and it picks up from there"; nothing behind the button could wake
 * anything.
 */
test("waking a stalled worker from Needs you actually starts it", async () => {
  const sleeping = {
    id: "worker-voice-bridge", name: "Voice Bridge", role: "worker",
    workspace: "/home/op/projects/voice-bridge", provider: "claude_code",
    autostart: false, running: false, active_session_id: null,
    attention_state: "sleeping", position: 0,
  };
  let started: string | undefined;
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url.endsWith("/start")) { started = url; return Promise.resolve(ok({ ...sleeping, running: true, active_session_id: "session-vb" })); }
    if (url === "/health") return Promise.resolve(ok({ status: "ok", version: "0.1.0" }));
    if (url === "/api/v1/auth/session") return Promise.resolve(ok({}));
    if (url.endsWith("/integrations/email/awaiting-reply")) return Promise.resolve(ok([]));
    if (url === "/api/v1/hive") return Promise.resolve(ok({
      operator: { id: "operator-1", display_name: "Bea" },
      hive: { id: "hive-1", name: "Meadow Hive", operator_id: "operator-1", apiary_id: null },
    }));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [] }));
    if (url === "/api/v1/workers") return Promise.resolve(ok([sleeping]));
    if (["/api/v1/workspaces", "/api/v1/tasks", "/api/v1/decisions"].includes(url)) return Promise.resolve(ok([]));
    if (url === "/api/v1/integrations/jira/bindings") return Promise.resolve(ok([]));
    if (url === "/api/v1/apiary/join-links") return Promise.resolve(ok([]));
    if (url.includes("/api/v1/control-room/events")) return new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    if (url.includes("/api/v1/orchestration/queen-policy")) return Promise.resolve(ok({ at_hive: "coordinate", away: "coordinate", night_watch: "local_execution" }));
    if (url.includes("/api/v1/orchestration/coordinator")) return Promise.resolve(ok({
      completed_actions: 0, queen_calls_avoided: 0, uncertain_actions: 0, queued_actions: 0,
      stale_attention_actions: 0, worker_exit_attention_actions: 0, unstarted_attention_actions: 1,
      last_action_at: null, automatic_start_admission: "allowed", automatic_start_batch_limit: 1,
      held: [{ kind: "wake_uncertain", subject: "task", worker_name: "Voice Bridge",
               reason: "Swarm could not confirm this worker woke",
               first_observed_at: 1_788_036_057, observations: 3 }],
    }));
    if (url.includes("/api/v1/providers")) return Promise.resolve(ok({ claude_code: true, codex: false }));
    if (url.includes("/api/v1/preferences/presentation/desktop")) return Promise.resolve(ok({ device_class: "desktop", color_theme: "light", terminal_keys_visible: true, configured: true }));
    if (url.includes("/api/v1/integrations/jira/task-links")) return Promise.resolve(ok([]));
    if (url.includes("/api/v1/preferences/start-surface")) return Promise.resolve(ok({ start_surface: "decisions" }));
    return Promise.resolve(ok({ policy: "important_only", subscription_count: 0 }));
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  // The verb names the act, because there is nothing to "open" on a worker
  // with no session.
  const wake = await screen.findByRole("button", { name: "Wake Voice Bridge" });
  fireEvent.click(wake);

  await waitFor(() => expect(started).toBe("/api/v1/workers/worker-voice-bridge/start"));
});

/**
 * ADR 0176, the operator's ask: "I should just approve it, add the comment
 * approve and merge". One press sends their edited words; the review leaves
 * Needs you, and what happened to it stays on screen.
 */
test("an owed review is approved and merged from Needs you in the operator's words", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "decisions");
  const base = bootFetch();
  let submitted = false;
  const owed = {
    task_id: "task-42",
    url: "https://github.com/acme/petal/pull/42",
    reference: "acme/petal#42",
    title: "Review acme/petal#42: Make the petals bloom",
    requested_by: "sorrel",
    worker_name: "Petal",
    notes: "It renames the stem.",
    owed_since: 1_792_700_000,
    proposal: { verdict: "approve", comment: "Why is the old name still exported?", head_sha: "a".repeat(40), proposed_at: 1_792_700_100 },
    submission: null,
  };
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/api/v1/integrations/github/reviews-owed/task-42/submit") {
      submitted = true;
      return Promise.resolve(ok({ state: "merged", outcome: "Approved and merged." }));
    }
    if (url === "/api/v1/integrations/github/reviews-owed") return Promise.resolve(ok(submitted ? [] : [owed]));
    if (url.includes("/control-room/events")) return new Promise<Response>((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  const comment = await screen.findByRole("textbox", { name: "Comment to sorrel, posted as you" });
  fireEvent.change(comment, { target: { value: "Approved. Why is the old name still exported?" } });
  fireEvent.click(screen.getByRole("button", { name: "Approve and merge" }));

  expect(await screen.findByRole("heading", { name: "acme/petal#42 reviewed" })).toBeInTheDocument();
  expect(screen.getByText("Approved and merged.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Approve and merge" })).not.toBeInTheDocument();
  expect(fetch).toHaveBeenCalledWith(
    "/api/v1/integrations/github/reviews-owed/task-42/submit",
    expect.objectContaining({ method: "POST", body: JSON.stringify({ verdict: "approve", comment: "Approved. Why is the old name still exported?" }) }),
  );

  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  await waitFor(() => expect(screen.queryByRole("heading", { name: "acme/petal#42 reviewed" })).not.toBeInTheDocument());
});

/**
 * ADR 0177, the operator's ask: a reply they approve reaches the ticket at
 * once. One press posts their edited words and resolves the ticket; the card
 * leaves Needs you and says what Jira did.
 */
test("a drafted Jira reply is posted and resolved from Needs you in the operator's words", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "decisions");
  const base = bootFetch();
  let posted = false;
  const reply = {
    task_id: "task-204",
    issue_key: "HELP-204",
    project_name: "Help Desk",
    title: "The garden map will not load on a phone",
    worker_name: "Garden",
    requester_name: "Robin Vale",
    body: "The map loads again on phones.",
    drafted_at: 1_792_700_000,
    resolution_held: true,
    resolution_waiting: false, open_work: [],
    posted: null,
    queen_may_post_as: [],
  };
  const fetch = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/api/v1/integrations/jira/replies/task-204/post") {
      posted = true;
      return Promise.resolve(ok({ state: "delivered", error: null, resolution: "delivered" }));
    }
    if (url === "/api/v1/integrations/jira/replies") return Promise.resolve(ok(posted ? [] : [reply]));
    if (url.includes("/control-room/events")) return new Promise<Response>((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);
  render(<App />);

  const body = await screen.findByRole("textbox", { name: "Draft reply for HELP-204" });
  fireEvent.change(body, { target: { value: "The map loads again on phones. Reload the page." } });
  fireEvent.click(screen.getByRole("button", { name: "Post reply and resolve" }));

  expect(await screen.findByRole("heading", { name: "Reply posted on HELP-204" })).toBeInTheDocument();
  expect(screen.getByText("Jira has the reply. The ticket is resolved.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Post reply and resolve" })).not.toBeInTheDocument();
  expect(fetch).toHaveBeenCalledWith(
    "/api/v1/integrations/jira/replies/task-204/post",
    expect.objectContaining({ method: "POST", body: JSON.stringify({ body: "The map loads again on phones. Reload the page.", resolve: true, staff_only: false }) }),
  );

  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  await waitFor(() => expect(screen.queryByRole("heading", { name: "Reply posted on HELP-204" })).not.toBeInTheDocument());
});

/**
 * Operator, 2026-12-29: "this 'open task' doesn't open the actual task and just
 * goes to the task board". The ticket's task had finished after the page loaded,
 * so the board held no such task.
 */
test("Open the task shows a task that finished since the page loaded, over Needs you", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "decisions");
  const base = bootFetch();
  const reply = {
    task_id: "task-204", issue_key: "HELP-204", project_name: "Help Desk", title: "The garden map will not load",
    worker_name: "Garden", requester_name: "Robin Vale", body: "It loads again.", drafted_at: 1_792_700_000,
    resolution_held: true, resolution_waiting: false, open_work: [], posted: null, queen_may_post_as: [],
  };
  let finished: unknown[] = [];
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = String(input);
    if (url === "/api/v1/integrations/jira/replies") return Promise.resolve(ok([reply]));
    if (url.includes("/api/v1/tasks/settled")) return Promise.resolve(ok(finished));
    if (url.includes("/control-room/events")) return new Promise<Response>((_, reject) => init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true }));
    return base(input);
  }));
  render(<App />);
  const open = await screen.findByRole("button", { name: "Open the task" });

  fireEvent.click(open);
  expect(await screen.findByText(/That task could not be found/)).toBeInTheDocument();

  finished = [{
    id: "task-204", title: "The garden map will not load", description: "", priority: "normal", workspace: "/workspace",
    state: "completed", position: 1, assigned_worker_id: null, created_at: 1, updated_at: 2,
  }];
  fireEvent.click(open);
  expect(await screen.findByRole("dialog")).toBeInTheDocument();
  expect(screen.getByDisplayValue("The garden map will not load")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Reply on HELP-204", hidden: true })).toBeInTheDocument();
  expect(screen.queryByText(/That task could not be found/)).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Show on the board" }));
  expect(await screen.findByRole("article", { name: "The garden map will not load" })).toBeInTheDocument();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

/**
 * Operator, 2026-09-13, asked whether the hamburger was the most obvious icon
 * and then chose the answer: "it should be a up/down chevron".
 *
 * A chevron earns its place only by pointing the right way, and an inverted one
 * is invisible in a diff and in a screenshot — it still looks like a chevron.
 * Tucked, it must point DOWN, because the navigation band comes down into the
 * space under this header. Shown, it must point UP, because that is where the
 * band goes.
 *
 * The direction is read from the path's first vertical delta rather than from
 * the whole `d`, so moving or resizing the glyph does not fail this, and
 * flipping it does.
 */
function chevronDirection(button: HTMLElement): "up" | "down" {
  const d = button.querySelector("path")?.getAttribute("d") ?? "";
  const delta = /l\s*-?[\d.]+\s*(-?[\d.]+)/.exec(d);
  if (!delta) throw new Error(`no relative vertical delta in path: ${d}`);
  return Number(delta[1]) > 0 ? "down" : "up";
}

test("the phone navigation chevron points the way the navigation will move", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const daisySession = "019fedfc-1c30-70e1-a5e2-9a3c94268082";
  const base = bootFetch();
  const fetch = vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url === "/api/v1/workers") return Promise.resolve(ok([
      { id: "daisy", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/daisy", autostart: false, position: 0, active_session_id: daisySession, running: true, attention_state: "resting", created_at: 1, updated_at: 1 },
    ]));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: daisySession, running: true }] }));
    return base(input);
  });
  vi.stubGlobal("fetch", fetch);

  render(<App />);

  // Starts tucked — the terminal screen opens with the navigation away — so
  // the tap will bring the band back down.
  const tucked = await screen.findByRole("button", { name: "Show navigation" });
  expect(tucked).toHaveAttribute("aria-expanded", "false");
  expect(chevronDirection(tucked)).toBe("down");

  fireEvent.click(tucked);

  // Now shown, so the tap will send it back up.
  const shown = await screen.findByRole("button", { name: "Hide navigation" });
  expect(shown).toHaveAttribute("aria-expanded", "true");
  expect(chevronDirection(shown)).toBe("up");
});

/**
 * Operator, emailed from a phone: "Needs you" was not obvious without dropping
 * the menu down. On the terminal screen the navigation starts tucked, and its
 * count went with it, so the button that brings it back carries the count, in
 * words for a screen reader and on its corner for the eye. Shown, the
 * navigation's own Needs you carries it, so the button stops.
 */
test("the tucked phone navigation button carries Needs you's count", async () => {
  window.sessionStorage.setItem("swarm-next.surface.v1", "workers");
  const daisySession = "019fedfc-1c30-70e1-a5e2-9a3c94268082";
  const base = bootFetch();
  vi.stubGlobal("fetch", vi.fn((input: string | URL | Request) => {
    const url = String(input);
    if (url === "/health") return Promise.resolve(ok({ status: "degraded", version: "0.1.0", database_recovery_required: true }));
    if (url === "/api/v1/workers") return Promise.resolve(ok([
      { id: "daisy", hive_id: "hive-1", name: "Daisy", role: "worker", provider: "claude_code", workspace: "/daisy", autostart: false, position: 0, active_session_id: daisySession, running: true, attention_state: "resting", created_at: 1, updated_at: 1 },
    ]));
    if (url === "/api/v1/terminal/sessions") return Promise.resolve(ok({ type: "sessions", sessions: [{ session_id: daisySession, running: true }] }));
    return base(input);
  }));

  render(<App />);

  const tucked = await screen.findByRole("button", { name: "Show navigation, 1 waiting for you" });
  expect(tucked).toHaveAttribute("aria-expanded", "false");
  expect(tucked.querySelector(".nav-menu-waiting")).toHaveTextContent("1");

  fireEvent.click(tucked);

  const shown = await screen.findByRole("button", { name: "Hide navigation" });
  expect(shown.querySelector(".nav-menu-waiting")).toBeNull();
  expect(screen.getByRole("button", { name: /Needs you 1 waiting for you/ })).toBeInTheDocument();
});

/**
 * ⚠️ THE ONE DEVICE BRANCH, EXERCISED BOTH WAYS.
 *
 * A grep for device conditionals across this app — ontouchstart, matchMedia,
 * maxTouchPoints, coarse — finds exactly one that changes behaviour, and until
 * now every test run took the same side of it, because a headless run has no
 * coarse pointer. A branch only ever executed one way is not covered by the
 * suite passing; it is merely never taken.
 */
test("a touch device does not get keyboard focus that would cover the terminal", () => {
  // Focusing an input on a phone summons the on-screen keyboard over half the
  // view the operator just asked to look at.
  // jsdom has no matchMedia, so it is stubbed rather than spied on.
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === "(pointer: coarse)",
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }) as MediaQueryList);

  expect(shouldFocusTerminalInput()).toBe(false);
  vi.unstubAllGlobals();
});

test("a pointer device still gets focus, so the terminal is typeable at once", () => {
  // jsdom has no matchMedia, so it is stubbed rather than spied on.
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }) as MediaQueryList);

  expect(shouldFocusTerminalInput()).toBe(true);
  vi.unstubAllGlobals();
});

test("a browser without matchMedia is treated as a pointer device, not a touch one", () => {
  // The optional call returns undefined where matchMedia is absent, and
  // `!undefined?.matches` is true. Guessing touch instead would silently stop
  // focusing the terminal everywhere the API is missing.
  const original = window.matchMedia;
  Reflect.deleteProperty(window, "matchMedia");

  expect(shouldFocusTerminalInput()).toBe(true);

  Object.defineProperty(window, "matchMedia", { value: original, configurable: true, writable: true });
});
