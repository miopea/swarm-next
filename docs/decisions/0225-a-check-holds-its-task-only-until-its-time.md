# 0225 — A check holds its task only until its time

- Status: Accepted
- Date: 2026-12-08
- Amends: ADR 0222. Queen read its source diff before the merge and named
  two edge cases.

## Context

ADR 0222 files a Check task that waits Blocked until its deployment is
recorded, and then until its time. Its rule for "the check holds the task"
was "it has no result yet", applied in three places:

- **The board's lane.** An open check made the task Scheduled before
  anything else was read. A worker who blocked a check again on someone,
  such as "Waiting on: operator", still saw it in Scheduled, so the operator
  never saw it as theirs.
- **The held flag behind the next move.** It counted an open check as held
  for ever. The blocked-work alarms already stopped holding at the check's
  due time. So the two disagreed about a due check that was still blocked.
- **The board's label** repeated the lane's rule.

## Decision

1. **A check holds its task while it has no result and its time has not
   come.** That means either its deployment is not yet recorded, or it is
   recorded and the due time is still ahead. One SQL definition decides
   this for the lane, the held flag and the alarms. The task carries the
   answer as `check.holding`, read at each fetch and never stored.
2. **The check decides the lane only while it is the task's own wait:**
   - before its deployment there is no wait;
   - after it there is the date wait the deployment wrote.

   A wait set on top of it decides instead: on the operator, Queen or a
   decision it is Blocked, and on someone off the board it is Waiting on
   others. A date set on top stays Scheduled.
3. The board's label follows the same rule. A check that no longer decides
   shows the wait that does, or the date gone by.
4. **So does the date-source exemption** (ADR 0223). While its check holds,
   a worker's date on a Check task needs no source, because the Check line
   is the source. Once its time has come, a date the worker puts on it is
   the worker's own and needs a source.

## Consequences

- A Check task its worker blocked on someone shows in the lane of whoever
  must act.
- A due check still blocked is held by nothing. Its date wait has cleared,
  so the return-at-a-date path hands it back to its worker, as it does any
  date gone by.
- Tests cover:
  - a check re-blocked on the operator, which both the lane and the board's
    chain walk read as Blocked;
  - a due check, which the held flag and the alarms both stop holding;
  - a due check its worker puts on a date without a source, which is
    refused.

  Ablating any of the three fails its test.

## Removal condition

None.
