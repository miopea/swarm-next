import { authenticatedFetch } from "./request";

/** One workspace's spend over the window, and over the window before it. */
export type WorkspaceUsage = {
  workspace: string;
  /**
   * Every worker configured against this workspace.
   *
   * PLURAL BECAUSE IT GENUINELY CAN BE. A provider transcript directory is
   * derived from the workspace PATH, so two workers in one repository land in
   * the same files and cannot be told apart. Naming one of them here would be
   * a precision the numbers do not have.
   */
  workers: string[];
  input_tokens: number;
  cache_write_tokens: number;
  cache_read_tokens: number;
  output_tokens: number;
  messages: number;
  /** Billing-weighted, in input-token equivalents. Never a price. */
  weighted: number;
  weighted_previous: number;
};

export type DayUsage = {
  day: string;
  input_tokens: number;
  cache_write_tokens: number;
  cache_read_tokens: number;
  output_tokens: number;
  weighted: number;
};

export type UsageReport = {
  days: number;
  /**
   * When the last pass over the transcripts finished, or null if none has.
   *
   * The panel prints this rather than implying the figures are live: the first
   * pass on a busy Hive reads gigabytes and takes minutes, and a number with no
   * stated age is the kind that gets trusted for longer than it deserves.
   */
  last_scan_at: number | null;
  scanning: boolean;
  by_workspace: WorkspaceUsage[];
  by_day: DayUsage[];
  total_weighted: number;
  total_weighted_previous: number;
};

/**
 * Reads what each workspace has spent with its provider.
 *
 * Returns immediately with whatever the last pass stored; asking is also what
 * schedules the next pass, so the panel never waits on one.
 */
export async function fetchUsage(
  operatorToken: string,
  days: number,
  signal?: AbortSignal,
): Promise<UsageReport> {
  const response = await authenticatedFetch(operatorToken, `/api/v1/usage?days=${days}`, { signal });
  return normalizeUsage(await response.json(), days);
}

/**
 * ⚠️ THE PANEL MUST NOT TRUST THE SHAPE IT IS HANDED.
 *
 * Found by a test that stubs the network generically: a body without
 * `by_day` reached the component, `.reduce` was called on undefined, and the
 * WHOLE settings surface went blank -- not just this card. That is not a
 * test-only case. An API one reload behind, a proxy error page, a truncated
 * response: each produces a body that parses as JSON and is missing fields, and
 * a usage panel is not worth taking the rest of Settings down for.
 *
 * Missing lists become empty ones, which the panel already renders as "nothing
 * recorded". Wrong is better said than crashed.
 */
export function normalizeUsage(body: unknown, days: number): UsageReport {
  const source = (body ?? {}) as Partial<UsageReport>;
  return {
    days: typeof source.days === "number" ? source.days : days,
    last_scan_at: typeof source.last_scan_at === "number" ? source.last_scan_at : null,
    scanning: source.scanning === true,
    by_workspace: Array.isArray(source.by_workspace) ? source.by_workspace : [],
    by_day: Array.isArray(source.by_day) ? source.by_day : [],
    total_weighted: typeof source.total_weighted === "number" ? source.total_weighted : 0,
    total_weighted_previous:
      typeof source.total_weighted_previous === "number" ? source.total_weighted_previous : 0,
  };
}

/** One limit window of the plan (ADR 0238). */
export type PlanUsageWindow = {
  /** Whole percent used, 0 to 100, rounded down. */
  used_percent: number;
  /** When the window resets, Unix seconds. */
  resets_at: number;
};

/**
 * The newest reading of the plan's usage any worker's status line gave.
 *
 * A window is absent on a plan that does not have it (an Ultra plan has no
 * five-hour window) and once it has reset.
 */
export type PlanReading = {
  /** When the status line ran, Unix seconds. */
  read_at: number;
  five_hour?: PlanUsageWindow;
  seven_day?: PlanUsageWindow;
  /** The signed-in account's email address when it ran. */
  account?: string;
  /** That account's plan, as Claude names it. */
  plan?: string;
};

/** Reads the plan's usage for the header, or null when no worker has read it. */
export async function fetchPlanUsage(operatorToken: string, signal?: AbortSignal): Promise<PlanReading | null> {
  const response = await authenticatedFetch(operatorToken, "/api/v1/usage/plan", { signal });
  return normalizePlanUsage(await response.json());
}

/**
 * Held to the shape the header can draw, for the reason `normalizeUsage`
 * gives: a body from an API one reload behind, or an error page, must not take
 * the sidebar down. A window that does not read is left out, and a reading
 * with no window left is no reading.
 */
export function normalizePlanUsage(body: unknown): PlanReading | null {
  const reading = (body as { reading?: unknown } | null)?.reading as Record<string, unknown> | null | undefined;
  if (!reading || typeof reading !== "object" || !Number.isFinite(reading.read_at)) return null;
  const window = (value: unknown): PlanUsageWindow | undefined => {
    const candidate = value as Partial<PlanUsageWindow> | null | undefined;
    return candidate && Number.isFinite(candidate.used_percent) && Number.isFinite(candidate.resets_at)
      ? { used_percent: Math.min(100, Math.max(0, Math.floor(candidate.used_percent as number))), resets_at: candidate.resets_at as number }
      : undefined;
  };
  const text = (value: unknown) => (typeof value === "string" && value.trim() ? value.trim() : undefined);
  const normalized: PlanReading = { read_at: reading.read_at as number };
  const fiveHour = window(reading.five_hour);
  const sevenDay = window(reading.seven_day);
  if (fiveHour) normalized.five_hour = fiveHour;
  if (sevenDay) normalized.seven_day = sevenDay;
  if (!fiveHour && !sevenDay) return null;
  const account = text(reading.account);
  const plan = text(reading.plan);
  if (account) normalized.account = account;
  if (plan) normalized.plan = plan;
  return normalized;
}
