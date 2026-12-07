import { authenticatedFetch } from "./request";

export type QueenRunOutcome = "completed" | "needs_operator" | "no_action" | "incomplete";
export type QueenRunEvidence = {
  run_id: string;
  finished_on_build: string | null;
  trigger: "manual" | "actionable_work";
  requested_at: number | null;
  delivered_at: number | null;
  finished_at: number;
  attempts: number;
  initial_actionable_count: number;
  requested_outcome: QueenRunOutcome;
  accepted_outcome: QueenRunOutcome;
  // The /compact Swarm sent after the run. Absent when none was sent, and on
  // an older API; the last three stay null until Claude's own account is seen.
  compaction?: QueenCompaction;
};
export type QueenCompaction = {
  sent_at: number;
  before_tokens: number;
  compacted_at: number | null;
  after_tokens: number | null;
  duration_ms: number | null;
};
export type QueenRunHistory = {
  retention_days: number;
  max_retained: number;
  retained_count: number;
  records: QueenRunEvidence[];
  // Absent on an older API during an App/API update, never interpreted as zero.
  review_returns?: {
    retained_count: number;
    max_retained: number;
    retention_days: number;
    records: { request_id: string; returned_on_build: string | null; returned_at: number; answered_at: number | null }[];
  };
};

export async function fetchQueenRunHistory(token: string, signal: AbortSignal): Promise<QueenRunHistory> {
  const response = await authenticatedFetch(token, "/api/v1/runtime/queen-history?limit=100", { signal });
  return response.json() as Promise<QueenRunHistory>;
}
