import { afterEach, expect, test, vi } from "vitest";
import { browserPerformance, BrowserPerformanceRecorder, installBrowserPerformanceCapture } from "./browserPerformance";
import { HourlyBrowserEvidence } from "./hourlyBrowserEvidence";
import { TimeAway } from "./timeAway";

afterEach(() => { vi.restoreAllMocks(); });

/** A page whose two clocks and visibility the test moves by hand. */
function page() {
  const clock = { mono: 1_000, wall: 1_700_000_000_000, hidden: false };
  const away = new TimeAway(() => clock.mono, () => clock.wall, () => clock.hidden);
  const advance = (ms: number) => { clock.mono += ms; clock.wall += ms; };
  return { clock, away, advance };
}

test("a sample across a hidden period is dropped before any evidence sees it", () => {
  const { clock, away, advance } = page();
  const recorder = new BrowserPerformanceRecorder(() => clock.wall, away);
  const collector = new HourlyBrowserEvidence("build", () => "00000000-0000-0000-0000-000000000001");
  recorder.attachHourlySink((metric, duration, at) => collector.record(metric, duration, at));
  away.sync();
  advance(100);
  clock.hidden = true;
  away.sync();
  advance(30_000);
  clock.hidden = false;
  away.sync();
  advance(50);
  // A reconnect that began before the tab was hidden and ended after it came back.
  recorder.record("terminal_reconnect", 30_150);
  expect(recorder.droppedAway).toBe(1);
  expect(collector.next(clock.wall)).toBeUndefined();
  expect(recorder.snapshot().buckets).toEqual([]);
  expect(recorder.snapshot().incidents).toEqual([]);
  // The next one, wholly after the return, is evidence as before.
  recorder.record("terminal_reconnect", 40);
  expect(recorder.droppedAway).toBe(1);
  expect(collector.next(clock.wall)?.terminal_reconnect.count).toBe(1);
  expect(recorder.snapshot().buckets[0].metrics.terminal_reconnect?.count).toBe(1);
});

test("a sample ending while hidden is dropped even when no page event announced it", () => {
  const { clock, away, advance } = page();
  const recorder = new BrowserPerformanceRecorder(() => clock.wall, away);
  away.sync();
  advance(500);
  clock.hidden = true;
  recorder.record("terminal_render", 400);
  expect(recorder.droppedAway).toBe(1);
  advance(500);
  clock.hidden = false;
  advance(500);
  // Seen late, the hidden time runs from the first sample to the next look.
  recorder.record("terminal_render", 400);
  expect(recorder.droppedAway).toBe(2);
  advance(500);
  recorder.record("terminal_render", 400);
  expect(recorder.droppedAway).toBe(2);
});

test("a sleep drops the sample across it, and a wall clock stepped back drops nothing", () => {
  const { clock, away, advance } = page();
  const recorder = new BrowserPerformanceRecorder(() => clock.wall, away);
  away.sync();
  advance(200);
  // Ten minutes asleep: the wall clock moved on and the monotonic clock paused.
  clock.wall += 600_000;
  advance(300);
  recorder.record("terminal_socket", 500);
  expect(recorder.droppedAway).toBe(1);
  advance(1_000);
  recorder.record("terminal_socket", 400);
  expect(recorder.droppedAway).toBe(1);
  advance(1_000);
  clock.wall -= 600_000;
  recorder.record("terminal_socket", 900);
  expect(recorder.droppedAway).toBe(1);
  // Under the threshold, ordinary drift between the clocks drops nothing.
  advance(1_000);
  clock.wall += 1_500;
  recorder.record("terminal_socket", 900);
  expect(recorder.droppedAway).toBe(1);
});

test("overlapping reasons keep the page away until every one has ended", () => {
  const { clock, away, advance } = page();
  clock.hidden = true;
  away.sync();
  advance(100);
  away.leave("frozen");
  advance(100);
  clock.hidden = false;
  away.sync();
  advance(100);
  expect(away.overlaps(10)).toBe(true);
  away.back("frozen");
  advance(100);
  expect(away.overlaps(50)).toBe(false);
  expect(away.overlaps(150)).toBe(true);
  expect(away.retained).toBe(1);
});

test("time away is bounded and expires, and a sample reaching past the cap is still dropped", () => {
  const { away, advance } = page();
  away.sync();
  for (let index = 0; index < 70; index++) {
    away.leave("frozen");
    advance(10);
    away.back("frozen");
    advance(10);
  }
  expect(away.retained).toBe(64);
  // Six periods were let go. After the last one nothing is away, and a sample
  // reaching back past the cap still crosses every kept period.
  advance(100);
  expect(away.overlaps(50)).toBe(false);
  expect(away.overlaps(1_450)).toBe(true);
  // Periods a day old are let go; no sample the recorder accepts can reach them.
  advance(25 * 3_600_000);
  expect(away.overlaps(1_000)).toBe(false);
  expect(away.retained).toBe(0);
  expect(away.overlaps(24 * 3_600_000 + 1)).toBe(true);
});

test("the capture owner feeds page events to the tracker and stops with it", () => {
  let mono = 10_000;
  let wall = 1_700_000_000_000;
  vi.spyOn(performance, "now").mockImplementation(() => mono);
  vi.spyOn(Date, "now").mockImplementation(() => wall);
  const tick = (ms: number) => { mono += ms; wall += ms; };
  const stop = installBrowserPerformanceCapture();
  const before = browserPerformance.droppedAway;
  try {
    tick(1_000);
    browserPerformance.record("route", 50);
    expect(browserPerformance.droppedAway - before).toBe(0);
    window.dispatchEvent(new Event("pagehide"));
    tick(1_000);
    window.dispatchEvent(new Event("pageshow"));
    tick(100);
    browserPerformance.record("route", 500);
    expect(browserPerformance.droppedAway - before).toBe(1);
    document.dispatchEvent(new Event("freeze"));
    tick(1_000);
    document.dispatchEvent(new Event("resume"));
    tick(100);
    browserPerformance.record("route", 500);
    expect(browserPerformance.droppedAway - before).toBe(2);
    tick(1_000);
    browserPerformance.record("route", 500);
    expect(browserPerformance.droppedAway - before).toBe(2);
  } finally { stop(); }
  tick(1_000);
  window.dispatchEvent(new Event("pagehide"));
  tick(100);
  browserPerformance.record("route", 50);
  expect(browserPerformance.droppedAway - before).toBe(2);
});
