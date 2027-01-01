# 0359 — A task that only waits to see something closes into a check

- Status: Accepted
- Date: 2026-12-31
- Asked for by: the operator, who asked for the waiting tasks to be freed up
  and cleared. Their rule of December 19 stands: a follow-up check is not a
  task.
- Amends: ADR 0324, which made a check only from a handoff's Check line, and
  ADR 0257, whose lines say why Queen closes work that is not done.

## Context

A check is written by the worker that hands the work in. Often the question
comes later: the work has closed, and somebody still has to see the first real
payment, or the first photo with a description. The finished task takes no new
handoff, and a Blocked task cannot move to Review. So each of these became a
task of its own, blocked behind an event nobody on the board controls. Queen
counted 13 on one Hive.

## Decision

1. **Queen closes such a task into a check.** She moves it to Abandoned, and
   its note carries the check:

   ```text
   Kept as check on: <full id of the finished task>
   Check: <what to read>
   Due: <UTC time, or "at once">
   Pass when: <the bar>
   Stays with <worker's name>: <optional: what only they have>
   ```

2. **The check is kept with the finished task and has a date.** Nothing is left
   to deploy, so it counts from no deployment, and one recorded late does not
   move it. From its date on it is a check like any other: a free worker of the
   finished task's repository reads it, and only a fail makes a task.
3. **Both tasks say where it went.** The finished task names the task it was,
   and the closed task names the check.
4. **It is refused where something would be lost:** when the task has commits
   or a deployment, when somebody has it in hand, when a card on it waits for
   an answer, when an open task waits for it, when the named task is not
   completed, and when that task already keeps a check that reads the same
   thing. Nothing is written when it is refused.
5. **The date is thirty days ahead at most,** as a wait's is. An event that has
   not come by then is put back with "later", as often as it takes.

## What it was weighed against

- **A tool of its own.** It would do the same two writes, and a running Queen
  could not call it until she restarts. The refusal she gets for a closing
  without a reason names this line, so a running one learns it there.
- **Letting Blocked work move to Review with a Check line.** The check would
  stay with the waiting task, which is the task to be rid of.
- **Closing them without being asked.** Whether a task only waits to see
  something, or also has something to do, is a judgment about its words.

## Limits

- Swarm cannot tell whether the event has happened. It gives the check out on
  its date, and the worker answers "later" when there is nothing to read yet.
- The workers of the finished task's repository read it, not those of the
  waiting task's. Where only one worker can, its name is on the check.

No schema change, and no change to the worker engine build.

## Verification

Tests in the store for the path from closing to a pass, the date, the named
worker and each refusal; and one through the agent tools, from the closing to
`swarm_list_checks`.

## Removal condition

Remove it if no check is kept this way for 90 days.
