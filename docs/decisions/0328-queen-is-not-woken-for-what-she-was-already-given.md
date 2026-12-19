# 0328 — Queen is not woken for what she was already given

- Status: Accepted
- Date: 2026-12-19
- Asked for by: the check on ADR 0320, which failed. A day after it reached
  this Hive, half of Queen's review runs still read as ending with nothing
  done.
- Builds on:
  - ADR 0312, under which she is woken only for something new;
  - ADR 0320, under which what she has seen stays seen.
- Leaves alone: what counts as hers to act on, the unchanged-board recheck,
  runs the operator asks for, what a run must cover, and every delivery
  other than a review run.

## Context

**The measure was too harsh.** The check counted a run as empty when Queen
wrote nothing on a task's history between its delivery and its finish. That
missed two things:

- what she does elsewhere: granting a command card, answering a worker,
  filing a card for the operator;
- what she does after the finish. She often ends a run within seconds and
  then triages the draft that woke her, in the same turn.

In the 24 hours to 22:08Z on 2026-12-19 she ran 439 times. 216 runs were
empty by that measure. Counting all she did until the next thing was typed to
her, 82 were, or 19%.

**What woke her for nothing.** Rebuilding what was new at each run from the
board's history showed three kinds of wake with nothing new in them. They
were all there was behind 63 of those runs. She did nothing in 28 of the 63,
and acted on the task in 11.

- **An alarm about work already on her list,** in 36 runs. Swarm raises one
  when finished work has waited fifteen minutes in Review, when a worker
  files a draft, and for other waits. The task has its own entry on her
  list, which had woken her already.
- **A handoff Swarm had typed to her,** in 11. When a worker moves work to
  Review or Blocked, Swarm types the handoff to Queen. The same move is also
  a new entry on her list, so a review run followed for what she had just
  read.
- **Her own move,** in 14. A draft she makes Ready for a worker that is
  asleep comes back to her list as Ready, and that read as new.

The other 2 runs had both a handoff and a move of her own. Most other wakes
earned their run: of 46 whose only news was a new draft, she acted on it in
44.

Two checks in a row had failed with nothing recorded about what woke her, so
each time it had to be worked out from history or watched live.

## Decision

Three kinds of entry stay on her list and do not wake her by themselves:

1. **An alarm about a task that has its own entry on her list.** The task's
   entry decides. An alarm about a task that is not on her list still wakes
   her.
2. **A task whose newest entry is a handoff Swarm typed to her.** It counts
   once the delivery is confirmed. Anything written on the task after the
   handoff, by anyone but her, is new.
3. **A task she moved to Ready or Awaiting release since her last look,**
   when only Swarm has written on it since. A limit that passes, or a worker
   that goes to sleep, after she has looked again is new as before.

The second and third hold only while what holds the task has not changed. A
date hold passing, or a prerequisite finishing, after the handoff or the move
writes nothing on the task but makes it hers for a new reason, so it wakes her
as ADR 0320 has it.

A run queued for an entry that stops being new before it reaches her closes
itself, as ADR 0312 already has it for an entry that left her list.

When a review run is delivered, the log names what was new to her in it.

## Consequences

- Everything she is not woken for is still on her list. She sees it in her
  next run, which is three minutes away on average, and at the recheck
  fifteen minutes after her last run at the latest.
- Finished work that has waited fifteen minutes in Review no longer gets a
  run of its own. Its first appearance still does, unless its handoff was
  typed to her.
- Without those 63 runs, that day would have had 375, with nothing done in
  54, or 14%. On the builds since ADR 0324 took the checks off the board it
  is 11 of 96, or 11%, but those were also busy hours. Both are estimates
  from history, and the first is close to the 15% bar. The check after the
  reload reads it live.
- **The old measure would still fail.** It would read about 48% of the 375
  as empty, because most of what it counts is runs she did something in. The
  next check uses the whole turn instead. The old bar of 404 runs a day would
  be met.
- **Not fixed.** A worker's note on work that is already on her list still
  wakes her. It may answer something she asked, and Swarm cannot tell.
- The number of runs is not a goal. It follows how much work arrives, and a
  run in which she acts is what they are for. The check counts runs in which
  she does nothing at all.

## Removal condition

None.
