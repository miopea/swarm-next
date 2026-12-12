# 0267 — A checked hold counts at once, in every run

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, 2026-09-18, in an interview
  (`docs/09-open-questions.md`, "External-wait presentation between Queen
  reviews"): show a checked external wait as a hold, with explicit "Last
  checked" wording, instead of re-raising it to Queen every run. This ADR
  carries that ruling to the two places that never got it.
- Amends:
  - ADR 0082, which asked for a fresh check of every external condition in
    every run, and kept an external wait Queen's between runs;
  - ADR 0241, which left `fresh_external_check_required` and the web app's
    Review queue as they were.
- Keeps: ADR 0102 (the bound of six), ADR 0154 (a hold does not park Review).

## Context

When Queen checks a task that waits on something outside, she records a hold:
what it waits for, what she read and where. The hold carries a fingerprint of
everything Swarm knows about the task. While the fingerprint matches, her run's
coverage accepts the hold in any later run. Her instructions say the same.

She still recorded most holds about six times. Measured on one Hive, external
holds by day, and how many repeated the one before with nothing new written on
the task:

| Day | Recorded | Repeats |
| --- | --- | --- |
| 2026-12-05 | 283 | 259 |
| 2026-12-07 | 327 | 326 |
| 2026-12-11 | 439 | 371 |
| 2026-12-12, to 07:30Z | 49 | 36 |

The first guess was that the fingerprint moves between her passes. Mostly it
does not: of 482 repeats since 2026-12-10 12:00Z, 428 carried the same
fingerprint as the one before.

**The cause is the old rule, left in two places.** "An external condition needs
a fresh check in each run" was ADR 0082's. The operator replaced it on
2026-09-18, and coverage and Queen's texts followed. These did not:

1. The status Swarm gives a saved hold. An external hold counted only in the run
   that recorded it. Her review focus reads this status, so it offered every
   checked wait again in every run, until the bound of six retired it.
2. The Queues page, which reads the same status. Between runs it filed the task
   under "Waiting on Queen" as "needs to recheck".

So six was never how many passes a hold needs. It was how long the list took to
give up.

**The other 54 repeats did have a new fingerprint.** In 34 something had been
written on the task or sent about it. In 20 nothing had, and the fingerprint held
two things that are not about the task:

- its place on the board. Promoting a task renumbered the others until ADR 0262,
  and dragging one on the board still does. On 2026-12-12 the operator's own
  deferral of two tasks nobody had touched was recorded again nine times in 46
  minutes, each time after a promotion;
- outside Blocked, the assigned worker's terminal session.

The promotions explain ten of the 20. The other ten are not explained.

## Decision

1. **A hold counts from its first record, in every run and between runs, until
   something on its task changes.** Which run recorded it does not matter. Both
   kinds, a checked outside wait and an operator's deferral, follow this rule.
2. **Her review focus leaves out a hold that counts**, as coverage does.
3. **The Queues page shows it as a hold**, under what it waits for, with "Last
   checked by Queen" and when. "Queen needs to recheck" is left for a task in a
   state the hold does not cover.
4. **The fingerprint leaves out the task's board position always, and the
   worker's session outside Active and Review.** Neither is evidence about a
   wait. Active and Review work keeps its session.
5. **A hold from before its task last moved takes no place in the bounded list
   of 64** that her focus reads. It covers nothing, and it could push out one
   that does.

## What still brings a task back to her

Anything that changes what the hold was about: the task's state, owner, text,
priority or facts, a prerequisite, a decision, a message and its delivery, or a
note someone else writes. A recheck date brings a named wait back on its time,
as before (ADR 0119).

**No clock brings back a hold that has no recheck date.** It did not before
either: once past the bound it was never offered again, and 21 of the 25 live
holds were past it on the day this was written. The difference is that this now
starts at the first check, not the sixth. A daily recheck was considered and
left out: it would repeat the pattern this removes, and correctness here cannot
rest on a repeated timer.

## Consequences

- Installing this changes every fingerprint once. Holds already recorded, except
  those the bound has settled, are checked one more time.
- The bound of six stays. It now covers only a fingerprint that moves with
  nobody writing on the task.
- No tool, text, schema or protocol change.

## Verification

- `a_checked_wait_leaves_the_review_focus_at_once_until_someone_writes`: one
  recorded hold, then a new run that does not offer it; a note by someone else
  brings it back.
- `a_hold_covers_every_run_until_its_evidence_changes`: both kinds, in a run and
  between runs, in Blocked, Ready and Awaiting release.
- `review_snapshot_carries_a_check_into_the_next_run_until_evidence_changes`:
  the same through the database. It asserted the old rule before.
- `a_hold_outlives_other_tasks_moving_but_not_a_change_to_its_own`: reordering
  the board and replacing the worker's session keep the hold; a note ends it.
- `a_hold_its_task_has_moved_past_takes_no_place_in_the_list`.
- Not yet observed on a live run: that no task is recorded more than once
  without a change. A Check task reads that after this reaches a Hive.
