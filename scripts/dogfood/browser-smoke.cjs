#!/usr/bin/env node

const fs = require("node:fs/promises");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require("playwright");

const baseUrl = process.env.SWARM_BASE_URL || "http://127.0.0.1:8766";
const operatorToken = process.env.SWARM_OPERATOR_TOKEN;
const browserExecutable = process.env.SWARM_BROWSER_EXECUTABLE;
const outputRoot = process.env.SWARM_BROWSER_EVIDENCE || path.resolve("dist", "browser-smoke");
const compactOutput = process.env.SWARM_BROWSER_COMPACT === "1";
const resultPath = process.env.SWARM_BROWSER_RESULT;
const memberOnly = process.env.SWARM_BROWSER_MEMBER_ONLY === "1";
const skipIntake = process.env.SWARM_BROWSER_SKIP_INTAKE === "1";

if (!operatorToken) {
  throw new Error("SWARM_OPERATOR_TOKEN is required");
}

const configuredSurfaces = [
  { name: "desktop", viewport: { width: 1440, height: 900 }, mobile: false },
  { name: "mobile", viewport: { width: 412, height: 915 }, mobile: true },
];
const requestedSurfaceNames = new Set((process.env.SWARM_BROWSER_SURFACES || "desktop,mobile").split(",").map((name) => name.trim()).filter(Boolean));
const surfaces = configuredSurfaces.filter((surface) => requestedSurfaceNames.has(surface.name));
if (!surfaces.length) throw new Error("SWARM_BROWSER_SURFACES must include desktop or mobile");

// A desktop opens Settings from the header's menu, and its rail entry shows
// only while it is in Settings (ADR 0356). A phone keeps the rail entry.
async function openSettings(page) {
  const entry = page.getByRole("navigation", { name: "Primary" }).getByRole("button", { name: "Settings", exact: true });
  if (await entry.isVisible()) return entry.click();
  await page.getByRole("button", { name: "Menu", exact: true }).click();
  await page.getByRole("menuitem", { name: "Settings", exact: true }).click();
  await page.getByRole("menuitem", { name: "Your Hive", exact: true }).click();
}

// Queues and Apiary open from the top of the Settings list, not the primary
// navigation (since 2026-12-03), so reaching either is Settings, then its entry.
async function openFromSettings(page, entry) {
  await openSettings(page);
  await page.getByRole("navigation", { name: "Settings sections" }).getByRole("button", { name: entry }).click();
}

async function main() {
  await fs.mkdir(outputRoot, { recursive: true });
  const browser = await chromium.launch({
    headless: true,
    ...(browserExecutable ? { executablePath: browserExecutable } : {}),
  });
  const results = [];
  const keeperRoutingResults = [];
  const memberResults = [];
  const personalHiveResults = [];
  try {
    if (!memberOnly) for (const surface of surfaces) results.push(await checkSurface(browser, surface));
    for (const surface of surfaces) {
      keeperRoutingResults.push(await checkKeeperRoutingSurface(browser, surface));
      memberResults.push(await checkMemberSurface(browser, surface));
      personalHiveResults.push(await checkPersonalHiveSurface(browser, surface));
    }
  } finally {
    await browser.close();
  }
  const browserRestartPersistence = memberOnly ? [] : await verifyBrowserRestartPersistence();
  const report = { baseUrl, results, keeperRoutingResults, memberResults, personalHiveResults, browserRestartPersistence };
  const output = compactOutput ? {
    baseUrl,
    surfaces: results.map(({ surface, status, surfaces, accessibleControlCount, apiaryGuideSteps }) => ({
      surface, status, surfaces, accessibleControlCount, apiaryGuideSteps,
    })),
    keeperRoutingSurfaces: keeperRoutingResults,
    memberSurfaces: memberResults,
    personalHiveSurfaces: personalHiveResults,
    browserRestartPersistence,
  } : report;
  const serialized = `${JSON.stringify(output, null, 2)}\n`;
  if (resultPath) await fs.writeFile(resultPath, serialized, "utf8");
  process.stdout.write(serialized);
}

async function checkKeeperRoutingSurface(browser, surface) {
  const context = await browser.newContext({
    viewport: surface.viewport,
    isMobile: surface.mobile,
    hasTouch: surface.mobile,
    ...(surface.mobile ? { userAgent: "Mozilla/5.0 (Linux; Android 15; Swarm Dogfood) AppleWebKit/537.36 Chrome/140 Mobile Safari/537.36" } : {}),
  });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  page.on("pageerror", (error) => errors.push(error.message));
  const fulfill = (route, payload) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(payload) });
  await page.route("**/api/v1/hive", (route) => fulfill(route, {
    operator: { id: "visual-keeper-operator", display_name: "Bea" },
    hive: { id: "visual-keeper-hive", name: "Meadow Hive", operator_id: "visual-keeper-operator", apiary_id: "visual-apiary" },
    apiary_context: { mode: "federated", apiary: { id: "visual-apiary", name: "Grand Garden", keeper_operator_id: "visual-keeper-operator", shared_work_backend: "jira" }, local_role: "keeper" },
  }));
  await page.route("**/api/v1/apiary/members", (route) => fulfill(route, [
    { hive_id: "visual-keeper-hive", hive_name: "Meadow Hive", operator_id: "visual-keeper-operator", operator_display_name: "Bea", role: "keeper", is_local: true },
    { hive_id: "visual-member-hive", hive_name: "Clover Hive", operator_id: "visual-member-operator", operator_display_name: "Cora", role: "member", is_local: false },
  ]));
  await page.route("**/api/v1/apiary/jira-projects", (route) => fulfill(route, []));
  await page.route("**/api/v1/apiary/shared-work", (route) => fulfill(route, []));
  await page.route("**/api/v1/apiary/tasks", (route) => fulfill(route, []));
  await page.route("**/api/v1/apiary/stewardships", (route) => fulfill(route, []));
  await page.route("**/api/v1/apiary/handoffs", (route) => fulfill(route, []));

  try {
    await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
    const tokenInput = page.getByLabel("Operator token");
    if (await tokenInput.isVisible().catch(() => false)) {
      await tokenInput.fill(operatorToken);
      await page.getByRole("button", { name: "Unlock Swarm" }).click();
    }
    await page.getByRole("button", { name: /Workers/ }).waitFor();
    errors.length = 0;
    await openFromSettings(page, /^Apiary/);
    await page.getByRole("heading", { name: "Grand Garden" }).waitFor();
    await page.getByRole("button", { name: "Create shared task" }).click();
    const form = page.getByRole("form", { name: "Create shared Apiary task" });
    await form.waitFor();
    await form.getByLabel(/Route to Hive/).selectOption("visual-member-hive");
    await form.getByText("The selected Hive owns this work. Her Queen chooses the private worker and repository.").waitFor();
    if (await form.getByLabel(/worker/i).count()) throw new Error(`${surface.name}/keeper-routing: private worker selector rendered`);
    const dimensions = await page.evaluate(() => ({ scrollWidth: document.documentElement.scrollWidth, clientWidth: document.documentElement.clientWidth }));
    if (dimensions.scrollWidth > dimensions.clientWidth + 1) {
      throw new Error(`${surface.name}/keeper-routing: horizontal overflow ${dimensions.scrollWidth}px > ${dimensions.clientWidth}px`);
    }
    const accessibleControlCount = await verifyAccessibleControls(page, `${surface.name}/keeper-routing`);
    await form.scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-keeper-routing.png`), fullPage: true });
    if (errors.length) throw new Error(`${surface.name}/keeper-routing: browser errors: ${errors.join(" | ")}`);
    return { surface: surface.name, ...dimensions, accessibleControlCount, destination: "Clover Hive", status: "passed" };
  } finally {
    await context.close();
  }
}

async function checkPersonalHiveSurface(browser, surface) {
  const context = await browser.newContext({
    viewport: surface.viewport,
    isMobile: surface.mobile,
    hasTouch: surface.mobile,
    ...(surface.mobile ? { userAgent: "Mozilla/5.0 (Linux; Android 15; Swarm Dogfood) AppleWebKit/537.36 Chrome/140 Mobile Safari/537.36" } : {}),
  });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  page.on("pageerror", (error) => errors.push(error.message));
  const fulfill = (route, payload) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(payload) });
  await page.route("**/api/v1/hive", (route) => fulfill(route, {
    operator: { id: "visual-personal-operator", display_name: "Cora" },
    hive: { id: "visual-personal-hive", name: "Clover Hive", operator_id: "visual-personal-operator", apiary_id: null },
    apiary_context: { mode: "personal" },
  }));
  await page.route("**/api/v1/apiary/keeper-links", (route) => fulfill(route, [{
    link_id: "visual-cancelled-link",
    keeper_endpoint: "https://keeper.example.test",
    apiary_name: "Wildflower Garden",
    state: "revoked",
    created_at: 1_786_780_000,
    updated_at: 1_786_780_100,
    expires_at: 1_786_866_400,
  }]));
  await page.route("**/api/v1/apiary/join-invitations", (route) => fulfill(route, []));

  try {
    const privateCapability = Buffer.from(JSON.stringify({
      link_id: "visual-private-link",
      keeper_endpoint: "https://keeper.example.test",
      secret: "visual-one-time-secret",
    })).toString("base64url");
    const invitationLink = `${baseUrl.replace(/\/$/, "")}/#swarm-next-apiary-keeper=${privateCapability}`;
    await page.goto(invitationLink, { waitUntil: "domcontentloaded" });
    await page.getByRole("heading", { name: "Open this in your personal Hive" }).waitFor();
    await page.getByText(/never sent to a handoff service/i).waitFor();
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-invitation-handoff.png`), fullPage: true });
    await page.getByRole("button", { name: "Use this Hive" }).click();
    const tokenInput = page.getByLabel("Operator token");
    if (await tokenInput.isVisible().catch(() => false)) {
      await tokenInput.fill(operatorToken);
      await page.getByRole("button", { name: "Unlock Swarm" }).click();
    }
    await openSettings(page);
    await page.getByRole("heading", { name: "Settings" }).waitFor();
    errors.length = 0;
    // A Hive in no Apiary joins one from Your Hive; there is no Apiary screen yet.
    await page.getByRole("navigation", { name: "Settings sections" }).getByRole("button", { name: "Your Hive", exact: true }).click();
    const joinGuide = page.getByRole("list", { name: "How this Hive joins an Apiary" });
    await joinGuide.waitFor();
    for (const step of ["Hand the link to this Hive", "Wait for her approval", "Review and join"]) {
      await joinGuide.getByText(step, { exact: true }).waitFor();
    }
    const keeperInvitation = page.getByLabel("Keeper invitation link");
    await keeperInvitation.waitFor();
    if (await keeperInvitation.inputValue() !== invitationLink) {
      throw new Error(`${surface.name}/personal-apiary: invitation handoff did not prefill this Hive`);
    }
    await page.getByRole("button", { name: "Connect to Keeper" }).waitFor();
    const cancelledLink = page.getByRole("list", { name: "Pending Keeper invitations" });
    await cancelledLink.getByText("Cancelled by Keeper", { exact: true }).waitFor();
    await cancelledLink.getByRole("button", { name: "Dismiss" }).click();
    const removalGuard = cancelledLink.getByRole("group", { name: "Confirm saved invitation removal" });
    await removalGuard.waitFor();
    await removalGuard.getByRole("button", { name: "Remove link" }).waitFor();
    await removalGuard.getByRole("button", { name: "Keep waiting" }).waitFor();
    await cancelledLink.scrollIntoViewIfNeeded();
    await cancelledLink.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-personal-cancelled-link.png`) });
    const dimensions = await page.evaluate(() => ({ scrollWidth: document.documentElement.scrollWidth, clientWidth: document.documentElement.clientWidth }));
    if (dimensions.scrollWidth > dimensions.clientWidth + 1) {
      throw new Error(`${surface.name}/personal-apiary: horizontal overflow ${dimensions.scrollWidth}px > ${dimensions.clientWidth}px`);
    }
    const accessibleControlCount = await verifyAccessibleControls(page, `${surface.name}/personal-apiary`);
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-personal-cancelled.png`), fullPage: true });
    await removalGuard.getByRole("button", { name: "Keep waiting" }).click();
    if (errors.length) throw new Error(`${surface.name}/personal-apiary: browser errors: ${errors.join(" | ")}`);
    return { surface: surface.name, ...dimensions, accessibleControlCount, status: "passed" };
  } finally {
    await context.close();
  }
}

async function checkMemberSurface(browser, surface) {
  const context = await browser.newContext({
    viewport: surface.viewport,
    isMobile: surface.mobile,
    hasTouch: surface.mobile,
    ...(surface.mobile ? { userAgent: "Mozilla/5.0 (Linux; Android 15; Swarm Dogfood) AppleWebKit/537.36 Chrome/140 Mobile Safari/537.36" } : {}),
  });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (message) => { if (message.type() === "error") errors.push(message.text()); });
  page.on("pageerror", (error) => errors.push(error.message));
  const fulfill = (route, payload) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(payload) });
  await page.route("**/api/v1/hive", (route) => fulfill(route, {
    operator: { id: "visual-member-operator", display_name: "Cora" },
    hive: { id: "visual-member-hive", name: "Clover Hive", operator_id: "visual-member-operator", apiary_id: "visual-apiary" },
    apiary_context: { mode: "federated", apiary: { id: "visual-apiary", name: "Grand Garden", keeper_operator_id: "visual-keeper-operator", shared_work_backend: "jira" }, local_role: "member" },
  }));
  await page.route("**/api/v1/apiary/members", (route) => fulfill(route, [
    { hive_id: "visual-keeper-hive", hive_name: "Meadow Hive", operator_id: "visual-keeper-operator", operator_display_name: "Bea", role: "keeper", is_local: false },
    { hive_id: "visual-member-hive", hive_name: "Clover Hive", operator_id: "visual-member-operator", operator_display_name: "Cora", role: "member", is_local: true },
  ]));
  await page.route("**/api/v1/apiary/shared-work", (route) => fulfill(route, [{
    id: "visual-claim", apiary_id: "visual-apiary", project_id: "10001", issue_id: "20001", issue_key: "WWD-101", home_node_id: "private-node", home_hive_id: "visual-member-hive", home_operator_id: "visual-member-operator", state: "confirmed", reserved_at: 1, reservation_expires_at: 2, confirmed_at: 2, released_at: null, project_key: "WWD", project_name: "Website Development", home_hive_name: "Clover Hive", home_operator_display_name: "Cora",
  }]));
  await page.route("**/api/v1/apiary/handoff-targets", (route) => fulfill(route, [{
    node_id: "visual-keeper-node", hive_id: "visual-keeper-hive", hive_name: "Meadow Hive", operator_id: "visual-keeper-operator", operator_display_name: "Bea",
  }]));
  await page.route("**/api/v1/apiary/handoffs", (route) => fulfill(route, [{
    id: "visual-handoff", apiary_id: "visual-apiary", claim_id: "visual-incoming-claim", project_id: "10001", issue_id: "20002", issue_key: "WWD-202",
    source_node_id: "visual-keeper-node", source_hive_id: "visual-keeper-hive", source_operator_id: "visual-keeper-operator",
    target_node_id: "visual-member-node", target_hive_id: "visual-member-hive", target_operator_id: "visual-member-operator",
    state: "offered", reason: "Clover owns the affected service", offered_at: 1_786_780_000, accepted_at: null, completed_at: null, closed_at: null,
  }]));
  await page.route("**/api/v1/apiary/sync-health", (route) => fulfill(route, { condition: "current", last_attempt_at: 1_786_780_000, last_success_at: 1_786_780_000, consecutive_failures: 0, next_attempt_at: null }));
  await page.route("**/api/v1/apiary/my-stewardship", (route) => fulfill(route, {
    schema_version: 1, protocol_version: 1, apiary_id: "visual-apiary", member_node_id: "visual-member-node", member_operator_id: "visual-member-operator", generated_at: 1_786_780_000,
    stewardship: { id: "visual-stewardship", apiary_id: "visual-apiary", steward_operator_id: "visual-member-operator", managed_hive_ids: ["visual-member-hive"], capabilities: ["observe", "assist", "takeover"] },
  }));
  await page.route("**/api/v1/apiary/catalog-readiness", (route) => fulfill(route, {
    acknowledgement: { apiary_id: "visual-apiary", policy_revision: 1, promoted_project_catalog_digest: "private-digest", project_count: 2, snapshot_issued_at: 1, snapshot_expires_at: 2, acknowledged_at: 1 },
    jira_connection: "ready",
    projects: [
      { project: { project_id: "10001", project_key: "WWD", project_name: "Website Development" }, binding_id: "binding-1", access_verified: true, workflow_mapped: true },
      { project: { project_id: "10002", project_key: "IT", project_name: "Information Technology" }, binding_id: null, access_verified: false, workflow_mapped: false },
    ],
    blockers: ["project_access_not_ready"],
  }));
  await page.route("**/api/v1/workers", (route) => fulfill(route, [{
    id: "visual-worker", hive_id: "visual-member-hive", name: "Clover Worker", role: "worker",
    provider: "claude_code", workspace: "/projects/clover", autostart: false, position: 1,
    active_session_id: null, created_at: 1, updated_at: 1, running: false, attention_state: "sleeping",
  }]));
  await page.route("**/api/v1/apiary/tasks", (route) => fulfill(route, [{
    id: "visual-apiary-task", apiary_id: "visual-apiary", source: "swarm",
    title: "Prepare the shared release", description: "Verify the bounded Member handoff.",
    priority: "high", state: "ready", home_node_id: "visual-member-node",
    home_hive_id: "visual-member-hive", revision: 2, created_at: 1, updated_at: 2,
  }, {
    id: "visual-linked-task", apiary_id: "visual-apiary", source: "swarm",
    title: "Publish the coordinated outcome", description: "Local worker progress is ahead of Keeper.",
    priority: "normal", state: "ready", home_node_id: "visual-member-node",
    home_hive_id: "visual-member-hive", revision: 1, created_at: 2, updated_at: 2,
  }]));
  await page.route("**/api/v1/apiary/tasks/local-executions", (route) => fulfill(route, [{
    apiary_task_id: "visual-linked-task", local_task_id: "visual-local-task",
    worker_id: "visual-worker", state: "active", created_at: 3,
  }]));
  await page.route("**/api/v1/apiary/task-sync-status", (route) => fulfill(route, { cursor: 2, task_count: 2, last_applied_at: 1_786_780_000 }));
  await page.route("**/api/v1/apiary/task-outbox", (route) => fulfill(route, []));
  await page.route("**/api/v1/apiary/task-outbox-status", (route) => fulfill(route, { queued_count: 0, conflict_count: 0, rejected_count: 0, last_attempt_at: null }));

  try {
    await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
    const tokenInput = page.getByLabel("Operator token");
    if (await tokenInput.isVisible().catch(() => false)) {
      await tokenInput.fill(operatorToken);
      await page.getByRole("button", { name: "Unlock Swarm" }).click();
    }
    await page.getByRole("button", { name: /Workers/ }).waitFor();
    // A fresh browser context probes the cookie session before the explicit
    // unlock. Its expected 401 is not an authenticated Member-surface error.
    errors.length = 0;
    await openFromSettings(page, /^Apiary/);
    const memberControl = page.locator(".member-control-room");
    await memberControl.waitFor();
    await page.getByRole("heading", { name: "Grand Garden" }).waitFor();
    await page.getByText("Meadow Hive", { exact: true }).first().waitFor();
    await page.getByRole("list", { name: "Member promoted Jira projects" }).waitFor();
    await page.getByRole("list", { name: "Member shared work ownership" }).waitFor();
    await page.getByRole("heading", { name: "Trusted support for 1 Hive" }).waitFor();
    await page.getByText("Observe, Assist, Take over", { exact: true }).waitFor();
    const routedTask = page.getByRole("list", { name: "Member Keeper tasks" });
    await routedTask.getByText("Prepare the shared release", { exact: true }).waitFor();
    const workerPicker = routedTask.getByRole("combobox", { name: "Worker for Prepare the shared release" });
    await workerPicker.selectOption("visual-worker");
    await routedTask.getByRole("button", { name: "Send to worker" }).waitFor();
    await routedTask.getByText("Keeper ready · syncing to active", { exact: true }).waitFor();
    await routedTask.getByRole("button", { name: "Open task" }).waitFor();
    await routedTask.scrollIntoViewIfNeeded();
    await routedTask.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-member-worker-route.png`) });
    const handoffList = page.getByRole("list", { name: "Active Jira work handoffs" });
    await page.getByRole("heading", { name: "Another Hive needs your help" }).waitFor();
    await handoffList.getByText("WWD-202", { exact: true }).waitFor();
    await handoffList.getByRole("button", { name: "Decline" }).waitFor();
    await handoffList.getByRole("button", { name: "Accept work" }).waitFor();
    await handoffList.scrollIntoViewIfNeeded();
    await handoffList.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-member-handoff.png`) });
    const sharedClaims = page.getByRole("list", { name: "Member shared work ownership" });
    await sharedClaims.getByRole("button", { name: "Offer to another Hive" }).click();
    await sharedClaims.getByRole("combobox", { name: "Receiving Hive" }).waitFor();
    await sharedClaims.getByRole("textbox", { name: /Why hand this off/ }).waitFor();
    await sharedClaims.getByRole("button", { name: "Keep here" }).click();
    if (await page.getByText("private-node", { exact: true }).count() || await page.getByText("private-digest", { exact: true }).count()) {
      throw new Error(`${surface.name}/member-apiary: private federation material was rendered`);
    }
    const dimensions = await page.evaluate(() => ({ scrollWidth: document.documentElement.scrollWidth, clientWidth: document.documentElement.clientWidth }));
    if (dimensions.scrollWidth > dimensions.clientWidth + 1) {
      throw new Error(`${surface.name}/member-apiary: horizontal overflow ${dimensions.scrollWidth}px > ${dimensions.clientWidth}px`);
    }
    const accessibleControlCount = await verifyAccessibleControls(page, `${surface.name}/member-apiary`);
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-member.png`), fullPage: true });
    if (surface.mobile) {
      await memberControl.locator(".keeper-panel").last().scrollIntoViewIfNeeded();
      await page.screenshot({ path: path.join(outputRoot, `${surface.name}-apiary-member-lower.png`), fullPage: true });
    }
    if (errors.length) throw new Error(`${surface.name}/member-apiary: browser errors: ${errors.join(" | ")}`);
    return { surface: surface.name, ...dimensions, accessibleControlCount, status: "passed" };
  } finally {
    await context.close();
  }
}

async function verifyBrowserRestartPersistence() {
  const results = [];
  for (const surface of surfaces) {
    const profileDirectory = await fs.mkdtemp(path.join(os.tmpdir(), `swarm-next-${surface.name}-smoke-`));
    const launchOptions = {
      headless: true,
      viewport: surface.viewport,
      isMobile: surface.mobile,
      hasTouch: surface.mobile,
      ...(surface.mobile ? { userAgent: "Mozilla/5.0 (Linux; Android 15; Swarm Dogfood) AppleWebKit/537.36 Chrome/140 Mobile Safari/537.36" } : {}),
      ...(browserExecutable ? { executablePath: browserExecutable } : {}),
    };

    try {
      let context = await chromium.launchPersistentContext(profileDirectory, launchOptions);
      try {
        const page = context.pages()[0] || await context.newPage();
        await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
        const tokenInput = page.getByLabel("Operator token");
        if (await tokenInput.isVisible().catch(() => false)) {
          await tokenInput.fill(operatorToken);
          await page.getByRole("button", { name: "Unlock Swarm" }).click();
        }
        await page.getByRole("button", { name: /Workers/ }).waitFor();
      } finally {
        await context.close();
      }

      context = await chromium.launchPersistentContext(profileDirectory, launchOptions);
      try {
        const page = context.pages()[0] || await context.newPage();
        await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
        await page.getByRole("button", { name: /Workers/ }).waitFor();
        if (await page.getByLabel("Operator token").isVisible().catch(() => false)) {
          throw new Error(`${surface.name}: browser session did not survive a complete browser restart`);
        }
        results.push({ surface: surface.name, preservedAcrossBrowserRestart: true, status: "passed" });
      } finally {
        await context.close();
      }
    } finally {
      await fs.rm(profileDirectory, { recursive: true, force: true });
    }
  }
  return results;
}

async function checkSurface(browser, surface) {
  const context = await browser.newContext({
    viewport: surface.viewport,
    isMobile: surface.mobile,
    hasTouch: surface.mobile,
    ...(surface.mobile ? { userAgent: "Mozilla/5.0 (Linux; Android 15; Swarm Dogfood) AppleWebKit/537.36 Chrome/140 Mobile Safari/537.36" } : {}),
  });
  let page = await context.newPage();
  const consoleErrors = [];
  const pageErrors = [];
  const observePage = (candidate) => {
    candidate.on("console", (message) => {
      if (message.type() === "error") consoleErrors.push(message.text());
    });
    candidate.on("pageerror", (error) => pageErrors.push(error.message));
  };
  observePage(page);

  try {
    await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
    const tokenInput = page.getByLabel("Operator token");
    if (await tokenInput.isVisible().catch(() => false)) {
      await tokenInput.fill(operatorToken);
      await page.getByRole("button", { name: "Unlock Swarm" }).click();
    }
    await page.getByRole("button", { name: /Workers/ }).waitFor();
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.getByRole("button", { name: /Workers/ }).waitFor();
    if (await tokenInput.isVisible().catch(() => false)) {
      throw new Error(`${surface.name}: browser session did not survive reload`);
    }
    await page.close();
    page = await context.newPage();
    observePage(page);
    await page.goto(baseUrl, { waitUntil: "domcontentloaded" });
    await page.getByRole("button", { name: /Workers/ }).waitFor();
    const hiveContext = page.locator(".hive-context-indicator:visible").first();
    await hiveContext.waitFor();
    if (!/Hive/i.test(await hiveContext.getAttribute("aria-label") || "")) {
      throw new Error(`${surface.name}: current Hive and Apiary role are not visible in the control room`);
    }
    if (await page.getByLabel("Operator token").isVisible().catch(() => false)) {
      throw new Error(`${surface.name}: browser session did not survive page reopen`);
    }
    // A fresh context probes the saved session before the first explicit unlock;
    // discard that expected 401 and inspect only the authenticated app below.
    consoleErrors.length = 0;
    pageErrors.length = 0;

    const surfaceResults = [];
    let accessibleControlCount = 0;
    let workerSelections = [];
    let completedTaskCount = 0;
    let completedTaskTitle;
    let jiraIssueReview = false;
    let jiraIssueFilter = false;
    let emailIntakeReview = false;
    let activityReview = false;
    const navigationTargets = [
      { name: "needs-you", nav: /Needs you/, ready: () => page.getByRole("heading", { name: "Needs you" }) },
      { name: "tasks", nav: /Tasks/, ready: () => page.getByRole("heading", { name: "Task board" }) },
      { name: "workers", nav: /Workers/, ready: () => page.locator(".terminal-panel") },
      { name: "settings", ready: () => page.getByRole("heading", { name: "Settings" }) },
    ];
    // Queues, and Apiary once this Hive is in one, open from the Settings list.
    // They go before Settings, which must stay last: the checks after this
    // loop start on the Settings page.
    navigationTargets.splice(3, 0, { name: "queues", entry: /^Queues/, ready: () => page.getByRole("heading", { name: "Queues", level: 2 }) });
    await openSettings(page);
    if (await page.getByRole("navigation", { name: "Settings sections" }).getByRole("button", { name: /^Apiary/ }).count()) {
      navigationTargets.splice(4, 0, { name: "apiary", entry: /^Apiary/, ready: () => page.locator(".keeper-control-room") });
    }
    for (const target of navigationTargets) {
      if (target.entry) await openFromSettings(page, target.entry);
      else if (target.name === "settings") await openSettings(page);
      else await page.getByRole("button", { name: target.nav }).click();
      await target.ready().first().waitFor();
      if (target.name === "needs-you") {
        await page.getByRole("tab", { name: "Activity", exact: true }).click();
        await page.getByRole("heading", { name: "What changed recently" }).waitFor();
        const activityRows = page.locator(".work-activity-list > li");
        await activityRows.first().waitFor({ timeout: 15_000 }).catch(() => undefined);
        if (await activityRows.count() === 0) throw new Error(`${surface.name}: durable work activity is empty after loading`);
        const activityActors = page.locator(".activity-actor");
        if (await activityActors.count() === 0) throw new Error(`${surface.name}: durable work activity has no actor provenance`);
        const actorClasses = await activityActors.evaluateAll((actors) => actors.map((actor) => actor.className));
        const selectedActor = actorClasses[0].match(/actor-(operator|worker|jira|email|system)/)?.[1];
        if (!selectedActor) throw new Error(`${surface.name}: durable work activity exposes an unknown actor`);
        const activitySource = page.locator(".work-activity-controls").getByRole("combobox", { name: "Source", exact: true });
        await activitySource.selectOption(selectedActor);
        await activityRows.first().waitFor({ timeout: 15_000 }).catch(() => undefined);
        if (await activityRows.count() === 0) throw new Error(`${surface.name}: actor activity filter has no durable events`);
        const mismatchedActors = await activityActors.evaluateAll((actors, expected) => actors
          .filter((actor) => !actor.classList.contains(`actor-${expected}`)).length, selectedActor);
        if (mismatchedActors) throw new Error(`${surface.name}: actor activity filter retained another source`);
        await activitySource.selectOption("all");
        const activityBounds = await page.locator(".work-activity").evaluate((element) => ({
          scrollWidth: element.scrollWidth,
          clientWidth: element.clientWidth,
        }));
        if (activityBounds.scrollWidth > activityBounds.clientWidth + 1) {
          throw new Error(`${surface.name}: durable work activity is horizontally clipped`);
        }
        await page.getByLabel("Show").selectOption("changes");
        if (await activityRows.count() === 0) throw new Error(`${surface.name}: change activity filter has no durable events`);
        await page.getByRole("button", { name: "Refresh", exact: true }).click();
        await activityRows.first().waitFor();
        await page.screenshot({ path: path.join(outputRoot, `${surface.name}-activity.png`), fullPage: true });
        activityReview = true;
        await page.getByRole("tab", { name: /Needs you/ }).click();
      }
      if (target.name === "tasks") {
        const taskTitleVisible = await page.getByLabel("Task title").isVisible().catch(() => false);
        if (taskTitleVisible) throw new Error(`${surface.name}: task composer obscures active work by default`);
        if (surface.mobile) {
          await page.getByRole("heading", { name: "Active work" }).waitFor();
        }
        if (!skipIntake) {
        await page.getByRole("button", { name: "Choose Jira work" }).click();
        const jiraSource = page.getByRole("region", { name: "Choose unassigned work from Jira" });
        await jiraSource.waitFor({ state: "visible", timeout: 15_000 }).catch(() => undefined);
        if (await jiraSource.isVisible().catch(() => false)) {
          const chooseWork = jiraSource.locator(".jira-project-actions button").first();
          await chooseWork.click();
          const intake = jiraSource.getByRole("region", { name: /Choose .* work/ });
          await intake.waitFor();
          const issueCount = await intake.getByRole("checkbox").count();
          const intakeBounds = await intake.evaluate((element) => ({
            scrollWidth: element.scrollWidth,
            clientWidth: element.clientWidth,
          }));
          if (issueCount === 0 || intakeBounds.scrollWidth > intakeBounds.clientWidth + 1) {
            throw new Error(`${surface.name}: Jira task intake is empty or horizontally clipped`);
          }
          if (!/unassigned .*open only/i.test(await intake.innerText())) {
            throw new Error(`${surface.name}: Jira task intake does not explain its Hive scope`);
          }
          const checkedCount = await intake.getByRole("checkbox", { checked: true }).count();
          const addButton = intake.getByRole("button", { name: "Add 0 to this board" });
          if (checkedCount !== 0 || !(await addButton.isDisabled())) {
            throw new Error(`${surface.name}: Jira task intake did not open with a safe empty selection`);
          }
          const firstIssueLabel = await intake.getByRole("checkbox").first().evaluate((input) => input.labels?.[0]?.innerText ?? "");
          const firstIssueKey = firstIssueLabel.match(/[A-Z][A-Z0-9]+-\d+/)?.[0];
          if (!firstIssueKey) throw new Error(`${surface.name}: Jira task intake did not expose an issue key`);
          await intake.getByLabel("Find an issue").fill(firstIssueKey);
          const filteredCount = await intake.getByRole("checkbox").count();
          if (filteredCount === 0 || filteredCount > issueCount) {
            throw new Error(`${surface.name}: Jira task filtering did not retain the matching issue`);
          }
          jiraIssueFilter = true;
          await page.screenshot({ path: path.join(outputRoot, `${surface.name}-tasks-jira-intake.png`), fullPage: true });
          await intake.getByRole("button", { name: "Close" }).click();
          jiraIssueReview = true;
        }
        const emailToggle = page.locator(".task-entry-actions button").filter({ hasText: /^(Import email|Close email)$/ });
        if (await emailToggle.count()) {
          await emailToggle.scrollIntoViewIfNeeded();
          if (await emailToggle.innerText() === "Close email") await emailToggle.click();
          await page.getByRole("button", { name: "Import email" }).click();
          const emailSource = page.locator(".email-task-source");
          await emailSource.waitFor();
          const inbox = emailSource.getByRole("list", { name: "Inbox messages" });
          await inbox.waitFor({ state: "visible", timeout: 15_000 }).catch(() => undefined);
          if (await inbox.isVisible().catch(() => false)) {
            const emailChoices = inbox.getByRole("checkbox");
            await emailChoices.first().waitFor({ state: "visible", timeout: 15_000 }).catch(() => undefined);
            const emailCount = await emailChoices.count();
            if (emailCount === 0) throw new Error(`${surface.name}: connected email intake is empty`);
            const reviewCount = Math.min(emailCount, 2);
            for (let index = 0; index < reviewCount; index += 1) await emailChoices.nth(index).check();
            await emailSource.getByRole("button", {
              name: `Review ${reviewCount} message${reviewCount === 1 ? "" : "s"}`,
              exact: true,
            }).click();
            await emailSource.getByRole("heading", { name: "Review the task before import" }).waitFor();
            await emailSource.getByRole("heading", { name: "Shape the work before it joins the board" }).waitFor();
            await page.screenshot({ path: path.join(outputRoot, `${surface.name}-tasks-email-review.png`), fullPage: true });
            for (const field of ["Task title", "Task description", "Priority", "Starting status", "Worker"]) {
              const control = emailSource.getByLabel(field, { exact: true });
              if (!await control.isVisible()) {
                const diagnostics = await control.evaluateAll((elements) => elements.map((element) => {
                  const bounds = element.getBoundingClientRect();
                  const style = getComputedStyle(element);
                  return {
                    tag: element.tagName,
                    bounds: { x: bounds.x, y: bounds.y, width: bounds.width, height: bounds.height },
                    display: style.display,
                    visibility: style.visibility,
                  };
                }));
                throw new Error(`${surface.name}: email import field ${field} is unavailable (${JSON.stringify(diagnostics)})`);
              }
            }
            if (surface.mobile) {
              const sourcePicker = emailSource.getByLabel("Preview source email", { exact: true });
              if (!await sourcePicker.isVisible()) {
                throw new Error(`${surface.name}: compact email source selector is unavailable`);
              }
              await sourcePicker.scrollIntoViewIfNeeded();
              await page.screenshot({ path: path.join(outputRoot, `${surface.name}-tasks-email-source-review.png`), fullPage: true });
            } else if (!await emailSource.getByRole("tablist", { name: "Selected source emails" }).isVisible()) {
              throw new Error(`${surface.name}: desktop email source tabs are unavailable`);
            }
            const reviewBounds = await emailSource.evaluate((element) => ({
              scrollWidth: element.scrollWidth,
              clientWidth: element.clientWidth,
            }));
            if (reviewBounds.scrollWidth > reviewBounds.clientWidth + 1) {
              throw new Error(`${surface.name}: email task review is horizontally clipped`);
            }
            emailIntakeReview = true;
          }
          await page.getByRole("button", { name: "Close email" }).click();
        }
        }
        const completedTasks = page.locator("details.completed-tasks");
        if (await completedTasks.count()) {
          await completedTasks.locator("summary").click();
          completedTaskCount = await completedTasks.locator(".task-card").count();
          completedTaskTitle = await completedTasks.locator(".task-card h4").first().innerText();
          const overflowingCompletedCards = await completedTasks.locator(".task-card").evaluateAll((cards) => cards.filter((card) => card.scrollWidth > card.clientWidth + 1).length);
          const overlappingCompletedCopy = await completedTasks.locator(".task-card").evaluateAll((cards) => cards.filter((card) => {
            const title = card.querySelector("h4");
            const description = card.querySelector(".task-description");
            return title && description && description.getBoundingClientRect().top < title.getBoundingClientRect().bottom + 2;
          }).length);
          if (completedTaskCount === 0 || overflowingCompletedCards > 0 || overlappingCompletedCopy > 0) {
            throw new Error(`${surface.name}: completed work is not a usable task history`);
          }
          await page.screenshot({ path: path.join(outputRoot, `${surface.name}-tasks-completed.png`), fullPage: true });
          await completedTasks.locator("summary").click();
        }
      }
      if (target.name === "workers") {
        workerSelections = await verifyRunningWorkerSelection(page, surface.name);
        if (surface.mobile && !await page.getByRole("button", { name: "Add image" }).isVisible()) {
          throw new Error(`${surface.name}: terminal image picker is unavailable`);
        }
      }
      await page.waitForTimeout(250);
      const dimensions = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        clientWidth: document.documentElement.clientWidth,
      }));
      if (dimensions.scrollWidth > dimensions.clientWidth + 1) {
        throw new Error(`${surface.name}/${target.name}: horizontal overflow ${dimensions.scrollWidth}px > ${dimensions.clientWidth}px`);
      }
      accessibleControlCount += await verifyAccessibleControls(page, `${surface.name}/${target.name}`);
      await page.screenshot({
        path: path.join(outputRoot, `${surface.name}-${target.name}.png`),
        fullPage: true,
      });
      surfaceResults.push({ surface: target.name, ...dimensions });
    }

    if (surface.mobile) {
      await page.getByRole("button", { name: /Tasks/ }).click();
      const createTask = page.getByRole("button", { name: "Create task" });
      await createTask.click();
      await page.getByLabel("Task title").waitFor();
      if (await page.getByRole("button", { name: "Close task form" }).getAttribute("aria-expanded") !== "true") {
        throw new Error(`${surface.name}: task composer did not expose its expanded state`);
      }
      await page.screenshot({ path: path.join(outputRoot, `${surface.name}-tasks-compose.png`), fullPage: true });
      await openSettings(page);
      await page.getByRole("heading", { name: "Settings" }).waitFor();
    }

    await page.getByRole("heading", { name: "Your familiar crew" }).waitFor();
    const repositoryPicker = page.getByRole("combobox", { name: "Repository", exact: true });
    if (await repositoryPicker.getAttribute("placeholder") !== "Search by name or path") {
      throw new Error(`${surface.name}: worker creation still leads with a filesystem path`);
    }
    if (!await page.getByText("Start with a repository name and Swarm completes the path. Full paths still work.", { exact: true }).isVisible()) {
      throw new Error(`${surface.name}: repository completion guidance is unavailable`);
    }
    const configuredWorkers = page.locator(".configured-workers > .configured-worker");
    const scoutRow = configuredWorkers.filter({ hasText: "Scout" }).first();
    await scoutRow.waitFor();
    if (!await configuredWorkers.nth(1).getByText("Scout", { exact: true }).isVisible().catch(() => false)) {
      throw new Error(`${surface.name}: managed Scout is not pinned directly after Queen`);
    }
    await scoutRow.getByRole("button", { name: "Edit" }).click();
    const scoutEditor = page.getByRole("form", { name: "Edit Scout" });
    await scoutEditor.waitFor();
    if (!await scoutEditor.getByText(/pinned after Queen/i).isVisible()) {
      throw new Error(`${surface.name}: Scout's managed role is not explained`);
    }
    const scoutName = scoutEditor.getByLabel("Worker name");
    if (await scoutName.isEnabled()) {
      throw new Error(`${surface.name}: managed Scout identity can be renamed`);
    }
    if (!await scoutEditor.getByLabel("Default coding provider").isVisible()
      || !await scoutEditor.getByRole("button", { name: /Refresh local draft|Draft locally/ }).isVisible()
      || !await scoutEditor.getByRole("button", { name: "Generate with Claude" }).isVisible()) {
      throw new Error(`${surface.name}: Scout provider or bounded description controls are unavailable`);
    }
    if (await scoutEditor.getByRole("button", { name: /Remove worker|Move Scout/ }).count()) {
      throw new Error(`${surface.name}: managed Scout exposes ordinary removal or ordering controls`);
    }
    const scoutEditorOverflow = await scoutEditor.evaluate((editor) => ({
      scrollWidth: editor.scrollWidth,
      clientWidth: editor.clientWidth,
      overflowingControls: [...editor.querySelectorAll("input, textarea, select, button")]
        .filter((control) => control.scrollWidth > control.clientWidth + 1).length,
    }));
    if (scoutEditorOverflow.scrollWidth > scoutEditorOverflow.clientWidth + 1 || scoutEditorOverflow.overflowingControls > 0) {
      throw new Error(`${surface.name}: Scout editor overflows its layout`);
    }
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-settings-scout.png`), fullPage: true });
    await scoutEditor.getByRole("button", { name: "Cancel" }).click();
    const sleepingWorkerRow = configuredWorkers.filter({ hasText: "Sleeping" }).filter({ hasNotText: "Scout" }).first();
    await sleepingWorkerRow.waitFor();
    const sleepingWorkerName = (await sleepingWorkerRow.locator("strong").first().innerText()).trim();
    await sleepingWorkerRow.getByRole("button", { name: "Edit" }).click();
    const sleepingWorkerEditor = page.getByRole("form", { name: `Edit ${sleepingWorkerName}` });
    await sleepingWorkerEditor.waitFor();
    if (!await sleepingWorkerEditor.getByText("Repository", { exact: true }).isVisible()
      || !await sleepingWorkerEditor.getByLabel("Queen routing description").isVisible()
      || !await sleepingWorkerEditor.getByLabel("Default coding provider").isVisible()
      || !await sleepingWorkerEditor.getByRole("button", { name: /Refresh local draft|Draft locally/ }).isVisible()
      || !await sleepingWorkerEditor.getByRole("button", { name: "Generate with Claude" }).isVisible()
      || !await sleepingWorkerEditor.getByRole("button", { name: "Remove worker" }).isVisible()) {
      throw new Error(`${surface.name}: sleeping-worker maintenance controls are incomplete`);
    }
    await sleepingWorkerEditor.getByRole("button", { name: /Refresh local draft|Draft locally/ }).click();
    await sleepingWorkerEditor.getByText("Local draft ready", { exact: true }).waitFor();
    if (!await sleepingWorkerEditor.getByText(/Nothing has been saved yet/).isVisible()
      || !await sleepingWorkerEditor.getByRole("button", { name: "Save description to worker" }).isVisible()
      || !await sleepingWorkerEditor.getByLabel("Queen routing description").evaluate((field) => field.classList.contains("worker-description-generated"))) {
      throw new Error(`${surface.name}: generated worker-description review is not clearly presented as an unsaved draft`);
    }
    await sleepingWorkerEditor.scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-settings-worker-description-review.png`), fullPage: true });
    await sleepingWorkerEditor.getByRole("button", { name: "Remove worker" }).click();
    if (!await sleepingWorkerEditor.getByText(`Remove ${sleepingWorkerName} from this Hive?`, { exact: true }).isVisible()
      || !await sleepingWorkerEditor.getByRole("button", { name: "Confirm removal" }).isVisible()
      || !await sleepingWorkerEditor.getByRole("button", { name: "Keep worker" }).isVisible()) {
      throw new Error(`${surface.name}: worker removal is not guarded by a deliberate confirmation`);
    }
    const sleepingWorkerEditorOverflow = await sleepingWorkerEditor.evaluate((editor) => ({
      scrollWidth: editor.scrollWidth,
      clientWidth: editor.clientWidth,
      overflowingControls: [...editor.querySelectorAll("input, textarea, select, button")]
        .filter((control) => control.scrollWidth > control.clientWidth + 1).length,
    }));
    if (sleepingWorkerEditorOverflow.scrollWidth > sleepingWorkerEditorOverflow.clientWidth + 1 || sleepingWorkerEditorOverflow.overflowingControls > 0) {
      throw new Error(`${surface.name}: sleeping-worker editor overflows its layout`);
    }
    await sleepingWorkerEditor.scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-settings-worker-maintenance.png`), fullPage: true });
    await sleepingWorkerEditor.getByRole("button", { name: "Keep worker" }).click();
    await sleepingWorkerEditor.getByRole("button", { name: "Cancel" }).click();
    if (await page.getByRole("button", { name: /Settings 3/ }).count()) {
      throw new Error(`${surface.name}: Settings exposes a false pending-item count`);
    }
    const provider = page.getByLabel("Coding provider");
    const codexDisabled = await provider.locator('option[value="codex"]').isDisabled();
    const workerEngineRow = page.getByText("Worker engine", { exact: true }).locator("..");
    await workerEngineRow.getByText(/^(Current|Update ready)/).waitFor();
    const workerEngineText = await workerEngineRow.innerText();
    if (!/Current|Update ready/.test(workerEngineText)) {
      throw new Error(`${surface.name}: worker-engine maintenance state is unclear`);
    }
    const appApiStatus = page.getByLabel("App and API status");
    await appApiStatus.getByText(/^(Running build matches the working copy|Development reload available|Building development changes|Development build failed)$/).waitFor();
    const appApiText = await appApiStatus.innerText();
    const normalizedAppApiText = appApiText.toLocaleLowerCase();
    await appApiStatus.scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-settings-runtime.png`), fullPage: true });
    if (
      normalizedAppApiText.includes("running build matches the working copy")
      && (!normalizedAppApiText.includes("checks the working copy every 15 seconds") || !normalizedAppApiText.includes("no app/api build is waiting"))
    ) {
      throw new Error(`${surface.name}: current App/API state does not explain its source detector result (${JSON.stringify(appApiText)})`);
    }
    let maintenanceConfirmation = false;
    if (workerEngineText.includes("Update ready")) {
      await page.getByRole("button", { name: "Prepare worker engine update" }).click();
      const confirmation = page.getByRole("group", { name: "Confirm worker engine update" });
      await confirmation.waitFor();
      const dimensions = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        clientWidth: document.documentElement.clientWidth,
      }));
      if (dimensions.scrollWidth > dimensions.clientWidth + 1) {
        throw new Error(`${surface.name}/maintenance: horizontal overflow ${dimensions.scrollWidth}px > ${dimensions.clientWidth}px`);
      }
      await page.screenshot({
        path: path.join(outputRoot, `${surface.name}-settings-maintenance.png`),
        fullPage: true,
      });
      await page.getByRole("button", { name: "Not now" }).click();
      maintenanceConfirmation = true;
    }
    if (consoleErrors.length || pageErrors.length) {
      throw new Error(`${surface.name}: browser errors: ${[...consoleErrors, ...pageErrors].join(" | ")}`);
    }
    // A desktop keeps it behind the header's menu (ADR 0356).
    if (!surface.mobile) await page.getByRole("button", { name: "Menu", exact: true }).click();
    if (!surface.mobile) await page.getByRole("menuitem", { name: "Help", exact: true }).click();
    await page.getByRole(surface.mobile ? "button" : "menuitem", { name: "Report a problem" }).click();
    const feedbackDialog = page.getByRole("dialog", { name: "Capture what felt wrong" });
    await feedbackDialog.waitFor();
    await page.getByLabel("What did you expect?").fill("Acceptance preview only");
    await feedbackDialog.evaluate((dialog) => {
      const clipboard = new DataTransfer();
      clipboard.items.add(new File([new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10])], "acceptance-screenshot.png", { type: "image/png" }));
      dialog.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: clipboard }));
    });
    await page.getByText("acceptance-screenshot.png", { exact: true }).waitFor();
    const feedbackImagePaste = true;
    const privateSaveVisible = await page.getByRole("button", { name: "Save to this Hive" }).isVisible();
    if (!privateSaveVisible) throw new Error(`${surface.name}: private feedback save is unavailable`);
    await page.getByRole("button", { name: "Close" }).click();
    const savedFeedbackVisible = await page.getByRole("heading", { name: "Saved dogfood reports" }).isVisible();
    if (!savedFeedbackVisible) throw new Error(`${surface.name}: saved feedback queue is unavailable`);
    const settingsNavigation = page.getByRole("navigation", { name: "Settings sections" });
    if (!await settingsNavigation.isVisible()) throw new Error(`${surface.name}: Settings section navigation is unavailable`);
    const settingsNavigationSize = await settingsNavigation.evaluate((navigation) => ({
      scrollWidth: navigation.scrollWidth,
      clientWidth: navigation.clientWidth,
      clientHeight: navigation.clientHeight,
      button: navigation.firstElementChild ? {
        height: navigation.firstElementChild.getBoundingClientRect().height,
        display: getComputedStyle(navigation.firstElementChild).display,
        minHeight: getComputedStyle(navigation.firstElementChild).minHeight,
        visibility: getComputedStyle(navigation.firstElementChild).visibility,
      } : null,
    }));
    if (settingsNavigationSize.clientHeight < 40) {
      throw new Error(`${surface.name}: Settings section navigation collapsed: ${JSON.stringify(settingsNavigationSize)}`);
    }
    // Queen's coordinator status is a card in the Authority section.
    const queenJump = settingsNavigation.getByRole("button", { name: "Authority", exact: true });
    await queenJump.click();
    const coordinatorStatus = page.getByLabel("Deterministic coordinator status");
    await coordinatorStatus.waitFor();
    const settingsWorkspaceWidth = await page.locator(".settings-workspace").evaluate((element) => ({
      clientWidth: element.clientWidth,
      scrollWidth: element.scrollWidth,
    }));
    if (settingsWorkspaceWidth.scrollWidth > settingsWorkspaceWidth.clientWidth + 1) {
      throw new Error(`${surface.name}: Settings workspace scrolls horizontally: ${JSON.stringify(settingsWorkspaceWidth)}`);
    }
    if (!await coordinatorStatus.getByText("Queen calls avoided", { exact: true }).isVisible()
      || !await coordinatorStatus.getByText("Waiting", { exact: true }).isVisible()
      || !await coordinatorStatus.getByText("Needs review", { exact: true }).isVisible()) {
      throw new Error(`${surface.name}: deterministic coordinator evidence is incomplete`);
    }
    await coordinatorStatus.scrollIntoViewIfNeeded();
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-settings-queen-coordinator.png`), fullPage: true });
    // A Hive in an Apiary edits its names on the Apiary screen, opened from the
    // top of this list; a Hive in none does it under Your Hive.
    const apiaryEntry = settingsNavigation.getByRole("button", { name: /^Apiary/ });
    const apiaryJump = await apiaryEntry.count() ? apiaryEntry : settingsNavigation.getByRole("button", { name: "Your Hive", exact: true });
    await apiaryJump.click();
    await page.getByRole("button", { name: "Edit names" }).click();
    const identityEditor = page.getByRole("group", { name: "Hive and Apiary names" });
    await identityEditor.waitFor();
    const identityFields = await identityEditor.locator("input").count();
    const identityEditorOverflow = await identityEditor.evaluate((editor) => ({
      scrollWidth: editor.scrollWidth,
      clientWidth: editor.clientWidth,
      overflowingControls: [...editor.querySelectorAll("input, button")]
        .filter((control) => control.scrollWidth > control.clientWidth + 1).length,
    }));
    if (identityFields < 1 || identityEditorOverflow.scrollWidth > identityEditorOverflow.clientWidth + 1 || identityEditorOverflow.overflowingControls > 0) {
      throw new Error(`${surface.name}: Hive and Apiary name editor is incomplete or overflowing`);
    }
    await page.screenshot({
      path: path.join(outputRoot, `${surface.name}-settings-apiary-names.png`),
      fullPage: true,
    });
    await page.getByRole("button", { name: "Close names" }).click();
    const personalExchangePanel = page.locator(".personal-hive-join");
    const keeperExchangePanel = page.locator(".apiary-link-invitations");
    const personalExchange = await personalExchangePanel.isVisible().catch(() => false);
    const apiaryExchange = personalExchange ? personalExchangePanel : keeperExchangePanel;
    await apiaryExchange.waitFor();
    const apiaryGuideSteps = await apiaryExchange.locator(".apiary-transport-boundary > span").count();
    const firstExchangeControl = personalExchange
      ? page.getByLabel("Keeper invitation link")
      : page.getByRole("button", { name: "Create invitation link" });
    const secondExchangeControl = personalExchange
      ? page.getByText("Review before joining", { exact: true })
      : page.getByText("Hives in this Apiary", { exact: true });
    const apiaryOverflow = await page.locator("#settings-apiary").evaluate((section) => ({
      scrollWidth: section.scrollWidth,
      clientWidth: section.clientWidth,
      overflowingSteps: [...section.querySelectorAll(".apiary-transport-boundary > span")]
        .filter((step) => step.scrollWidth > step.clientWidth + 1).length,
      overflowingDrops: [...section.querySelectorAll(".apiary-link-entry")]
        .filter((drop) => drop.scrollWidth > drop.clientWidth + 1).length,
    }));
    if (apiaryGuideSteps !== 2 || !await firstExchangeControl.isVisible() || !await secondExchangeControl.isVisible()) {
      throw new Error(`${surface.name}: Apiary invitation exchange is incomplete`);
    }
    if (!personalExchange && !await apiaryExchange.getByText(/Settings → Apiary → Join a Keeper's Apiary/).isVisible()) {
      throw new Error(`${surface.name}: Keeper invitation does not explain how the receiving personal Hive ingests the link`);
    }
    if (!personalExchange) {
      const cancelInvitation = apiaryExchange.getByRole("button", { name: "Cancel", exact: true }).first();
      if (await cancelInvitation.isVisible().catch(() => false)) {
        await cancelInvitation.click();
        const cancellationGuard = apiaryExchange.getByRole("group", { name: "Confirm invitation cancellation" });
        await cancellationGuard.waitFor();
        if (!await cancellationGuard.getByRole("button", { name: "Cancel invitation" }).isVisible()
          || !await cancellationGuard.getByRole("button", { name: "Keep link" }).isVisible()) {
          throw new Error(`${surface.name}: Keeper invitation cancellation is not guarded`);
        }
        await page.screenshot({
          path: path.join(outputRoot, `${surface.name}-settings-apiary-cancel.png`),
          fullPage: true,
        });
        await cancellationGuard.getByRole("button", { name: "Keep link" }).click();
      }
    }
    if (apiaryOverflow.scrollWidth > apiaryOverflow.clientWidth + 1 || apiaryOverflow.overflowingSteps > 0 || apiaryOverflow.overflowingDrops > 0) {
      throw new Error(`${surface.name}: Apiary invitation exchange overflows its layout`);
    }
    await page.screenshot({
      path: path.join(outputRoot, `${surface.name}-settings-apiary.png`),
      fullPage: true,
    });
    // Diagnostics is the first card in the Maintenance section.
    const diagnosticsJump = settingsNavigation.getByRole("button", { name: "Maintenance", exact: true });
    await diagnosticsJump.click();
    if (await diagnosticsJump.getAttribute("aria-current") !== "location") {
      throw new Error(`${surface.name}: Settings section selection is not exposed`);
    }
    const diagnosticsHeading = page.getByRole("heading", { name: "Know which layer needs attention" });
    await diagnosticsHeading.waitFor();
    await page.waitForTimeout(400);
    const diagnosticsTop = await diagnosticsHeading.evaluate((heading) => heading.getBoundingClientRect().top);
    if (diagnosticsTop < 0 || diagnosticsTop > surface.viewport.height) {
      throw new Error(`${surface.name}: Settings section jump did not reveal Diagnostics`);
    }
    const settingsOverflow = await page.locator(".settings-workspace").evaluate((workspace) => ({
      scrollWidth: workspace.scrollWidth,
      clientWidth: workspace.clientWidth,
      overflowingCards: [...workspace.querySelectorAll(".settings-card")]
        .filter((card) => card.scrollWidth > card.clientWidth + 1).length,
    }));
    if (settingsOverflow.scrollWidth > settingsOverflow.clientWidth + 1 || settingsOverflow.overflowingCards > 0) {
      throw new Error(`${surface.name}/settings-detail: internal horizontal overflow`);
    }
    await page.screenshot({
      path: path.join(outputRoot, `${surface.name}-settings-diagnostics.png`),
      fullPage: true,
    });
    const jiraRegion = page.getByRole("region", { name: "Bring Jira into your Hive" });
    await jiraRegion.waitFor();
    await page.waitForFunction(() => {
      const status = document.querySelector("#settings-integrations .integration-status")?.textContent || "";
      return /Jira (?:not connected|connected|credentials need attention|access was denied|is temporarily unavailable)/i.test(status)
        || /Connected as /i.test(status);
    }, undefined, { timeout: 15_000 });
    const jiraReadiness = await jiraRegion.locator(".integration-status").innerText();
    if (!/Jira (?:not connected|connected|credentials need attention|access was denied|is temporarily unavailable)/i.test(jiraReadiness)
      && !/Connected as /i.test(jiraReadiness)) {
      throw new Error(`${surface.name}: Jira readiness is unavailable`);
    }
    const restoreGuide = page.getByText("How to restore this backup", { exact: true });
    await restoreGuide.click();
    const restoreCommandVisible = await page.getByText(/swarm-next-package restore/).isVisible();
    if (!restoreCommandVisible) throw new Error(`${surface.name}: Hive restore guidance is unavailable`);
    await page.keyboard.press("Alt+K");
    await page.getByRole("dialog", { name: "Where would you like to go?" }).waitFor();
    const addWorkerShortcutVisible = await page.getByRole("option", { name: /Add worker Configure a repository worker/ }).isVisible();
    if (!addWorkerShortcutVisible) throw new Error(`${surface.name}: worker creation is not discoverable from quick navigation`);
    let commandSearch = page.getByRole("combobox", { name: "Find work, decisions, or workers" });
    if (completedTaskTitle) {
      await commandSearch.fill(completedTaskTitle);
      const completedChoice = page.getByRole("option").filter({ hasText: completedTaskTitle }).filter({ hasText: /Completed/i }).first();
      await completedChoice.waitFor();
      await completedChoice.click();
      const completedCard = page.locator(".completed-tasks .task-card", { has: page.getByRole("heading", { name: completedTaskTitle, exact: true }) });
      await completedCard.waitFor();
      const completedTaskFocused = await completedCard.evaluate((card) => card === document.activeElement && card.closest("details")?.open === true);
      if (!completedTaskFocused) throw new Error(`${surface.name}: completed-task search did not reveal and focus the result`);
      await page.getByRole("button", { name: "Open quick navigation" }).click();
      commandSearch = page.getByRole("combobox", { name: "Find work, decisions, or workers" });
    }
    await commandSearch.fill("Create task");
    const commandBounds = await page.locator(".command-palette").evaluate((palette) => {
      const bounds = palette.getBoundingClientRect();
      return {
        left: bounds.left,
        right: bounds.right,
        top: bounds.top,
        bottom: bounds.bottom,
        scrollWidth: palette.scrollWidth,
        clientWidth: palette.clientWidth,
      };
    });
    if (commandBounds.left < 0 || commandBounds.right > surface.viewport.width || commandBounds.top < 0 || commandBounds.bottom > surface.viewport.height || commandBounds.scrollWidth > commandBounds.clientWidth + 1) {
      throw new Error(`${surface.name}: quick navigation exceeds the viewport`);
    }
    await page.screenshot({ path: path.join(outputRoot, `${surface.name}-quick-navigation.png`), fullPage: true });
    await commandSearch.press("Enter");
    await page.getByRole("heading", { name: "Task board" }).waitFor();
    const taskTitle = page.getByLabel("Task title");
    await taskTitle.waitFor();
    try {
      await page.waitForFunction(() => document.activeElement?.id === "task-title", undefined, { timeout: 3_000 });
    } catch {
      const focus = await page.evaluate(() => ({
        id: document.activeElement?.id || "",
        tag: document.activeElement?.tagName || "",
        text: document.activeElement?.textContent?.trim().slice(0, 120) || "",
      }));
      await page.screenshot({ path: path.join(outputRoot, `${surface.name}-task-focus-failed.png`), fullPage: true });
      throw new Error(`${surface.name}: quick task creation focus stayed on ${JSON.stringify(focus)}`);
    }
    const createTaskFocused = await taskTitle.evaluate((input) => input === document.activeElement);
    if (!createTaskFocused) throw new Error(`${surface.name}: quick task creation did not focus the title`);
    await openSettings(page);
    await page.getByRole("button", { name: "Download Hive backup" }).waitFor();
    const backup = surface.mobile ? undefined : await verifyBackupDownload(page);
    accessibleControlCount += await verifyAccessibleControls(page, `${surface.name}/settings-detail`);
    return { surface: surface.name, surfaces: surfaceResults, workerSelections, completedTaskCount, accessibleControlCount, repositoryPicker: "name-first", addWorkerShortcutVisible, commandBounds, createTaskFocused, restoreCommandVisible, settingsNavigationSize, identityFields, identityEditorOverflow, apiaryGuideSteps, apiaryOverflow, diagnosticsTop, settingsOverflow, codexDisabled, workerEngineText, maintenanceConfirmation, feedbackImagePaste, privateSaveVisible, savedFeedbackVisible, jiraReadiness, jiraIssueReview, jiraIssueFilter, emailIntakeReview, activityReview, backup, status: "passed" };
  } finally {
    await context.close();
  }
}

async function verifyAccessibleControls(page, surfaceName) {
  const result = await page.locator("button, input, select, textarea, a[href]").evaluateAll((controls) => {
    const visible = controls.filter((control) => {
      if (control instanceof HTMLInputElement && control.type === "hidden") return false;
      const style = getComputedStyle(control);
      const bounds = control.getBoundingClientRect();
      return style.display !== "none" && style.visibility !== "hidden" && Number(style.opacity) !== 0 && bounds.width > 0 && bounds.height > 0;
    });
    const name = (control) => {
      const labelledBy = control.getAttribute("aria-labelledby")?.split(/\s+/)
        .map((id) => document.getElementById(id)?.textContent?.trim() || "")
        .filter(Boolean)
        .join(" ");
      const labels = "labels" in control && control.labels
        ? [...control.labels].map((label) => label.textContent?.trim() || "").filter(Boolean).join(" ")
        : "";
      return control.getAttribute("aria-label")?.trim()
        || labelledBy
        || labels
        || control.textContent?.trim()
        || control.getAttribute("title")?.trim()
        || "";
    };
    return {
      count: visible.length,
      unlabeled: visible.filter((control) => !name(control)).map((control) => ({
        tag: control.tagName.toLowerCase(),
        type: control.getAttribute("type"),
        className: control.className,
      })),
    };
  });
  if (result.unlabeled.length) {
    throw new Error(`${surfaceName}: visible controls without accessible names: ${JSON.stringify(result.unlabeled)}`);
  }
  return result.count;
}

async function verifyRunningWorkerSelection(page, surfaceName) {
  const workers = await page.evaluate(async () => {
    const response = await fetch("/api/v1/workers", { cache: "no-store", credentials: "same-origin" });
    if (!response.ok) throw new Error(`worker list returned ${response.status}`);
    return (await response.json()).filter((worker) => worker.running && worker.active_session_id)
      .map((worker) => ({ name: worker.name, sessionId: worker.active_session_id }));
  });
  if (workers.length === 0) throw new Error(`${surfaceName}: no running worker was available`);

  const selected = [];
  for (const worker of workers) {
    let button;
    if (surfaceName === "mobile") {
      await page.locator(".mobile-worker-switcher-trigger").click();
      const dialog = page.getByRole("dialog", { name: "Where do you want to work?" });
      await dialog.waitFor();
      button = dialog.locator(".mobile-worker-choice").filter({ hasText: worker.name }).first();
    } else {
      button = page.locator(".worker-row .worker-button").filter({ hasText: worker.name }).first();
    }
    await button.click();
    if (surfaceName === "mobile") {
      await page.locator(".mobile-worker-switcher-trigger").filter({ hasText: worker.name }).waitFor();
    } else {
      await page.getByRole("heading", { name: worker.name, exact: true }).waitFor();
    }
    await page.locator(".terminal-panel").waitFor();
    await page.getByText("connected", { exact: true }).waitFor();
    try {
      await page.waitForFunction(() => document.activeElement?.closest(".terminal-panel") !== null, undefined, { timeout: 5_000 });
    } catch {
      const focus = await page.evaluate(() => ({
        tag: document.activeElement?.tagName,
        className: document.activeElement instanceof HTMLElement ? document.activeElement.className : undefined,
        text: document.activeElement?.textContent?.trim().slice(0, 80),
      }));
      throw new Error(`${surfaceName}: selecting ${worker.name} did not focus its terminal: ${JSON.stringify(focus)}`);
    }
    const selectedWorker = surfaceName === "mobile"
      ? page.locator(".mobile-worker-switcher-trigger").filter({ hasText: worker.name })
      : button;
    if (surfaceName !== "mobile" && await selectedWorker.getAttribute("aria-current") !== "page") {
      throw new Error(`${surfaceName}: ${worker.name} did not become the selected terminal`);
    }
    selected.push({ name: worker.name, sessionId: worker.sessionId, connected: true });
  }
  return selected;
}

async function verifyBackupDownload(page) {
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.getByRole("button", { name: "Download Hive backup" }).click(),
  ]);
  const stream = await download.createReadStream();
  let size = 0;
  let header = Buffer.alloc(0);
  for await (const chunk of stream) {
    const bytes = Buffer.from(chunk);
    size += bytes.length;
    if (header.length < 16) header = Buffer.concat([header, bytes]).subarray(0, 16);
  }
  await download.delete();
  if (header.toString("binary") !== "SQLite format 3\u0000" || size < 4096) {
    throw new Error(`desktop: Hive backup is not a valid SQLite artifact (${size} bytes)`);
  }
  return { sqliteHeader: true, bytes: size };
}

main().catch(async (error) => {
  if (resultPath) {
    await fs.mkdir(path.dirname(resultPath), { recursive: true });
    await fs.writeFile(resultPath, `${JSON.stringify({ baseUrl, status: "failed", error: error.message }, null, 2)}\n`, "utf8");
  }
  process.stderr.write(`${error.stack || error.message}\n`);
  process.exitCode = 1;
});
