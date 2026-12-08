# 0234 — A review queued for Queen goes before her compaction

- Status: Accepted
- Date: 2026-12-08
- Decided by: no product choice. ADR 0208 already sends `/compact` only when
  no run is in flight. This adds a run that is waiting to be delivered, so a
  review that was due first goes first.
- Amends: ADR 0208, decision 2. A run that is queued also holds the
  compaction, as well as one that is being delivered or is running.

## Context

A check on Queen's automation measured the 24 hours after the release that
made her runs end promptly. Three review deliveries waited more than five
minutes, at 311, 323 and 328 seconds. Each waited behind a write her terminal
never drew.

Each wait had the same order of events:

1. Her run finished, and the next review was queued while she wrote her last
   reply. One log read "Queen automation is waiting for a fresh resting
   prompt reason=ProviderBusy" at 14:38:04Z.
2. When her prompt came to rest, the compaction step went first, because it
   runs before ordinary deliveries in each supervisor pass. `/compact` was
   written at 14:38:23Z.
3. Claude compacted, which took about a minute. Then for one to four more
   minutes it read no input, while its screen still showed an empty resting
   prompt. At 14:39:32Z the terminal host logged that the terminal was not
   reading its input, for the 21,761-byte review.
4. ADR 0212 kept that write and held every later delivery until the terminal
   drew again. It did at about 14:43Z, and the review was sent at 14:43:15Z.

The hold on compaction counted a run that was being delivered or running. It
did not count a run that was queued. Over those 24 hours, all 73 compactions
were sent while a review was waiting.

How long Claude reads nothing after a compaction was measured on the 36
compactions whose next write froze. From the end Claude records to the
terminal drawing again took 63 to 241 seconds, with a median of 143. Her only
hook at that moment is Swarm's own `SessionStart`, which has a three-second
deadline. So the pause is inside Claude, and Swarm cannot shorten it.

## Decision

1. **A queued review holds the compaction.** `/compact` is not sent while
   Queen's automation holds a review that has been requested and not yet
   delivered. That review goes first. The compaction waits for the end of a
   run that leaves nothing queued, under ADR 0208's other conditions. If the
   queue cannot be read, the compaction waits too.
2. **Nothing else changes.** The threshold, the once-per-run rule, the
   run-end window and ADR 0212's guard stay as they are.

## Rejected

- **Holding deliveries for a fixed time after each compaction.** The pause
  ran from about one minute to four. A fixed hold would either be too short or
  idle Queen for most of the range, and correctness would rest on a delay.
- **Finding a sign that Claude reads input again.** Its screen does not
  change when the pause ends, and neither does its conversation file. Without
  writing to it, Swarm can see nothing to tell a frozen prompt from a resting
  one.

## Consequences

- A review that is waiting when her prompt rests is delivered at once, not
  after a compaction and its pause.
- Compaction moves to the end of a run with nothing queued. On the measured
  day there were 462 such moments, and 129 of them lasted two minutes or
  more. Her context may pass 300k by a run or two before one comes.
- A review queued after `/compact` has been sent still waits for the
  compaction and its pause, about one to five minutes. Its Check measures
  how often that happens.

## Not proven

- Covered by tests: a store read that is true only while a review is queued,
  and a compaction pass that waits for the queued review and compacts at its
  end. Not yet observed on a Hive.
- Why Claude reads nothing for minutes after a compaction.
