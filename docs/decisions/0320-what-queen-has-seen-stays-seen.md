# 0320 — What Queen has seen stays seen

- Status: Accepted
- Date: 2026-12-18
- Asked for by: the check on ADR 0312, which failed. A day after it went to
  this Hive, Queen still closed most of her runs with nothing done, and two
  of Swarm's compactions had no recorded result. The operator chose
  "Only at the recheck" for stale-work records on 2026-12-18.
- Builds on:
  - ADR 0312, under which she is woken only for something new;
  - the end-of-run compaction, and its recorded result.
- Leaves alone: what counts as hers to act on, the unchanged-board recheck,
  runs the operator asks for, and when a compaction is sent.

## Context

In the 24 hours after ADR 0312 reached this Hive, Queen ran 639 times. 287
of those runs held no move, message or decision of hers. Swarm sent
`/compact` 61 times, and two results were never recorded.

Watching what woke her for an hour found eleven runs with nothing done, and
three kinds of noise behind them:

- **Work came back as she had seen it.** ADR 0312 stopped counting work as
  seen once it left her list, so its return woke her. Work leaves and
  returns with nothing about it changed: one Awaiting release task left her
  list and came back four times in that hour, and woke her each time for a
  run with nothing done. Four of the eleven came from this.
- **One hash covered every prerequisite on the board.** It moved whenever
  any upstream task changed state or owner, anywhere. It was the only
  trigger for one run with nothing done, and one of the triggers for two
  more.
- **A count above the one she saw woke her.** Within the caps, every piece
  of work already has its own entry, so a higher count only meant work
  coming back.

The two lost results had two causes:

- **Her next review ended first.** Only the latest run's compaction was
  looked for. One compaction took 67 seconds, and a review delivered and
  finished in that time, so its result was never read.
- **Claude's own compaction came first.** Claude compacts by itself near its
  limit. Once, it did so 32 seconds after Swarm's `/compact` arrived, and
  that took Swarm's place. Only Swarm's own marker was accepted, so none
  came.

## Decision

What she has seen stays seen:

- Each look adds the board she was given to what she had already seen. One
  version of each entry is kept, the newest, up to 1,024 entries.
- Nothing is dropped when work leaves her list.
- A task's entry carries its state, its latest activity, its date hold, and
  how many of its prerequisites have finished. So work that comes back
  because its hold passed or a prerequisite finished is new; work that comes
  back unchanged is not.
- The board-wide prerequisite hash is gone.
- A count above the one she saw counts only when her board is too large to
  list whole.
- A new stale-work record, a worker resting half an hour on work it owns,
  does not wake her by itself. Swarm nudges that worker at five minutes. The
  record stays on her list and in what she has seen.

The unchanged-board recheck still shows her anything still on her list
every fifteen minutes, stale-work records included.

A compaction's result is kept whichever run is latest:

- The newest compaction still without a result is looked for first, then
  the latest run's.
- The first compaction after Swarm's send counts, whether Swarm's or
  Claude's own.

## Consequences

- Work that flickers off and back onto her list no longer wakes her. If it
  is still there, the recheck shows it within fifteen minutes.
- A prerequisite changing elsewhere on the board no longer wakes her.
- Every compaction Swarm sends gets a recorded result, unless Claude never
  writes one.
- Of the eleven runs watched, five were woken by a new stale-work record,
  four of them with nothing else new. She acted on none of them. When asked,
  the operator chose that she sees these at the recheck.
- **This may still not bring her runs with nothing done under 15%.** The
  Awaiting release task above sat in a workspace past its release date. It
  no longer wakes her by flickering, but the recheck still shows it every
  fifteen minutes while it waits, and she did nothing about it in those
  runs.

## Removal condition

None.
