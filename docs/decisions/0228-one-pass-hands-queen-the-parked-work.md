# 0228 — One pass hands Queen the work parked before the waits were told apart

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in an interview on 2026-12-08. The spec records
  it as decision 10 (`docs/specs/blocked-scheduled-and-checks.md`). On
  2026-12-08 the operator then chose two of the offered options:
  - "Each waits on Queen", for how Queen gets the date holds;
  - "Add them to Queen's list", for umbrellas already blocked behind their
    pieces.

## Context

ADRs 0219 to 0227 changed what each wait means from now on. The work already
parked kept its old meaning:

- **Unsourced date holds.** A worker's date hold now has to say who set the
  date (ADR 0223), but holds set before that say nothing. Some are measurement
  windows on work already released, which now belong to a Check task
  (ADR 0222). Others are dates nobody assigned.
- **Umbrellas.** A task blocked behind tasks its own worker split its work
  into can now close with a Split line (ADR 0227). One that is already blocked
  cannot reach Review, because Active needs its prerequisites met.

A copy of the live board on 2026-12-08 held 20 worker date holds with no
source, 10 of them on work with commits. It held 7 tasks blocked only on
tasks their own worker filed after them; 2 of those were also unsourced date
holds.

Neither kind can be converted from the data alone. Only a worker can write a
Check's Pass when, and nothing in a prerequisite link says whether the later
task is a piece of the earlier one or a step before it.

## Decision

1. **One pass, once, in the schema step that records it** (schema 251,
   `parked_work_conversions`). It cannot run twice or half, and it converts at
   most 512 tasks.
2. **An unsourced date hold waits on Queen.** It is a blocked task:
   - with a date wait still ahead, or a date and no wait;
   - whose block was a worker's other than Queen;
   - whose block note fails ADR 0223's own check;
   - with no Check holding it.

   Its wait becomes a wait on Queen, and its date is cleared. The wait's
   Needs line names the date and asks Queen to say who set it, or that nobody
   did. Either way her answer sends it back to its worker, who blocks it
   again citing her or goes on. A task with commits is also told its worker
   may hand it off with a Check line instead.
3. **An umbrella candidate waits on Queen.** It is a blocked task whose
   every open prerequisite was filed after it by its own assigned worker. Its
   wait must be on tasks, on a date, or none.
   - The Needs line names those tasks.
   - If its work was split into them, Queen removes the links and moves it
     to Ready, and its worker hands it off with a Split line.
   - If they are steps before it, she says so, and it keeps waiting on them.
     A wait on her comes back only once its prerequisites are complete.
4. **One wait per task.** A task that is both is asked both in one wait.
5. **Each converted task records what it was:** its wait kind, its date and
   its block entry. Each also gets a history line saying why it moved.

Queen's queue is the one list: every converted task is in Blocked, owed by
Queen, from the moment the reload applies the step.

## Consequences

- Scheduled holds only dates someone assigned, and Check tasks. Waiting on
  others holds only parties off the board. The rest wait on Queen, in Blocked.
- Queen gets about 25 waits at once on this Hive. That is the operator's
  choice: the counts are right the day it ships.
- A worker's own hold from before ADR 0223 that did cite a source in its note
  passes ADR 0223's check and stays where it is.
- A pass that met more than 512 such tasks would leave the rest as they were.
  No live board is near it.

## Removal condition

None: the pass is a schema step and has already run once on every database
past it.
