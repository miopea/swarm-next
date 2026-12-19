# 0321 — Started work goes back to shared work without waiting for a free sibling

- Status: Superseded by ADR 0325
- Date: 2026-12-19
- Asked for by: Swarm's own records, read while watching a shared
  repository's workers. Queen routed the draft to be built.
- Amends: ADR 0315 (started work waiting behind a busy worker goes to a free
  one), Decision 1.
- Relates to: ADR 0198 (shared work is handed to a resting worker), ADR 0265
  (a worker's own Ready work and shared work are ranked together).

## Context

ADR 0315 returns started work to its repository's shared work after it has
waited 15 minutes behind its busy holder, once git shows its recorded commits
pushed. It also required another worker of the repository to be resting and
free at that moment.

Two passes decide what a free worker does next, and they run at different
speeds. The hand-over pass runs as soon as a worker comes to rest, and gives
it shared work within seconds (ADR 0198). The hand-on reads git once a minute.
Where shared work is queued, a free worker stays free only until the
hand-over reaches it, so the hand-on's tick rarely landed in that window.

Measured over seven days, by rebuilding the board at each hand-out:

- 1,196 shared hand-outs went to a resting worker.
- 49 of them went out while started work the hand-on would have moved had
  waited 15 minutes or more behind a busy sibling. That is 16 distinct tasks,
  and the median wait at those moments was 160 minutes.
- In the day since ADR 0315 went live, 9 such hand-outs covered 3 tasks. The
  hand-on moved 1 of them, when its tick happened to fall in a free window.

In the case that showed it, a free worker took fresh shared work 21 seconds
after it came to rest. Meanwhile started work that had been eligible for 67
minutes went on waiting for its busy holder.

## Decision

1. **Started work goes back to shared work without waiting for a free
   sibling.** Every other condition of ADR 0315 stays: Ready for 15 minutes
   since its last move, its holder Active on another task, nothing bound to
   the holder, a commit recorded, and every recorded commit pushed.

2. **Then the ranking decides who takes it.** As shared work it is ranked
   with the rest of the repository's shared work. Whoever comes to rest first
   is offered the best-placed task ahead of their own Ready work (ADR 0265),
   and its holder is one of them.

## Consequences

- A free sibling takes the started work before fresh shared work placed
  behind it, the moment it comes to rest.
- Its holder loses nothing. Had the task stayed its own, the ranking would
  already have weighed it against shared work when the holder came to rest
  (ADR 0265). As shared work, the holder is offered it on the same terms, and
  is briefed on it as its own work with nothing to fetch.
- If the holder and a sibling come to rest in the same pass, the sibling may
  take it, as with any shared task. That needs both to be free at once, which
  is rare where shared work is queued.
- The minute pass reads git for every task that waits, not only when a
  sibling rests: a few at a time, still at most ten a pass and five seconds a
  git call. The hand-over pass reads no git.
- A shared started task shows on the board as shared from its return, and
  its history gets one more line when someone takes it.
- No schema change. No change to the worker engine build.

## What it was weighed against

- **Running the hand-on inside the hand-over pass.** That puts git in the
  delivery pass, which holds the delivery lock and runs every 5 to 30
  seconds. A git call can take up to five seconds.
- **Caching git's answer for the hand-over pass to read.** The minute pass
  would record which waiting tasks are pushed, and the hand-over would move
  one in the same transaction that hands work out. It keeps the free-sibling
  rule, but needs a cache, a freshness window and a new argument to the
  hand-over. Moving the work early gives the same outcome without any of
  them.
- **Running the hand-on every few seconds.** That narrows the race but does
  not remove it, and reads git a dozen times as often.

## Removal condition

None.

## Check

Over one day of a development Hive: shared hand-outs made to a resting worker
while eligible started work waited behind a busy sibling in the same
repository, against 9 in the day before.
