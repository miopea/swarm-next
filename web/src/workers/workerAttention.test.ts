import { expect, test } from "vitest";

import type { Worker } from "../api";
import { foreignEngagement, workerAttention, workerSilence, workerSwitcherDetail, workerSwitcherLine } from "./workerAttention";

const worker: Worker = {
  id: "worker", hive_id: "hive", name: "Daisy", role: "worker", provider: "claude_code",
  workspace: "/projects/daisy", autostart: false, board_read: false, system_access: "none", position: 1, active_session_id: "session",
  running: true, attention_state: "buzzing", created_at: 1, updated_at: 1,
};

test("presents every worker state consistently", () => {
  expect(workerAttention(worker)).toMatchObject({ label: "Buzzing", compactLabel: "buzzing", expression: "thinking", presence: "online" });
  expect(workerAttention({ ...worker, attention_state: "awaiting_operator" })).toMatchObject({ label: "Awaiting you", presence: "waiting" });
  expect(workerAttention({ ...worker, attention_state: "blocked" })).toMatchObject({ label: "Blocked", expression: "blocked" });
  expect(workerAttention({ ...worker, running: false, attention_state: "sleeping" })).toMatchObject({ label: "Sleeping", presence: "offline" });
});

test("an expired operator lease presents as resting everywhere", () => {
  expect(workerAttention({ ...worker, attention_state: "with_operator", engagement_expires_at: 100 }, 100_000)).toMatchObject({
    state: "resting",
    label: "Resting",
    expression: "available",
  });
});

test("a pending decision does not claim the worker stopped at a terminal question", () => {
  const pending = { ...worker, attention_state: "awaiting_operator" as const, held_for_answer_since: 100 };
  expect(workerAttention(pending)).toMatchObject({
    state: "awaiting_operator", label: "Decision pending", compactLabel: "decision pending", presence: "waiting",
  });
  expect(workerSwitcherDetail(pending, "Review the release", true)).toBe("Decision pending · Review the release");
  // Removing the durable decision must not hide a provider-native question.
  expect(workerAttention({ ...pending, held_for_answer_since: undefined }).label).toBe("Awaiting you");
  for (const state of ["sleeping", "blocked", "with_operator"] as const) {
    expect(workerAttention({ ...pending, attention_state: state }).label).not.toBe("Decision pending");
  }
});

test("mobile worker details keep operational state visible before task context", () => {
  expect(workerSwitcherDetail({ ...worker, attention_state: "resting" }, "Review the release")).toBe("Resting · Review the release");
  expect(workerSwitcherDetail({ ...worker, running: false, attention_state: "sleeping" }, "Review the release")).toBe("Sleeping · Review the release");
  expect(workerSwitcherDetail({ ...worker, running: false, attention_state: "sleeping" })).toBe("Sleeping · tap to wake");
});

test("active work and a pending decision remain visible together without changing attention", () => {
  const pending: Worker = { ...worker, attention_state: "awaiting_operator", held_for_answer_since: 100, provider_activity: "active" };
  expect(workerAttention(pending)).toMatchObject({
    state: "awaiting_operator", label: "Buzzing · decision pending", expression: "thinking", presence: "waiting",
  });
  expect(workerSwitcherDetail(pending, "Route other work", true)).toBe("Buzzing · decision pending · Route other work");
  for (const activity of [undefined, "unknown", "resting", "awaiting_operator"] as const) {
    expect(workerAttention({ ...pending, provider_activity: activity }).label).toBe("Decision pending");
  }
  expect(workerAttention({ ...pending, held_for_answer_since: undefined }).label).toBe("Awaiting you");
  for (const state of ["sleeping", "blocked", "with_operator"] as const) {
    expect(workerAttention({ ...pending, attention_state: state }).label).not.toContain("decision pending");
  }
});

test("reports how long a loaded worker has been silent", () => {
  const now = 1_800_000_000_000;
  const silentFor = (seconds: number) => ({ ...worker, running: true, last_output_at: now / 1000 - seconds });

  expect(workerSilence(silentFor(30), now)).toBeUndefined();
  expect(workerSilence(silentFor(4 * 60), now)).toBe("4m");
  expect(workerSilence(silentFor(3 * 3600), now)).toBe("3h");
  expect(workerSilence(silentFor(2 * 86400), now)).toBe("2d");
});

test("says nothing about silence it cannot know", () => {
  const now = 1_800_000_000_000;

  // An unloaded worker has no terminal to have been silent.
  expect(workerSilence({ ...worker, running: false, last_output_at: now / 1000 - 9999 }, now)).toBeUndefined();
  // A terminal host that predates the field reports nothing rather than zero.
  expect(workerSilence({ ...worker, running: true }, now)).toBeUndefined();
});

test("names the other device holding a worker's terminal", () => {
  const engaged = { ...worker, engaged_device_id: "phone", engaged_device_class: "mobile" as const };

  expect(foreignEngagement(engaged, "desktop-1")?.deviceClass).toBe("mobile");
  expect(foreignEngagement(engaged, "desktop-1")?.detail).toContain("a phone");
  expect(foreignEngagement(engaged, "desktop-1")?.detail).toContain("take over");
});

test("stays quiet when this device already holds the terminal", () => {
  const mine = { ...worker, engaged_device_id: "desktop-1", engaged_device_class: "desktop" as const };

  expect(foreignEngagement(mine, "desktop-1")).toBeUndefined();
  // Nobody engaged is not the same as somebody else engaged.
  expect(foreignEngagement(worker, "desktop-1")).toBeUndefined();
});

test("tells a worker with nothing to do apart from one whose task is still running", () => {
  // The operator saw a roster of Resting workers and could not tell which had
  // finished and which had left something going. The classifier is right that
  // the turn is over — a resting prompt outranks a background shell, and
  // treating it as busy stalled the whole Hive — so this changes what is shown,
  // not the worker's state. The operator, 2026-10-22: with shells running "they
  // are not really resting but also buzzing".
  const idle = { ...worker, running: true, attention_state: "resting" as const };
  const stillRunning = { ...idle, background_work: true };

  expect(workerAttention(idle).label).toBe("Resting");
  expect(workerAttention(stillRunning).label).toBe("Buzzing · task running");
  expect(workerAttention(stillRunning).state).toBe("buzzing");
  expect(workerAttention(stillRunning).expression).toBe(workerAttention({ ...idle, attention_state: "buzzing" }).expression);
  // The worker itself is unchanged, so delivery still sees a resting prompt.
  expect(stillRunning.attention_state).toBe("resting");
});

test("a worker with shells running says how many", () => {
  const idle = { ...worker, running: true, attention_state: "resting" as const };

  expect(workerAttention({ ...idle, background_work: true, background_shells: 1 }).label).toBe("Buzzing · 1 shell");
  expect(workerAttention({ ...idle, background_work: true, background_shells: 2 }).compactLabel).toBe("buzzing · 2 shells");
  expect(workerAttention({ ...idle, background_work: true, background_shells: 1, background_monitors: 1 }).label)
    .toBe("Buzzing · 1 shell · 1 monitor");
  // A count with no running flag is not trusted on its own.
  expect(workerAttention({ ...idle, background_shells: 1 }).label).toBe("Resting");
});

test("a worker the operator holds still says what it left running", () => {
  // The operator, 2026-12-01: their row read WITH YOU beside a terminal
  // showing a CI monitor and an agent running, and nothing said so.
  const held = { ...worker, running: true, attention_state: "with_operator" as const, engagement_expires_at: 2_000_000_000 };
  const now = 1_800_000_000_000;

  expect(workerAttention({ ...held, background_work: true, background_monitors: 1 }, now)).toMatchObject({
    state: "with_operator", label: "With you", presence: "engaged", backgroundWork: "1 monitor running",
  });
  expect(workerAttention({ ...held, background_work: true }, now).backgroundWork).toBe("task running");
  expect(workerAttention(held, now).backgroundWork).toBeUndefined();
  // Its lease ended, it is a resting worker with something running again.
  expect(workerAttention({ ...held, background_work: true, background_monitors: 1, engagement_expires_at: 100 }, now).label)
    .toBe("Buzzing · 1 monitor");
});

/**
 * A worker inside an active turn should not read like one with nothing to do.
 *
 * The operator's row said "Resting · An email task can comple…" while that
 * worker was mid-turn, and they wrote "it shows resting even though it's
 * actively working". The assignment was already on the line; the state word led
 * and the title read as decoration.
 *
 * Resting is not wrong — it describes the PROMPT, which really is idle between
 * one thing and the next. It just does not describe the TURN, and the turn is
 * what somebody scanning a list of workers is asking about.
 */
test("an active assignment leads the switcher line instead of the resting prompt", () => {
  const running = { ...worker, running: true, attention_state: "resting" as const };

  expect(workerSwitcherDetail(running, "Fix the importer", true)).toBe("Active assignment · Fix the importer");

  // NOT for work that is merely assigned. Ready, blocked and draft do not make
  // a worker busy, and claiming they do would make the word meaningless.
  expect(workerSwitcherDetail(running, "Fix the importer", false)).toBe("Resting · Fix the importer");
  expect(workerSwitcherDetail(running, "Fix the importer")).toBe("Resting · Fix the importer");

  // AND NOT WHEN THE WORKER IS WAITING ON THE OPERATOR. That state outranks
  // resting, so it must survive untouched — telling somebody a worker is
  // Working when it is blocked on their answer is worse than the original bug.
  const waiting = { ...running, attention_state: "awaiting_operator" as const };
  expect(workerSwitcherDetail(waiting, "Fix the importer", true)).toBe("Awaiting you · Fix the importer");

  // AND THE TURN-ENDED-WITH-WORK-RUNNING LABEL KEEPS ITS OWN ANSWER, which is a
  // different question from this one.
  const leftRunning = { ...running, background_work: true, background_shells: 1 };
  expect(workerSwitcherDetail(leftRunning, "Fix the importer", false))
    .toBe("Buzzing · 1 shell running · Fix the importer");
  // The pill holds the word alone, so it cannot crowd the name beside it.
  expect(workerSwitcherLine(leftRunning).state).toBe("Buzzing");
  expect(workerSwitcherLine(leftRunning).rest).toBe("1 shell running");

  // A sleeping worker is still sleeping, whatever the board believes.
  const asleep = { ...worker, running: false, attention_state: "sleeping" as const };
  expect(workerSwitcherDetail(asleep, "Fix the importer", true)).toBe("Sleeping · Fix the importer");
});

/**
 * Four and a half minutes of silence is what actually hurt.
 *
 * Two tasks were routed to a sleeping Voice Bridge worker at 20:40:57. The
 * coordinator woke it at 20:45:28. Nothing anywhere said a wake was coming, so
 * the operator watched a worker marked Sleeping, concluded "the queen didn't
 * wake the worker", and filed that report FIFTEEN SECONDS after it woke.
 *
 * Queen had done nothing wrong and neither had they. The wake sat in
 * coordinator_actions the whole time. The fact existed; no surface showed it.
 */
test("a worker with a wake in flight says so instead of just sleeping", () => {
  const asleep = { ...worker, running: false, attention_state: "sleeping" as const };
  const waking = { ...asleep, waking_since: 1_788_036_057 };

  expect(workerAttention(asleep).label).toBe("Sleeping");
  expect(workerAttention(waking).label).toBe("Waking…");

  // SAME STATE, deliberately. An asleep worker really is asleep; this is a fact
  // beside the state, like background_work. Rewriting what Sleeping means for
  // every consumer to carry one more piece of news is how the Resting collapse
  // happened, and delivery and coordination both route on this.
  expect(workerAttention(waking).state).toBe("sleeping");
  expect(workerAttention(waking).presence).toBe(workerAttention(asleep).presence);
});

/**
 * A wake recorded against a worker that is already running is stale
 * bookkeeping, not news — and saying "Waking…" over a live terminal would be
 * worse than saying nothing.
 */
test("a running worker is never described as waking", () => {
  const running = {
    ...worker, running: true, attention_state: "resting" as const,
    waking_since: 1_788_036_057,
  };

  expect(workerAttention(running).label).toBe("Resting");
});

/**
 * ⚠️ THE WORD AND THE COLOUR COME FROM ONE CALL, OR THEY WILL DISAGREE.
 *
 * The phone's picker now draws three things from this line — a filled pill, a
 * state-coloured dot and the row's own edge — where it used to draw one
 * sentence. The first time all three were on screen together, a worker recorded
 * as resting-but-not-running (which the board does produce, and the harness
 * fixture has carried for months) showed a SLEEPING pill beside a resting dot,
 * because the pill came from this line's own running check and the dot came
 * from `workerAttention` directly.
 *
 * Two channels contradicting each other is worse than the one channel this
 * replaced, so the key and the presence ride along with the word.
 */
test("the switcher line's colour follows its own word, not the raw attention state", () => {
  const restingButUnloaded = { ...worker, running: false, attention_state: "resting" as const };

  // The word was always "Sleeping" here and still is.
  expect(workerSwitcherLine(restingButUnloaded).state).toBe("Sleeping");
  // And now so is everything drawn beside it.
  expect(workerSwitcherLine(restingButUnloaded).key).toBe("sleeping");
  expect(workerSwitcherLine(restingButUnloaded).presence).toBe("offline");
  // The raw state it disagrees with, so this test fails if the caller goes back
  // to reading it directly.
  expect(workerAttention(restingButUnloaded).state).toBe("resting");

  // A running worker is unchanged: key and presence are the attention state's.
  const buzzing = { ...worker, running: true, attention_state: "buzzing" as const };
  expect(workerSwitcherLine(buzzing).key).toBe("buzzing");
  expect(workerSwitcherLine(buzzing).presence).toBe("online");

  // "Active assignment" describes the TURN and deliberately does not change the
  // state, so it keeps resting's own quiet colour rather than borrowing one that
  // would claim the prompt is busy.
  const restingWithWork = { ...worker, running: true, attention_state: "resting" as const };
  const active = workerSwitcherLine(restingWithWork, "Fix the importer", true);
  expect(active.state).toBe("Active assignment");
  expect(active.key).toBe("resting");

  // And the joined string every existing caller reads is byte-for-byte what it
  // always was.
  expect(workerSwitcherDetail(restingButUnloaded)).toBe("Sleeping · tap to wake");
});

// ADR 0123: what Claude itself reports about a turn.
test("a turn that died on an API error reads as blocked, with the reason on its own line", () => {
  const stopped: Worker = { ...worker, attention_state: "resting", turn_failure: "rate_limit" };
  expect(workerAttention(stopped)).toMatchObject({
    state: "blocked", label: "Blocked · rate limit", word: "Blocked", notice: "Turn stopped: rate limit", presence: "blocked",
  });
  expect(workerSwitcherDetail(stopped, "Fix the build", true)).toBe("Blocked · Turn stopped: rate limit · Fix the build");
  for (const [failure, reason] of [
    ["overloaded", "API overloaded"], ["authentication", "login refused"], ["billing", "account or billing"],
    ["server", "API error"], ["other", "API error"],
  ] as const) {
    expect(workerAttention({ ...stopped, turn_failure: failure }).label).toBe(`Blocked · ${reason}`);
  }
  // Only a resting prompt reads as Blocked. A usage limit Claude will not
  // resume is waiting on someone, and the line still says what stopped it.
  expect(workerAttention({ ...stopped, attention_state: "awaiting_operator" })).toMatchObject({
    label: "Awaiting you", notice: "Turn stopped: rate limit",
  });
  expect(workerAttention({ ...stopped, running: false, attention_state: "sleeping" }).label).toBe("Sleeping");
});

test("an auto-mode refusal and dropped tools get a line of their own without hiding the state", () => {
  const denied: Worker = {
    ...worker, attention_state: "buzzing",
    auto_mode_denial: { tool: "Bash", reason: "[Irreversible Local Destruction]" },
  };
  expect(workerAttention(denied)).toMatchObject({
    label: "Buzzing", notice: "Auto mode blocked Bash (Irreversible Local Destruction)",
  });
  expect(workerAttention(denied).word).toBeUndefined();
  const both: Worker = { ...denied, tools_disconnected: true };
  expect(workerAttention(both).notice).toBe("Auto mode blocked Bash (Irreversible Local Destruction) · Swarm tools disconnected");
  // A pending decision keeps its own words in the pill.
  const pending: Worker = { ...worker, attention_state: "awaiting_operator", held_for_answer_since: 100, tools_disconnected: true };
  expect(workerAttention(pending)).toMatchObject({ label: "Decision pending", notice: "Swarm tools disconnected" });
  expect(workerSwitcherDetail(pending)).toBe("Decision pending · Swarm tools disconnected");
  // A worker that is not running has no turn to report on.
  expect(workerAttention({ ...both, running: false, attention_state: "sleeping" }).notice).toBeUndefined();
});

test("shells and a turn report share the switcher line", () => {
  const shells: Worker = { ...worker, attention_state: "resting", background_work: true, background_shells: 2, tools_disconnected: true };
  expect(workerAttention(shells)).toMatchObject({ word: "Buzzing", backgroundWork: "2 shells running", notice: "Swarm tools disconnected" });
  expect(workerSwitcherDetail(shells)).toBe("Buzzing · 2 shells running · Swarm tools disconnected");
});
