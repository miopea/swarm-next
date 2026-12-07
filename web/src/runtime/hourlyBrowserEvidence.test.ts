import { expect, test } from "vitest";
import { HourlyBrowserEvidence } from "./hourlyBrowserEvidence";
import { BrowserPerformanceRecorder } from "./browserPerformance";

/** A timing whose samples sit in the named buckets (index → samples). */
function timing(count: number, total_ms: number, max_ms: number, samples: Record<number, number>) {
  const buckets = new Array<number>(17).fill(0);
  for (const [index, value] of Object.entries(samples)) buckets[Number(index)] = value;
  return { count, total_ms, max_ms, buckets };
}

test("pre-phase pending captures restore with no phase samples, and new phases survive retry", () => {
  const source = new HourlyBrowserEvidence("old", () => "00000000-0000-0000-0000-000000000001");
  source.record("route", 10, 3_600_000);
  const stored = JSON.parse(source.serialize(3_600_000));
  for (const key of ["terminal_grant", "terminal_socket", "terminal_restore"]) delete stored.captures[0][key];
  const restored = new HourlyBrowserEvidence("new", () => "00000000-0000-0000-0000-000000000002");
  expect(restored.restore(JSON.stringify(stored), 3_600_000)).toBe(true);
  const old = restored.next(3_600_000)!;
  expect(old.terminal_restore).toEqual({ count: 0, total_ms: 0, max_ms: 0 });
  restored.acknowledge(old);
  restored.record("terminal_grant", 12, 3_601_000);
  restored.record("terminal_socket", 23, 3_601_010);
  restored.record("terminal_restore", 34, 3_601_020);
  const next = restored.next(3_601_020)!;
  expect(next.terminal_grant).toEqual(timing(1, 12, 12, { 1: 1 }));
  expect(next.terminal_socket).toEqual(timing(1, 23, 23, { 2: 1 }));
  expect(next.terminal_restore).toEqual(timing(1, 34, 34, { 3: 1 }));
  const retry = new HourlyBrowserEvidence("new");
  expect(retry.restore(restored.serialize(3_601_020), 3_601_020)).toBe(true);
  expect(retry.next(3_601_020)).toEqual(next);
});

test("reload preserves pending identity and build without appending to restored captures", () => {
  const id = "00000000-0000-0000-0000-000000000001";
  const old = new HourlyBrowserEvidence("old-build", () => id);
  old.record("route", 10, 3_600_000);
  const restored = new HourlyBrowserEvidence("new-build", () => "00000000-0000-0000-0000-000000000002");
  expect(restored.restore(old.serialize(3_600_000), 3_600_000)).toBe(true);
  expect(restored.next(3_600_000)).toEqual(old.next(3_600_000));
  restored.record("route", 20, 3_601_000);
  const pending = restored.next(3_601_000)!;
  restored.acknowledge(pending);
  expect(restored.next(3_601_000)?.build).toBe("new-build");
  expect(restored.next(3_601_000)?.route.count).toBe(1);
});

test("expired loss excludes acknowledged samples even after reload", () => {
  const old = new HourlyBrowserEvidence("build", () => "00000000-0000-0000-0000-000000000001");
  old.record("route", 10, 3_600_000);
  old.acknowledge(old.next(3_600_000)!);
  old.record("route", 20, 3_601_000);
  const restored = new HourlyBrowserEvidence("build");
  expect(restored.restore(old.serialize(3_601_000), 3_601_000)).toBe(true);
  restored.next(26 * 3_600_000);
  expect(restored.status.dropped_samples).toBe(1);
});

test("untrusted storage is bounded and content fields are not restored", () => {
  const source = new HourlyBrowserEvidence("build", () => "00000000-0000-0000-0000-000000000001");
  source.record("route", 10, 3_600_000);
  const stored = JSON.parse(source.serialize(3_600_000));
  stored.captures[0].prompt = "private";
  const restored = new HourlyBrowserEvidence("build");
  expect(restored.restore(JSON.stringify(stored), 3_600_000)).toBe(true);
  expect(JSON.stringify(restored.next(3_600_000))).not.toContain("private");
  expect(new HourlyBrowserEvidence("build").restore(" ".repeat(65_537), 3_600_000)).toBe(false);
  expect(new HourlyBrowserEvidence("build").restore(JSON.stringify(stored), 26 * 3_600_000)).toBe(false);
});

test("hourly totals survive rolling local-window expiry and retries preserve identity", () => {
  const collector = new HourlyBrowserEvidence("1.4.1-dev-test", () => "id");
  collector.record("route", 10, 3_600_000);
  const first = collector.next(3_600_000)!;
  expect(collector.next(3_600_000)).toEqual(first);
  collector.record("route", 20, 3_601_000);
  collector.acknowledge(first);
  const next = collector.next(3_601_000)!;
  expect(next.capture_id).toBe(first.capture_id);
  expect(next.revision).toBeGreaterThan(first.revision);
  expect(next.route).toEqual(timing(2, 30, 20, { 1: 1, 2: 1 }));
  collector.acknowledge(next);
  collector.acknowledge(first);
  expect(collector.next(3_602_000)).toBeUndefined();
});

test("hours and acknowledgement state are bounded and expired loss is visible", () => {
  let id = 0;
  const collector = new HourlyBrowserEvidence("build", () => String(++id));
  for (let hour = 1; hour <= 25; hour++) collector.record("route", 1, hour * 3_600_000);
  expect(collector.status).toEqual({ retained: 24, dropped_samples: 1 });
  expect(collector.next(50 * 3_600_000)).toBeUndefined();
  expect(collector.status).toEqual({ retained: 0, dropped_samples: 25 });
});

test("backwards clocks and invalid measurements are omitted and counted", () => {
  const collector = new HourlyBrowserEvidence("build", () => "id");
  collector.record("route", 10, 5000);
  collector.record("route", 10, 4999);
  collector.record("route", Infinity, 5000);
  expect(collector.status.dropped_samples).toBe(2);
  expect(collector.next(5000)?.route.count).toBe(1);
});

test("recorder has one detachable numeric evidence owner", () => {
  const recorder = new BrowserPerformanceRecorder(() => 3_600_000);
  const collector = new HourlyBrowserEvidence("build", () => "id");
  const detach = recorder.attachHourlySink((metric, duration, at) => collector.record(metric, duration, at));
  expect(() => recorder.attachHourlySink(() => undefined)).toThrow();
  recorder.record("interaction", 12.3);
  detach();
  recorder.record("interaction", 20);
  expect(collector.next(3_600_000)?.interaction).toEqual(timing(1, 12, 12, { 1: 1 }));
});

test("unavailable capture identity does not interrupt terminal instrumentation", () => {
  const collector = new HourlyBrowserEvidence("build", () => { throw new Error("Unavailable"); });
  expect(() => collector.record("terminal_render", 10, 1000)).not.toThrow();
  expect(collector.status).toEqual({ retained: 0, dropped_samples: 1 });
});

test("a restored histogram must account for every sample, and a capture saved without one stays without", () => {
  const source = new HourlyBrowserEvidence("build", () => "00000000-0000-0000-0000-000000000001");
  source.record("route", 10, 3_600_000);
  source.record("route", 70_000, 3_600_001);
  const stored = JSON.parse(source.serialize(3_600_001));
  expect(stored.captures[0].route).toEqual(timing(2, 70_010, 70_000, { 1: 1, 16: 1 }));
  const restoredFrom = (change: (route: { buckets?: number[] }) => void) => {
    const copy = structuredClone(stored);
    change(copy.captures[0].route);
    const restored = new HourlyBrowserEvidence("build");
    return restored.restore(JSON.stringify(copy), 3_600_001) ? restored : undefined;
  };
  expect(restoredFrom(() => undefined)?.next(3_600_001)?.route).toEqual(stored.captures[0].route);
  expect(restoredFrom((route) => { route.buckets![1] = 2; })).toBeUndefined();
  expect(restoredFrom((route) => { route.buckets!.pop(); })).toBeUndefined();
  expect(restoredFrom((route) => { route.buckets![0] = -1; route.buckets![1] = 2; })).toBeUndefined();
  expect(restoredFrom((route) => { route.buckets![1] = 0.5; route.buckets![0] = 0.5; })).toBeUndefined();
  // Saved before histograms: retried exactly as it was saved, never given one.
  const legacy = restoredFrom((route) => { delete route.buckets; });
  expect(legacy?.next(3_600_001)?.route).toEqual({ count: 2, total_ms: 70_010, max_ms: 70_000 });
});
