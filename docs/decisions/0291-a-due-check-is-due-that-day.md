# 0291 — A Check whose time has come is due that day

- Status: Accepted
- Date: 2026-12-13
- Decided by: Swarm Next, as a fix reviewed by Queen. The operator made no
  ruling on this rule. On 2026-12-13 they had three due Checks put first by
  hand, and this rule is our fix for that. It applies the ranking the operator
  ordered in ADR 0262, by what matters and not by the line work was filed in.
- Amends: ADR 0262 and ADR 0263, where the ranking reads a due date.

## Context

A Check task (ADR 0261) proves work that has reached people. It comes Ready
when its After time from the deployment has passed. Until it runs, nobody has
shown the fix works.

The ranking had no notion of a Check. A due Check carried its own priority,
usually normal, with no due date, no impact and nothing waiting on it. So it
ranked behind every normal task that had been Ready longer, and behind low
work that waiting had raised to normal.

Measured on one Hive over the 7 days to 2026-12-13, counting only the time
each due Check spent Ready:

- One repository had 53 due Checks. Their median wait was 6 minutes. Three
  waited 18 to 20 hours, and those three were the only ones over 8 hours. Two
  of them proved security fixes that were already live.
- Those three stood 28th to 30th in that repository's Ready line. Its workers
  were busy all day and never reached them.
- They moved only when Queen put them first by hand, on the operator's word.
  Then they were taken within minutes.

Nothing but the order held them. The other Checks went quickly because their
queues were short when they came due, not because anything ranked them.

## Decision

1. **A Check whose time has come is due on the day it came due**, on the
   operator's clock, as a task's due date is (ADR 0263). It counts as due only
   while its Check has no result and its due time has passed. A Check task
   moved to Ready before then is ordinary work.
2. **It ranks in the step for work due soon.** That puts it ahead of high,
   normal and low work and of work that has waited too long, and behind placed
   and urgent work. Inside the step the nearest date goes first, so a Check
   due since yesterday goes ahead of one due today, and a task overdue since
   an earlier day goes ahead of both.
3. **Its reason says it is a Check**: "a Check due today", or "a Check due
   since Dec 12". A due date of the task's own that is sooner speaks instead.
4. **A Check lends its date like any due date.** A task that a due Check
   waits on goes as work due that day, as ADR 0263 has it for any due work
   behind a task.
5. **The date is the ranking's alone.** It is not written to the task's due
   date, so the row shows no due date beside the reason. The warning that due
   work will not fit (ADR 0264) does not count Checks. A Check is a short
   read, and counting it would make the warning about work nobody plans.

## Consequences

- A due Check no longer waits for a busy queue to drain, and nobody has to
  place it first by hand.
- Checks come due unevenly: 49 on this Hive on one day, 35 the next. On such
  a day they all go ahead of ordinary work. Each is usually minutes of work,
  so that holds ordinary work back by minutes.
- Placed and urgent work still goes first. Anyone who wants ordinary work
  ahead of a Check can still place it.
- No schema, protocol or tool-surface change.

## Not addressed here

- A due Check that is Blocked, waiting on something else such as an
  operator's look, has no place of its own. Only a task it is linked to wait
  on goes sooner, by decision 4.
