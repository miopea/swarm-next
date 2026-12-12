# 0273 — A queue a live worker can take stays its while no other may wake

- Status: Accepted
- Date: 2026-12-12
- Decided by: Queen, who routed this work on the operator's standing aim: "we
  are still seeing friction at the transition points for tasks, so we need to
  make sure that works more smoothly". It changes whose list a task is on.
  It wakes nobody, and it changes neither of the operator's limits.
- Amends: ADR 0244 (when a shared queue is Queen's) and ADR 0250 (what a held
  spare worker means for its queue).

## Context

The first task of a shared queue becomes Queen's once that queue has waited two
hours while one of its repository's workers sleeps, so that she decides who
wakes (ADR 0244). Since ADR 0250 Swarm refuses to wake a spare worker while an
order from the operator says no spare workers, or while the plan's weekly usage
is past its limit.

Put together, the task was on her list and the one thing she was asked to do was
refused. She could only write down why the worker stays asleep. She wrote it
again for each task that reached the front, and again when that task changed.

Measured on one Hive, over 36 hours ending 2026-12-12:

- 253 of her 689 holds, on 69 tasks, only said that a worker is kept asleep. 219
  of them cited an order.
- Her move of a task to Ready was answered "You need not assign it". Seven
  seconds later her finish was refused as incomplete over that same task. Of 147
  tasks answered that way, 52 were named at a later finish.

## Decision

1. **Only a worker she may wake makes a queue hers.** A sleeping spare worker
   whose wake Swarm would refuse no longer counts as the sleeping worker of ADR
   0244. The queue stays with its live worker, however long it is. It is hers
   again as soon as the wake is allowed: the order ends or is lifted, or usage
   falls under the limit.

2. **With nobody live, nothing changes.** Every waiting task of that repository
   is hers, because she may always wake its main worker. A sleeping main worker
   still counts too, whoever else is live.

3. **One rule decides both.** Whether a wake is refused is `spare_wake` in
   `swarm-domain`, and it needs the plan's usage, which only the API holds. Each
   supervisor pass records the workers it holds in `held_spare_workers` (schema
   263), right after the look that brings the newest usage. Whose a queue is
   reads that list. A lifted order therefore counts from the next pass, not from
   the same second. The list is written only when it changes, and a pass that
   cannot read the rule leaves it as it was.

4. **The answer and the finish read the same thing.** Making a task Ready, and
   assigning one that Swarm then shares, rank the Ready work first and read the
   task's own next move. When that is Queen's, the answer says so, and why,
   instead of "You need not assign it".

## Alternatives considered

- **Read only the order, which is in the database.** Rejected: the same noise
  would return for the days at the end of each week in which usage is past its
  limit, and two rules would decide one question.
- **Store the usage reading instead of the rule's answer.** Rejected: SQL would
  then repeat the rule, with its trust in a reading's age, beside the domain.
- **Keep the task on her list and accept one hold for the whole order.**
  Rejected: it still asks her for something she may not do.

## Consequences

- A queue past its limit was also a hint that its live worker had stopped. That
  hint is gone while the other workers may not wake. It did not work when it was
  needed: one worker stood at a prompt for over five hours while holds were
  recorded on its queue. ADR 0272 names such a worker instead, with the number
  of tasks behind it.
- A queue that only grows while the operator's order is in force is not on
  Queen's list. It shows on the board, and work that is due and will not fit
  still reaches the operator (ADR 0264).
- Before the first supervisor pass after the update the list is empty, so a
  queue may read as hers for a few seconds.
