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
wrote nothing on a task's history in it. A run where she only granted a
command card, answered a worker or filed a card for the operator read as
empty. In the 24 hours to 22:08Z on 2026-12-19 she ran 439 times. 216 runs
were empty by that measure. In 106 of those she had sent a message or
answered a card. In 110, a quarter of all her runs, she did nothing. Half of
those lasted three seconds or less.

**What woke her for nothing.** Rebuilding what was new at each run from the
board's history, over the same day and the half hour after it, showed three
kinds of wake with nothing new in them:

- **An alarm about work already on her list.** Swarm raises one when
  finished work has waited fifteen minutes in Review, when a worker files a
  draft, and for other waits. The task has its own entry on her list, which
  had woken her already. 37 runs had nothing else new. She did nothing in 20
  and acted on the task in 8.
- **A handoff Swarm had typed to her.** When a worker moves work to Review
  or Blocked, Swarm types the handoff to Queen. The same move is also a new
  entry on her list, so a review run followed for what she had just read. Of
  13 such runs she did nothing in 8 and acted on the task in 1.
- **Her own move.** A draft she makes Ready for a worker that is asleep
  comes back to her list as Ready. That read as new. Of 20 such runs she
  did nothing in 6 and acted on that task in 1.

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
- After ADR 0324 took the checks off the board, she did nothing in 18 of 106
  runs, 17%. Without the runs that had only these three behind them, that is
  9 of 86, or 10%. It is an estimate from history. The check after the reload
  reads it live.
- **Not fixed.** A worker's note on work that is already on her list still
  wakes her. It may answer something she asked, and Swarm cannot tell.
- The number of runs is not a goal. It follows how much work arrives, and a
  run in which she acts is what they are for. The check counts runs in which
  she does nothing at all.

## Removal condition

None.
