# 0223 — A date hold cites who set it

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in an interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decision 4). In their
  words, a date is there only because a date is assigned to the task.
- Amended by: ADR 0286. A task whose own words say "do not start before" a
  date still to come cannot be started by a worker or Queen. The refusal gives
  the hold that cites those words.

## Context

"Blocked until: <time>" (ADR 0119) let any worker put its own work on a
date, and Scheduled read it as waiting. In the 30 days to 2026-12-08,
ordinary workers wrote 367 such holds across 245 tasks. Queen wrote 20.

Some were real: a launch date, an operator's pause, a vendor's patch day.
Others were not:
- One worker parked build work behind a date because it chose to do
  something else first. It took the work back only when the operator asked
  why it was waiting.
- Others held finished fixes open for a day of traffic, which reads as
  waiting when the work is done. ADR 0222 gives those a Check task instead.

Nothing told a date someone assigned from one a worker gave itself.

## Decision

1. **A worker's date hold must cite who set the date.** A Blocked note with
   a "Blocked until:" line, from a worker that is not Queen, needs one
   Source line:

   ```
   Source: decision <id>
   Source: message <id>
   Source: task text "<the task's own words naming the date>"
   ```

2. **Swarm checks the cited record before anything is written.**
   - A decision must be resolved by the operator, on this task, and neither
     superseded nor a command card Queen granted.
   - A message must be on this task, from Queen or the operator.
   - Quoted text must name a date, with at least one digit. It must appear in
     the task's title, description, operator instruction or an amendment.
     Spacing, case and quote marks are ignored.
   - An id must be whole. A prefix could match more than one record.

3. **A refusal says what to do instead.** If the work can go on, leave it
   Ready. If it is finished and only needs watching, hand it off with a Check
   line (ADR 0222). If someone did set the date, add a Source line. The
   refusal names which check failed and gives the three forms.

4. **What needs no source:**
   - Queen and the operator, who assign dates.
   - Swarm's own moves.
   - A Check task, whose Check line is its source.
   - A Recheck on someone off the board, which is a cadence, not a date hold.

5. **No new storage.** The check reads records Swarm already keeps. The
   wait format every refusal quotes, and the transition tool's description,
   teach the Source line.

## Consequences

- Scheduled holds dates someone assigned, and Check tasks.
- Swarm checks that the cited record exists and is this task's. It does not
  read whether a decision or message names the same date as the hold. A
  worker could cite a real ruling on the task for a date it never named.
  That is visible in the history, beside the record it cites.
- A ruling on another task cannot be cited. A worker whose date comes from
  one asks Queen, and her message on the task is the source.
- Holds already on the board are not touched here. The conversion pass
  (decision 10 of the spec) brings unsourced ones to Queen as one list.

## Removal condition

None. This is the rule for date holds.
