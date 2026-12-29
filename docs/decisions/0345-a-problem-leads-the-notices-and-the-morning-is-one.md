# 0345 — A problem leads the notices, and the morning is one notice

- Status: Accepted
- Date: 2026-12-28
- Decided by: the operator, who said they were not sure what notices are for,
  and then took both changes offered: put "Not undone" notices first, marked as
  problems, until the problem is fixed; and make the two morning notices one
  short one that is marked read when the next arrives.
- Amends: ADR 0209, ADR 0256, ADR 0259, ADR 0274.
- Amended by: ADR 0346. Each notice is one line until opened.

## Context

On that day the page held 69 notices, 14 of them unread over five days. Twenty-eight
were the two daily ones. The latest was 15,143 bytes long, most of it one section
listing every change Queen made on a named worker's word. Three notices that
something had broken and was not put back sat among them, looking the same.

## Decision

1. **A failed undo leads the page while it is open**, ahead of anything newer,
   and says "Problem, not fixed yet". Reading it does not move it.
2. **It is over** when a later "Undone:" arrives on its task, or when its task
   is closed or removed after the report. It then takes its place by date and
   says "Problem, now over".
3. **One reported on a task that had already closed ends when it is read.**
   Nothing later on that task would end it. This has happened: 2026-12-22, five
   minutes after the task completed.
4. **The morning is one notice**: what waited on the operator, then what Queen
   did. Each list holds ten items and counts the rest.
5. **What Queen did on a named worker's word is counted.** Only what she doubted
   or held is spelled out. Each task's history still has all of it.
6. **A new morning notice marks the earlier ones read.** A morning with nothing
   to say posts nothing and marks nothing.

## Consequences

- A closed task is taken as the end of its problem. Swarm does not check that
  the fault itself is gone.
- Notices still raise no notification and add nothing to Needs you. What needs
  the operator is still the card Queen files (ADR 0259).
- No schema change: whether a problem is open is read from `queen_undos` and the
  task's history. Both daily kinds are recorded for each morning, so a rollback
  to an older release does not post the morning again.
