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
were all there was behind 61 of those runs. She did nothing in 28 of the 61,
and acted on the task in 9.

- **An alarm that work still waits,** in 34 runs. Swarm raises one when
  finished work has waited fifteen minutes in Review, and when a worker files
  a draft. The task has its own entry on her list, which had woken her
  already.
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

**Two attempts at a rule failed.** The first versions worked out at each look
whether she already had a task, from the handoff's record and the task's
history. An independent check of each found work that had turned hers for a
new reason and no longer woke her: a prerequisite that finished, a command
card, a worker that went to sleep. A list of exceptions would have gone on
growing.

## Decision

1. **What she is given is marked as seen when she is given it.** It joins
   what she has seen, as a review run does, at two moments:
   - when the handoff a worker's move to Review or Blocked queued is
     confirmed as typed to her;
   - when her own call to move a task has ended, with the task routed.

   What is marked is the task's entry as it stands on her list then. Work
   that something still holds is not on her list, so nothing is marked, and
   it wakes her when that clears. Anything anybody else writes on the task
   afterwards changes the entry, and is new.
2. **Three alarms do not wake her by themselves while their task is on her
   list:** finished work that has waited in Review, with its evidence or
   without, and a draft a worker filed. They say only that the task is still
   where it was, and its own entry decides. Every other alarm says something
   happened, such as a worker that exited, and wakes her as before. Two runs
   that day had only an alarm about blocked work nobody attended to, and she
   acted on both.
3. **A command card she grants has an entry of its own.** Filing a card
   writes nothing on its task. Until now only the task's entry stood for it,
   so a card on a task she had already seen did not wake her, although ADR
   0158 says it does. In the day after ADR 0320, 85 of the 236 cards she
   granted were on a task an earlier card had shown her as it still stood.
   They waited 52 seconds at the median, against 27 for the others that came
   with a new entry.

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
- Something written on a task between a worker's handoff and its typing is
  counted as given with it. She reads the task to review it.
- Held work can be on her list for a card of its own. A handoff typed then
  marks it, so an outside or date wait passing on it waits for her next run.
- Without those 61 runs, that day would have had about 378, with nothing
  done in 54, or 14%. That is close to the 15% bar. Cards would have added up
  to about 40 runs, each with a card to grant. All of it is estimated from
  history. The check after the reload reads it live.
- **The old measure would still fail.** It would read about 48% of the 378
  as empty, because most of what it counts is runs she did something in. The
  next check uses the whole turn instead.
- **Not fixed.** A worker's note on work that is already on her list still
  wakes her. It may answer something she asked, and Swarm cannot tell.
- The number of runs is not a goal. It follows how much work arrives, and a
  run in which she acts is what they are for. The check counts runs in which
  she does nothing at all.

## Removal condition

None.
