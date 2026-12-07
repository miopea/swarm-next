import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { fetchCoordinationPasses, type CoordinationPassSummary } from "../api/coordinationPasses";
import CoordinationPasses from "./CoordinationPasses";

vi.mock("../api/coordinationPasses", () => ({ fetchCoordinationPasses: vi.fn() }));
afterEach(() => { cleanup(); vi.resetAllMocks(); });

function summary(): CoordinationPassSummary {
  return { window_seconds: 3600, capacity: 2048, oldest_at: 1_796_000_000, kinds: [
    { kind: "tick", passes: 40, coalesced: 0, p50_ms: 310, p90_ms: 820, max_ms: 1900, total_ms: 16000 },
    { kind: "wakeup", passes: 0, coalesced: 0, p50_ms: null, p90_ms: null, max_ms: null, total_ms: 0 },
    { kind: "deadline", passes: 1, coalesced: 0, p50_ms: 400, p90_ms: 400, max_ms: 400, total_ms: 400 },
    { kind: "after_change", passes: 120, coalesced: 35, p50_ms: 90, p90_ms: 450, max_ms: 3100, total_ms: 20000 },
  ] };
}

/** ADR 0204: each kind of pass with its timing, and how many calls a later pass covered. */
test("shows each kind of pass with its timing and the calls a later pass covered", async () => {
  vi.mocked(fetchCoordinationPasses).mockResolvedValue(summary());
  render(<CoordinationPasses operatorToken="token" />);
  expect(await screen.findByText(/The last 60 minutes, from up to 2,048 passes kept in memory since/)).toBeInTheDocument();
  expect(screen.getByText(/Supervisor, on its interval: 40 passes · p50 310 ms · p90 820 ms · max 1900 ms/)).toBeInTheDocument();
  expect(screen.getByText(/Supervisor, at a pacing cooldown's end: 1 pass · p50 400 ms/)).toBeInTheDocument();
  expect(screen.getByText(/Delivery after a change: 120 passes · 35 covered by a later pass · p50 90 ms/)).toBeInTheDocument();
  expect(screen.getByText(/Supervisor, woken for a question: 0 passes · no timed passes/)).toBeInTheDocument();
  expect(fetchCoordinationPasses).toHaveBeenCalledWith("token", expect.any(AbortSignal));
});

test("an empty record and an unavailable API never read as a quiet Hive", async () => {
  vi.mocked(fetchCoordinationPasses).mockResolvedValueOnce({ ...summary(), oldest_at: null, kinds: [] });
  render(<CoordinationPasses operatorToken="token" />);
  expect(await screen.findByText(/No passes are recorded yet/)).toBeInTheDocument();
  expect(screen.getByText(/do not establish a healthy Hive/)).toBeInTheDocument();
  cleanup();
  vi.mocked(fetchCoordinationPasses).mockRejectedValueOnce(new Error("404"));
  render(<CoordinationPasses operatorToken="token" />);
  expect(await screen.findByText("Pass timing is unavailable on this API. No timing was inferred.")).toBeInTheDocument();
});
