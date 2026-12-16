# 0300 — An idle releaser's wait is Queen's after four hours

- Status: Accepted
- Date: 2026-12-16
- Decided by: the operator, 2026-12-16 (UTC). Asked why merged work sat in
  Awaiting release, they chose "Build it" for this: put Awaiting release work
  on Queen's list after a few hours, not a day, when its worker is resting with
  nothing Active.
- Amends: ADR 0246, point 1: the limit a workspace's longest stay waits
  before it is Queen's.

## Context

ADR 0246 makes a workspace's longest Awaiting release stay Queen's once it
has waited a day. Before that, the task names "the release", and nobody is
told anything. A worker releases on Queen's instruction, and nothing wakes
her to give one.

On 2026-12-15 four public-website tasks rode one planned staging and
production release. What that release waited for, a production swap, passed
its live checks at 21:42Z. At 00:20Z on 2026-12-16 the four had waited up to
three hours. Their worker had rested with no Active task since 00:01Z, and
nothing would have reached Queen for about another 21 hours.

Measured on this Hive's database, read-only, on 2026-12-16, over the 1,418
stays that ended in the 30 days before it:

- half ended within 2.5 hours;
- 59% ended within 4 hours, 66% within 6, and 91% within 24.

A release is usually quick or late. The late ones wait the whole day before
anyone is asked.

## Decision

1. **When whoever releases it has no Active task, the longest stay in a
   workspace is Queen's after four hours.** A releaser with an Active task
   keeps the day.
   - Whoever releases it is read as Swarm's reminder reads them (ADR 0180,
     ADR 0252): the worker Queen named as she parked it, else its assignee,
     and a spare worker's main worker in its place.
   - A task that nobody releases has nobody working towards its release, so
     it counts as idle.
   - Whether a session is resting is not stored. Nothing Active is the
     board's own word for a worker that is free to release.
2. **Nothing else about the rule changes.**
   - The clock still starts at the park, or at the operator's later answer
     to a card on the task.
   - A card that waits on the operator holds the stay.
   - So does a release that waits for a task Queen named (ADR 0280), or a
     date (ADR 0293).
   - A hold Queen records covers the stay, as it does under ADR 0246.
   - The head is still read past held stays, one task per workspace.
3. **Four hours is measured, not chosen.** By then most releases have
   happened, so a stay still waiting is in the slow half. A releaser working
   on nothing is not about to ship it.

Her move is the one ADR 0246 gives her. She tells the releaser to ship it,
files the card a production step needs, or records what the release waits
for.

## Consequences

- Merged work whose worker is idle reaches Queen 20 hours sooner.
- Queen is asked more often. The 30 days above, replayed hour by hour with
  every hold ignored, give 149 workspace heads past four hours while their
  releaser had nothing Active: about 5 a day. The one-day rule gave 45, or
  1.5 a day. Holds, linked waits and operator cards bring the real number
  lower. Each case is one where merged work has waited four hours and nobody
  was working on it.
- A release held on purpose, such as one waiting for the operator to call
  it, now reaches her after four hours, not a day. She records the hold once
  for that stay, as before.
- When the releaser takes up other work, the stay goes back to its day.
  Queen's settled hold still covers it if she recorded one.
- ADR 0180's merged-work row and its reminder are unchanged.

## Evidence

- `an_idle_releasers_wait_is_queens_after_four_hours` (store):
  - one minute under four hours, the stay names the release;
  - one minute past, it is Queen's, in her wake count and in its next move;
  - once its releaser has an Active task, it names the release again until
    the day passes;
  - a releaser Queen named is read in place of a busy assignee, and that
    releaser's own Active task keeps the day;
  - a release that waits for a task she named is not hers.
- `the_longest_release_wait_past_a_day_is_queens_without_git` (store) now
  gives its releaser an Active task, so it still proves the day.
- Ablations. Each one failed the new test:
  - the four hours set back to a day ("nothing Active");
  - the releaser always read as idle ("its releaser is busy");
  - the named releaser ignored for the assignee ("Lark, not Fern");
  - the brackets round the new condition removed ("under four hours").
- The store crate's tests: 1,549 passed.
