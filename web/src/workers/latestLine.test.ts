import { expect, test } from "vitest";

import { latestLine, shortAge, startOfToday } from "./latestLine";

test("a wait says who and what, not only its first label", () => {
  expect(latestLine("Waiting on: operator\nNeeds: turn the setting on\nSteps:\n1. Settings"))
    .toBe("Waiting on you: turn the setting on");
  expect(latestLine("Waiting on: the supplier")).toBe("Waiting on the supplier");
});

test("a bare heading is passed over for the line that says something", () => {
  expect(latestLine("REPORT.\n\nThe trial worked.")).toBe("The trial worked.");
  expect(latestLine("The trial worked.\nWaiting on: Queen")).toBe("The trial worked.");
  // A note that is only a short word is still what it said.
  expect(latestLine("Started.")).toBe("Started.");
  expect(latestLine("  \n")).toBe("");
});

test("an age is short, and never negative when clocks disagree", () => {
  const now = 1_000_000 * 1000;
  expect(shortAge(1_000_010, now)).toBe("just now");
  expect(shortAge(1_000_000 - 360, now)).toBe("6 min");
  expect(shortAge(1_000_000 - 7_300, now)).toBe("2 h");
  expect(shortAge(1_000_000 - 200_000, now)).toBe("2 d");
});

test("today starts at the operator's own midnight", () => {
  expect(startOfToday(new Date(2026, 11, 31, 13, 5))).toBe(new Date(2026, 11, 31).getTime() / 1000);
});
