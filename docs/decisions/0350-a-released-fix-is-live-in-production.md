# 0350 — A released fix is live once production runs it

- Status: Accepted
- Date: 2026-12-29
- Asked for by: the operator, on ticket IS-11153: "until we're deployed nothing
  is done."
- Amends: ADR 0347 (a ticket is done when its fix is live).

## Context

ADR 0347 held a ticket until the tasks carrying its fix closed. A pushed release
tag closes a task, and on IS-11153 that was seven minutes before production ran
the fix. Swarm drafted the "it is fixed" reply in between.

Measured over three weeks: of tasks with a release and a production record, 95%
reached production within 21 minutes of the release. About 100 released Platform
tasks never got a production record of their own, but every one was followed by a
later production deployment of the same project, at most 187 minutes after.

## Decision

1. **On a project that goes from release to production, a released fix is not
   live until production is recorded:** on the task itself, or on any task of the
   same project deployed at or after the release, since that carries it.
2. **A project counts as one if a task of it had both records in the last 30
   days.** Any other project's release is its last step, as Swarm's own is.
3. **The second reply is written after that moment,** so a draft made between the
   release and production does not count as the answer.

## Consequences

- A production swap that waits for approval holds the ticket for as long.
- The card lists such a fix as "released, not in production yet".
- A ticket whose own task carried the fix is still offered at its release. None
  of the 16 tickets of the last 40 days shipped that way.
- No schema change.
