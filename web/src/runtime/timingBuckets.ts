/**
 * Upper edges, in milliseconds, of the fixed hourly timing buckets (ADR 0207).
 * A sample goes in the first bucket whose edge it does not exceed; one more
 * bucket holds every longer sample. The server checks only the bucket count
 * (TIMING_BUCKETS in swarm-domain), so these edges must not change under
 * captures that already hold samples: a new set of edges needs a new field.
 */
export const TIMING_BUCKET_EDGES_MS = [
  8, 15, 25, 50, 100, 150, 250, 500, 1_000, 1_500, 2_500, 5_000, 10_000, 15_000, 30_000, 60_000,
] as const;
export const TIMING_BUCKETS = TIMING_BUCKET_EDGES_MS.length + 1;

export function emptyTimingBuckets(): number[] {
  return new Array<number>(TIMING_BUCKETS).fill(0);
}

export function timingBucket(durationMs: number): number {
  const index = TIMING_BUCKET_EDGES_MS.findIndex((edge) => durationMs <= edge);
  return index === -1 ? TIMING_BUCKET_EDGES_MS.length : index;
}

/** Where the sample at quantile q falls: at most an edge, or past the last one. */
export type QuantileBound = { atMostMs: number } | { overMs: number };

/** Nearest-rank quantile over bucket counts; undefined when there are no samples. */
export function quantileBound(buckets: readonly number[], q: number): QuantileBound | undefined {
  const total = buckets.reduce((sum, samples) => sum + samples, 0);
  if (!total || !(q > 0 && q <= 1)) return undefined;
  const rank = Math.ceil(q * total);
  let seen = 0;
  for (let index = 0; index < buckets.length; index++) {
    seen += buckets[index];
    if (seen < rank) continue;
    const edge = TIMING_BUCKET_EDGES_MS[index];
    return edge === undefined ? { overMs: TIMING_BUCKET_EDGES_MS[TIMING_BUCKET_EDGES_MS.length - 1] } : { atMostMs: edge };
  }
  return undefined;
}
