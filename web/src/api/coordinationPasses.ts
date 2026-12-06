import { authenticatedFetch } from "./request";

/** Why a coordination pass ran (ADR 0204). */
export type CoordinationPassKind = "tick" | "wakeup" | "deadline" | "after_change";
export type CoordinationPassKindSummary = {
  kind: CoordinationPassKind;
  /** Passes that ran. */
  passes: number;
  /** Passes asked for and not run, because one that began later had finished. */
  coalesced: number;
  p50_ms: number | null;
  p90_ms: number | null;
  max_ms: number | null;
  total_ms: number;
};
export type CoordinationPassSummary = {
  window_seconds: number;
  capacity: number;
  /** When the oldest pass in the window ended; null when none is retained. */
  oldest_at: number | null;
  kinds: CoordinationPassKindSummary[];
};

export async function fetchCoordinationPasses(token: string, signal: AbortSignal): Promise<CoordinationPassSummary> {
  const response = await authenticatedFetch(token, "/api/v1/runtime/coordination-passes", { signal });
  return response.json() as Promise<CoordinationPassSummary>;
}
