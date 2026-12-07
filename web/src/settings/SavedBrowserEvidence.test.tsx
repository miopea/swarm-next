import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { fetchBrowserEvidence, type BrowserEvidenceHour } from "../api";
import SavedBrowserEvidence, { summarizeBrowserEvidence } from "./SavedBrowserEvidence";

vi.mock("../api", () => ({ fetchBrowserEvidence: vi.fn() }));
afterEach(() => { cleanup(); vi.resetAllMocks(); });
function capture(build: string, count: number, total: number): BrowserEvidenceHour {
  const timing = { count: 0, total_ms: 0, max_ms: 0 };
  return { capture_id: "id", build, hour: 3600, revision: 1, long_task: timing, interaction: timing,
    route: { count, total_ms: total, max_ms: total / count }, terminal_render: timing, terminal_reconnect: timing,
    terminal_grant: timing, terminal_socket: timing, terminal_restore: timing };
}

test("build summaries use sample-weighted means and separate builds", () => {
  const rows = summarizeBrowserEvidence([capture("a", 1, 100), capture("a", 9, 90), capture("b", 1, 20)]);
  expect(rows).toHaveLength(2);
  expect(rows[0].metrics.route).toEqual({ count: 10, total_ms: 190, max_ms: 100, buckets: new Array(17).fill(0), bucketed: 0 });
});

function bucketed(build: string, count: number, total: number, max: number, samples: Record<number, number>): BrowserEvidenceHour {
  const buckets = new Array<number>(17).fill(0);
  for (const [index, value] of Object.entries(samples)) buckets[Number(index)] = value;
  return { ...capture(build, count, total), route: { count, total_ms: total, max_ms: max, buckets } };
}

test("percentiles are bucket upper bounds over the samples that have histograms", async () => {
  vi.mocked(fetchBrowserEvidence).mockResolvedValueOnce([
    bucketed("new", 4, 400, 200, { 2: 3, 6: 1 }),
    capture("new", 6, 60),
    bucketed("slow", 2, 140_000, 70_000, { 16: 2 }),
    capture("old", 2, 40),
  ]);
  render(<SavedBrowserEvidence operatorToken="token" />);
  expect(await screen.findByText("Navigation frame estimate: 10 samples · p50 ≤ 25 ms · p90 ≤ 250 ms of 4 with histograms · mean 46 ms · max 200 ms")).toBeInTheDocument();
  expect(screen.getByText("Navigation frame estimate: 2 samples · p50 > 60000 ms · p90 > 60000 ms · mean 70000 ms · max 70000 ms")).toBeInTheDocument();
  expect(screen.getByText("Navigation frame estimate: 2 samples · mean 20 ms · max 20 ms · no percentiles (kept before histograms)")).toBeInTheDocument();
  expect(screen.getByText(/upper edge of the bucket/)).toBeInTheDocument();
});

test("failed refresh retains saved evidence with unavailable status", async () => {
  vi.mocked(fetchBrowserEvidence).mockResolvedValueOnce([capture("build-a", 1, 100)])
    .mockRejectedValueOnce(new Error("offline"));
  render(<SavedBrowserEvidence operatorToken="token" />);
  expect(await screen.findByText("build-a · 1 capture")).toBeInTheDocument();
  expect(screen.getByText("Terminal apply latency: No samples")).toBeInTheDocument();
  expect(screen.getByText(/not confirmed screen paint/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Refresh saved history" }));
  expect(await screen.findByRole("status")).toHaveTextContent("unavailable");
  expect(screen.getByText("build-a · 1 capture")).toBeInTheDocument();
});

test("unmount cancels the history read", async () => {
  vi.mocked(fetchBrowserEvidence).mockImplementation((_token, signal) => {
    expect(signal.aborted).toBe(false);
    return new Promise(() => undefined);
  });
  const { unmount } = render(<SavedBrowserEvidence operatorToken="token" />);
  await act(async () => { await Promise.resolve(); });
  expect(fetchBrowserEvidence).toHaveBeenCalledTimes(1);
  unmount();
  for (const [, signal] of vi.mocked(fetchBrowserEvidence).mock.calls) expect(signal.aborted).toBe(true);
});
