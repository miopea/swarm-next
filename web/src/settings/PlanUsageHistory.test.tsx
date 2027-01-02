import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";

import { normalizePlanHistory, normalizePlanUsage, type PlanHour } from "../api/usage";
import { planOutlookText } from "../shared/planOutlook";
import PlanUsageHistory, { byDay, recentHours } from "./PlanUsageHistory";

const NOW = new Date(2027, 0, 2, 14, 30).getTime();
const HOUR = Math.floor(NOW / 3_600_000) * 3600;
const hour = (ago: number, points: number, spread = false): PlanHour => ({ starts_at: HOUR - ago * 3600, points, spread });

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

test("an hour nobody read keeps its place and is not shown as zero", () => {
  const slots = recentHours([hour(3, 2), hour(1, 0)], NOW, 4);
  expect(slots.map((slot) => slot.hour?.points)).toEqual([2, undefined, 0, undefined]);
});

test("hours add up to local days", () => {
  expect(byDay([hour(20, 1.2), hour(19, 2), hour(1, 0.3), hour(0, 0.4)], NOW).map(({ points }) => points)).toEqual([3.2, 0.7]);
  expect(byDay([hour(0, 1)], NOW)[0].day).toBe("Today");
});

test("the outlook is called an estimate, and says when there is none", () => {
  const at = NOW / 1000 + 6 * 3600;
  const runsOut = planOutlookText({ state: "runs_out", at, points_per_hour: 2.3, over_seconds: 18_000 }, NOW);
  expect(runsOut).toMatch(/^Estimate: runs out around 8:30.PM, before it resets\. At the pace of the last 5 hours \(2\.3% an hour\)\.$/u);
  expect(planOutlookText({ state: "runs_out", at: NOW / 1000 - 60, points_per_hour: 2, over_seconds: 3600 }, NOW)).toContain("about to run out");
  expect(planOutlookText({ state: "lasts_until_reset", points_per_hour: 1, over_seconds: 3600 }, NOW)).toContain("lasts until it resets. At the pace of the last hour (1% an hour)");
  expect(planOutlookText({ state: "too_few_readings" }, NOW)).toContain("too few readings");
  expect(planOutlookText({ state: "no_recent_reading" }, NOW)).toContain("No estimate");
});

test("a body from an older API draws nothing it was not given", () => {
  expect(normalizePlanHistory({ error: "not found" })).toEqual({});
  expect(normalizePlanHistory({ seven_day: { used_percent: 5, read_at: 1, resets_at: 2, recorded_from: 1 } }).seven_day)
    .toMatchObject({ hours: [], outlook: { state: "too_few_readings" } });
  const reading = { read_at: 1, seven_day: { used_percent: 5, resets_at: 2 } };
  expect(normalizePlanUsage({ reading })).not.toHaveProperty("outlook");
  expect(normalizePlanUsage({ reading, outlook: { seven_day: { state: "runs_out" } } })).not.toHaveProperty("outlook");
});

test("the card shows the estimate, each hour and where the readings start", async () => {
  vi.useFakeTimers({ now: NOW, toFake: ["Date"] });
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({
    seven_day: {
      used_percent: 86, read_at: NOW / 1000 - 120, resets_at: HOUR + 5 * 86_400, recorded_from: HOUR - 2 * 3600,
      outlook: { state: "runs_out", at: NOW / 1000 + 6 * 3600, points_per_hour: 2.3, over_seconds: 7_200 },
      hours: [hour(2, 2), hour(1, 1.5, true), hour(0, 0.5)],
    },
  }), { status: 200, headers: { "content-type": "application/json" } })));
  render(<PlanUsageHistory operatorToken="token" />);
  expect(await screen.findByText("86%")).toBeVisible();
  expect(screen.getByText(/^Estimate: runs out around/)).toBeVisible();
  const [hours, days] = screen.getAllByRole("list");
  expect(within(hours).getAllByRole("listitem")).toHaveLength(12);
  expect(within(hours).getByText(/: 1\.5%$/)).toBeInTheDocument();
  expect(within(hours).getAllByText(/: no reading$/)).toHaveLength(9);
  expect(within(days).getByText("Today")).toBeVisible();
  expect(screen.getByText(/Paler hours/)).toBeVisible();
  expect(screen.getByText(/Readings start/)).toBeVisible();
  expect(screen.queryByText(/5-hour limit/)).not.toBeInTheDocument();
});
