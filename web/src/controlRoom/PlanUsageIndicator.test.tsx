import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { normalizePlanUsage, type PlanReading } from "../api/usage";
import PlanUsageIndicator, { PlanUsageSummary, age, currentWindows, untilReset } from "./PlanUsageIndicator";

const NOW = Date.UTC(2026, 11, 8, 22, 0, 0);
const seconds = (milliseconds: number) => Math.floor(milliseconds / 1000);

const weekOnly: PlanReading = {
  read_at: seconds(NOW) - 180,
  seven_day: { used_percent: 19, resets_at: seconds(NOW) + 6 * 86_400 + 3600 },
  account: "operator@example.com",
  plan: "Ultra",
};

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});
afterEach(() => vi.useRealTimers());

test("a plan without a five-hour window shows only its week", () => {
  render(<PlanUsageIndicator reading={weekOnly} />);
  const chip = screen.getByRole("button", { name: "Plan usage: Weekly limit 19% used" });
  expect(chip).toHaveTextContent("Week19%");
  expect(chip).not.toHaveTextContent("5h");
});

test("both windows show, the week first, with their levels", () => {
  render(<PlanUsageIndicator reading={{ ...weekOnly, five_hour: { used_percent: 91, resets_at: seconds(NOW) + 7800 } }} />);
  const chip = screen.getByRole("button", { name: "Plan usage: Weekly limit 19% used, 5-hour limit 91% used" });
  expect(chip).toHaveTextContent("Week19%5h91%");
  const windows = chip.querySelectorAll(".plan-usage-window");
  expect(windows[0]).toHaveAttribute("data-level", "normal");
  expect(windows[1]).toHaveAttribute("data-level", "high");
});

test("hover and keyboard focus reveal the resets, the account and the reading's age, and Escape dismisses them", () => {
  render(<PlanUsageIndicator reading={{ ...weekOnly, five_hour: { used_percent: 42, resets_at: seconds(NOW) + 7800 } }} />);
  const chip = screen.getByRole("button");
  const details = screen.getByRole("tooltip", { hidden: true });
  expect(details).not.toBeVisible();
  expect(chip).toHaveAttribute("aria-describedby", details.id);

  fireEvent.pointerEnter(chip.parentElement!);
  expect(details).toBeVisible();
  expect(details).toHaveTextContent("Weekly limit: 19% used");
  expect(details).toHaveTextContent("in 6 d 1 h");
  expect(details).toHaveTextContent("5-hour limit: 42% used");
  expect(details).toHaveTextContent("in 2 h 10 min");
  expect(details).toHaveTextContent("Signed in as operator@example.com");
  expect(details).toHaveTextContent("Ultra plan");
  expect(details).toHaveTextContent("Updated 3 min ago");

  fireEvent.pointerLeave(chip.parentElement!);
  expect(details).not.toBeVisible();

  fireEvent.focus(chip);
  expect(details).toBeVisible();
  fireEvent.keyDown(chip, { key: "Escape" });
  expect(details).not.toBeVisible();
  fireEvent.click(chip);
  expect(details).toBeVisible();
  fireEvent.blur(chip);
  expect(details).not.toBeVisible();
});

test("a window leaves the header when it resets, without another reading", () => {
  render(<PlanUsageIndicator reading={{ ...weekOnly, five_hour: { used_percent: 42, resets_at: seconds(NOW) + 60 } }} />);
  expect(screen.getByRole("button")).toHaveTextContent("5h42%");
  act(() => { vi.advanceTimersByTime(61_000 + 1000); });
  expect(screen.getByRole("button")).not.toHaveTextContent("5h");
  expect(screen.getByRole("button")).toHaveTextContent("Week19%");
});

test("nothing shows before any worker has read the plan, or once every window reset", () => {
  const { container, rerender } = render(<PlanUsageIndicator reading={null} />);
  expect(container).toBeEmptyDOMElement();
  rerender(<PlanUsageIndicator reading={{ read_at: 1, seven_day: { used_percent: 5, resets_at: seconds(NOW) - 1 } }} />);
  expect(container).toBeEmptyDOMElement();
  expect(currentWindows(undefined, NOW)).toEqual([]);
});

test("an account the reading does not name is not invented", () => {
  render(<PlanUsageIndicator reading={{ read_at: seconds(NOW), seven_day: weekOnly.seven_day }} />);
  fireEvent.focus(screen.getByRole("button"));
  const details = screen.getByRole("tooltip");
  expect(details).not.toHaveTextContent("Signed in");
  expect(details).toHaveTextContent("Updated just now");
});

test("times read as a person says them", () => {
  const at = seconds(NOW);
  expect(untilReset(at + 30, NOW)).toBe("in 1 min");
  expect(untilReset(at + 240, NOW)).toBe("in 4 min");
  expect(untilReset(at + 7200, NOW)).toBe("in 2 h");
  expect(untilReset(at + 7800, NOW)).toBe("in 2 h 10 min");
  expect(untilReset(at + 3 * 86_400, NOW)).toBe("in 3 d");
  expect(age(at - 10, NOW)).toBe("just now");
  expect(age(at - 7200, NOW)).toBe("2 h ago");
  expect(age(at - 3 * 86_400, NOW)).toBe("3 d ago");
});

test("the reader keeps only what the header can draw", () => {
  expect(normalizePlanUsage(null)).toBeNull();
  expect(normalizePlanUsage({ reading: null })).toBeNull();
  expect(normalizePlanUsage("<html>")).toBeNull();
  expect(normalizePlanUsage({ reading: { read_at: 5 } })).toBeNull();
  expect(normalizePlanUsage({ reading: { read_at: 5, seven_day: { used_percent: "18", resets_at: 9 } } })).toBeNull();
  expect(normalizePlanUsage({ reading: {
    read_at: 5,
    five_hour: { used_percent: 140, resets_at: 9 },
    seven_day: { used_percent: 18.6, resets_at: 10 },
    account: "  ",
    plan: "Ultra",
  } })).toEqual({
    read_at: 5,
    five_hour: { used_percent: 100, resets_at: 9 },
    seven_day: { used_percent: 18, resets_at: 10 },
    plan: "Ultra",
  });
});

/**
 * A phone hides the header that carries the chip, and it has no hover, so its
 * System panel writes the reading out. Operator, emailed from a phone: there
 * was nowhere on mobile to see the current usage.
 */
test("the phone summary writes out each window, its reset, the account and the reading's age", () => {
  render(<PlanUsageSummary reading={{ ...weekOnly, five_hour: { used_percent: 91, resets_at: seconds(NOW) + 7800 } }} />);
  const summary = screen.getByRole("region", { name: "Plan usage" });
  expect(summary).toHaveTextContent("Weekly limit: 19% used");
  expect(summary).toHaveTextContent("in 6 d 1 h");
  expect(summary).toHaveTextContent("5-hour limit: 91% used");
  expect(summary).toHaveTextContent("in 2 h 10 min");
  expect(summary).toHaveTextContent("Signed in as operator@example.com");
  expect(summary).toHaveTextContent("Ultra plan");
  expect(summary).toHaveTextContent("Updated 3 min ago");
  const details = summary.querySelectorAll(".plan-usage-detail[data-level]");
  expect(details[0]).toHaveAttribute("data-level", "normal");
  expect(details[1]).toHaveAttribute("data-level", "high");
});

test("the phone summary keeps its clock: a spent window leaves and the age grows without a new reading", () => {
  render(<PlanUsageSummary reading={{ ...weekOnly, five_hour: { used_percent: 91, resets_at: seconds(NOW) + 90 } }} />);
  const summary = screen.getByRole("region", { name: "Plan usage" });
  expect(summary).toHaveTextContent("5-hour limit");
  act(() => { vi.advanceTimersByTime(2 * 60_000); });
  expect(summary).not.toHaveTextContent("5-hour limit");
  expect(summary).toHaveTextContent("Weekly limit: 19% used");
  expect(summary).toHaveTextContent("Updated 5 min ago");
});

test("the phone summary shows nothing before any worker has read the plan", () => {
  const { container } = render(<PlanUsageSummary reading={null} />);
  expect(container).toBeEmptyDOMElement();
});
