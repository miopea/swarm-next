/** Why a page was away. Several can hold at once; it is back when none do. */
export type AwayReason = "hidden" | "frozen" | "cached";

const MAX_PERIODS = 64;
const RETAIN_MS = 24 * 60 * 60_000;
// The wall clock outrunning the monotonic clock by more than this between two
// observations means the machine slept, or its clock was stepped forward.
const SLEEP_JUMP_MS = 2_000;

/**
 * Time the page was hidden, frozen, held in the back-forward cache or asleep,
 * on the monotonic clock durations are measured with (ADR 0207). A duration
 * spanning that time measures the absence, not the work, so it is dropped.
 *
 * It owns no timer. Page events open and close periods, and every observation
 * also reads visibility and compares the two clocks, so a missed event or a
 * sleep is caught at the next sample at the latest. A sleep is only seen when
 * the monotonic clock pauses through it; where it keeps counting, a page that
 * stays visible across a sleep is not detected.
 */
export class TimeAway {
  #periods: { start: number; end: number }[] = [];
  #reasons = new Set<AwayReason>();
  #since: number | undefined;
  #last: { mono: number; wall: number } | undefined;

  constructor(
    private readonly mono: () => number = () => performance.now(),
    private readonly wall: () => number = Date.now,
    private readonly hidden: () => boolean = pageHidden,
  ) {}

  leave(reason: AwayReason): void {
    this.#leave(reason, this.#observe());
  }

  back(reason: AwayReason): void {
    this.#back(reason, this.#observe());
  }

  /** Re-reads visibility and the clocks, for a page event that carries no reason. */
  sync(): void {
    this.#observe();
  }

  /**
   * Whether a sample that ends now and lasted durationMs overlaps time away.
   * Periods end in the order they are kept, so one let go by the cap ended
   * before every kept one, and a sample reaching it also reaches those.
   */
  overlaps(durationMs: number): boolean {
    const end = this.#observe();
    const start = end - durationMs;
    // Away now means the sample ended in away time, however late it was seen.
    return this.#since !== undefined
      || durationMs > RETAIN_MS
      || this.#periods.some((period) => period.start < end && period.end > start);
  }

  /** Closed periods kept, at most 64. */
  get retained(): number { return this.#periods.length; }

  #observe(): number {
    const mono = this.mono();
    const wall = this.wall();
    const last = this.#last;
    if (last && mono >= last.mono && (wall - last.wall) - (mono - last.mono) > SLEEP_JUMP_MS) {
      // The sleep is an instant somewhere between the two observations.
      this.#remember(last.mono, mono);
    }
    this.#last = { mono, wall };
    if (this.hidden()) this.#leave("hidden", mono);
    else this.#back("hidden", mono);
    this.#prune(mono);
    return mono;
  }

  #leave(reason: AwayReason, at: number): void {
    this.#reasons.add(reason);
    this.#since ??= at;
  }

  #back(reason: AwayReason, at: number): void {
    this.#reasons.delete(reason);
    if (this.#reasons.size || this.#since === undefined) return;
    this.#remember(this.#since, at);
    this.#since = undefined;
  }

  #remember(start: number, end: number): void {
    this.#periods.push({ start, end });
    if (this.#periods.length > MAX_PERIODS) this.#periods = this.#periods.slice(-MAX_PERIODS);
  }

  #prune(now: number): void {
    this.#periods = this.#periods.filter((period) => period.end >= now - RETAIN_MS);
  }
}

function pageHidden(): boolean {
  try { return typeof document !== "undefined" && document.visibilityState === "hidden"; } catch { return false; }
}
