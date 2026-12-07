# 0207 — Browser timing percentiles, and samples across time away are dropped

- Status: Accepted
- Date: 2026-12-06
- Amends: ADR 0063

## Context

The dogfood panel's saved browser evidence shows each metric's sample count,
mean and maximum per build. ADR 0063 already warns that means and maxima are
not percentiles. One slow sample moves both, and nothing on the page shows
whether most samples were fast or slow.

Some slow samples are not slow work. A duration measured across a time when
the page was away measures the absence:

- the tab was hidden,
- the browser froze it,
- it sat in the back-forward cache,
- or the machine slept.

The hourly collector already skips a sample that ends while the page is
hidden, and ADR 0063 discards an in-flight terminal phase when the view loses
visibility. A sample that began, crossed hidden or sleeping time, and ended
visible still counted. So did any sample across a freeze, the back-forward
cache or a sleep.

## Decision

1. **Fixed buckets.** Each hourly timing keeps 17 counts: one for each upper
   edge (8, 15, 25, 50, 100, 150, 250, 500, 1000, 1500, 2500, 5000, 10000,
   15000, 30000 and 60000 ms), and one for anything longer. A sample goes in
   the first bucket whose edge it does not exceed. Every metric uses the same
   edges.
   - The browser owns the edges.
   - The server checks only that there are 17 counts and that they sum to the
     sample count.
   - The edges never change under captures that already hold samples. A
     different set of edges is a new field.
2. **The wire stays compatible.** The field is `buckets`. The server omits it
   when every count is zero, and reads its absence as "no histogram", not as
   "no samples". Captures kept before this change read and write as they did.
   Within one capture a timing either has a histogram or predates them, for
   good:
   - the server refuses buckets that appear, or vanish, once a timing has
     samples;
   - it also refuses any bucket that shrinks.

   There is no schema change. The largest valid capture serializes to 1,835
   bytes, inside ADR 0063's 4,096-byte cap.
3. **Time away is tracked without a timer.** A tracker on the monotonic clock
   (the clock durations are measured with) records:
   - **hidden time**, from `visibilitychange`. Every observation also reads
     visibility, so a missed event is caught by the next sample.
   - **frozen time**, from `freeze` to `resume`.
   - **back-forward cache time**, from `pagehide` to `pageshow`.
   - **sleep**, when the wall clock outruns the monotonic clock by more than
     two seconds between two observations. The tracker cannot tell where in
     that span the sleep fell, so it marks the whole span.

   The page is away while any reason holds. The tracker keeps at most 64
   closed periods, for 24 hours. Periods end in the order they are kept, so
   one dropped by the cap ended before every kept one. A sample reaching it
   also reaches those.
4. **The recorder drops a sample that overlaps time away,** or that ends
   while the page is away, before anything sees it:
   - the hourly capture,
   - the 10-second local buckets,
   - the incident windows.

   The diagnostics bundle reports how many samples were dropped this way and
   how many periods are kept.
5. **The panel shows p50 and p90** as the upper edge of the bucket the ranked
   sample fell in: "≤ 250 ms", or "> 60000 ms" for the last bucket.
   - Percentiles cover only samples with histograms. When that is not every
     sample, the line says how many it covers.
   - Means and maxima still cover every sample.
   - A build with no histograms says so instead of showing percentiles.

## What this does not do

- **Some sleeps go unseen.** A sleep is visible only where the monotonic
  clock pauses through it. On a platform whose monotonic clock keeps counting
  through sleep, a page that stays visible across a sleep is not detected.
  Its sample lands in the last bucket and in the maximum.
- **Late detection drops more than it must.** A sleep or hidden time seen
  late can drop a sample near it that was fine. The diagnostics count shows
  how many were dropped.
- **Percentiles are bucket bounds, not exact values.** They are not a release
  gate. Captures still mix devices and workloads, as ADR 0063 says.
- **Older builds cannot read the new captures.** They refuse a capture that
  holds buckets as an unknown field. After a binary-only rollback, the
  saved-evidence panel reads as unavailable until those captures age out
  (90 days), or until the Hive rolls forward. Nothing outside this
  development-only panel reads them.

## Compatibility owner

The evidence reader in the persistence boundary owns reading a timing that
has samples and no buckets. The browser's pending-capture restore owns the
same for its 24-hour queue. Remove the persistence reader's acceptance once
the 90-day retention has aged out every capture saved before this change.
Remove the restore's acceptance once the 24-hour queue has aged out. The
field stays optional either way, because an all-zero histogram is omitted.
