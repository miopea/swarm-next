import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";

import { PresenceModeSummary } from "./PresenceModeSummary";

/**
 * On a phone the header chip that names the mode is a bare dot, so the
 * operator could not tell whether the Hive was in Night Watch. The System
 * panel says it in words, and says it again when the mode changes.
 */
test("the phone's System panel names the mode and why, and follows a change of mode", () => {
  const { rerender } = render(<PresenceModeSummary presence={{ mode: "night_watch", manual_mode: "night_watch", source: "manual" }} />);
  const summary = screen.getByRole("region", { name: "Mode" });
  expect(summary).toHaveTextContent("Night Watch");
  expect(summary).toHaveTextContent("Manual override");
  expect(summary).toHaveClass("night_watch");

  rerender(<PresenceModeSummary presence={{ mode: "at_hive", manual_mode: null, source: "active_device" }} />);
  expect(summary).toHaveTextContent("At Hive");
  expect(summary).toHaveTextContent("Active device detected");
  expect(summary).not.toHaveTextContent("Night Watch");

  rerender(<PresenceModeSummary presence={{ mode: "away", manual_mode: null, source: "screen_locked" }} />);
  expect(summary).toHaveTextContent("Reachable");
  expect(summary).toHaveTextContent("Computer lock detected");
});

test("a scheduled Night Watch says the schedule set it", () => {
  render(<PresenceModeSummary presence={{ mode: "night_watch", manual_mode: null, source: "scheduled" }} />);
  const summary = screen.getByRole("region", { name: "Mode" });
  expect(summary).toHaveTextContent("Night Watch");
  expect(summary).toHaveTextContent("Night Watch schedule");
});

test("the phone's System panel shows no mode before the first presence reading", () => {
  const { container } = render(<PresenceModeSummary presence={undefined} />);
  expect(container).toBeEmptyDOMElement();
});
