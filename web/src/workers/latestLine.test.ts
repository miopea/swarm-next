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

test("the numbers and links a worker cites do not take the header's two lines", () => {
  const id = "01a2cd5c-e56f-7202-a22b-8a0c2e80d3f8";
  const head = "3b0d5655732249ab7e4672c6726bc916df4b5c75";
  expect(latestLine(`The operator answered "Not now" (decision ${id}), so nothing moved.`)).toBe('The operator answered "Not now", so nothing moved.');
  expect(latestLine(`Built, waiting for your GO: PR #1441, head ${head}, 7 of 7 checks passed.`)).toBe("Built, waiting for your GO: PR #1441, 7 of 7 checks passed.");
  expect(latestLine(`PR #764 drops it (https://github.com/example/garden/pull/764, head ${head}).`)).toBe("PR #764 drops it.");
  expect(latestLine('Restarted (decision 01a2c9e8, resolved). It is up.')).toBe("Restarted. It is up.");
  expect(latestLine("Read back: https://garden.example/api/v1/strings?ns=a gives the legend.")).toBe("Read back: garden.example gives the legend.");
  // An aside that cites nothing is part of the sentence.
  expect(latestLine("Two parts (166 and 167) are applied.")).toBe("Two parts (166 and 167) are applied.");
  expect(latestLine(id)).toBe(id);
});
