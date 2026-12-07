import { expect, test } from "vitest";
import { emptyTimingBuckets, quantileBound, TIMING_BUCKETS, timingBucket } from "./timingBuckets";

test("a sample goes in the first bucket whose edge it does not exceed", () => {
  // The server accepts exactly this many buckets (TIMING_BUCKETS in swarm-domain).
  expect(TIMING_BUCKETS).toBe(17);
  expect(emptyTimingBuckets()).toHaveLength(17);
  expect(timingBucket(0)).toBe(0);
  expect(timingBucket(8)).toBe(0);
  expect(timingBucket(9)).toBe(1);
  expect(timingBucket(1_000)).toBe(8);
  expect(timingBucket(60_000)).toBe(15);
  expect(timingBucket(60_001)).toBe(16);
});

test("percentiles are nearest-rank bucket upper edges, or past the last edge", () => {
  const buckets = emptyTimingBuckets();
  buckets[2] = 5;
  buckets[6] = 4;
  buckets[16] = 1;
  expect(quantileBound(buckets, 0.5)).toEqual({ atMostMs: 25 });
  expect(quantileBound(buckets, 0.9)).toEqual({ atMostMs: 250 });
  expect(quantileBound(buckets, 1)).toEqual({ overMs: 60_000 });
  expect(quantileBound(emptyTimingBuckets(), 0.5)).toBeUndefined();
  expect(quantileBound(buckets, 0)).toBeUndefined();
});
