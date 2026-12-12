# 0278 — Merged work raised to Queen is hers at once

- Status: Accepted
- Date: 2026-12-12
- Decided by: the builder, closing a gap between two accepted rules. The
  operator's standing words are "The task status needs to be honest with what
  it is."
- Amends:
  - ADR 0180, how long its row stands;
  - ADR 0246, when work in Awaiting release is Queen's.

## Context

Two rules answered whose move a release is, and they disagreed.

- ADR 0180 raises a row for Queen when merged work has waited 30 minutes with
  other work behind it, or longer than its repository usually takes. ADR 0241
  then asks every review of hers to account for that task.
- ADR 0246 makes the task hers only after a day. A hold is accepted only on
  work that names her.

Between the two, nothing she could record accounted for the task. Her run told
her to record a hold, and the hold was refused.

Measured on this Hive on 2026-12-12:

- From 14:00Z to 16:35Z she finished 92 reviews, and 85 were incomplete over
  one task.
- She recorded a correct outside condition on it six times. Each was refused.
- The operator answered "Release it" three times in those hours. The row
  raised before the first answer outlived all three. An answer starts the wait
  again (ADR 0181, ADR 0230), but it changes nothing on the task, and the row
  stood for as long as the task had not changed.

## Decision

1. **A row raised to Queen makes the task hers.** `awaiting_release_for_queen!`
   now holds for work with a standing merged-work row, as well as for the
   longest stay past a day. So her list, the board, her hold and her run's
   coverage read one answer.
2. **The operator's answer ends the row.** A row stands only if it was raised
   after the wait last began. A task parked again, and a card withdrawn or
   answered, each begin the wait anew.
3. **The next wait raises its own row.** Its key carries the time of the
   answer. Without that, the pass after an answer would find the old key and
   raise nothing. The releaser is still reminded once per stay.
4. **One definition of a standing row.** `merged_row_stands!` is read by what
   wakes her, by whose the task is, and by the pass that raises the next row.

## Alternatives not chosen

- **Accept a hold on anything that woke her, whoever it names.** Four places
  read the hold rule. Each would have needed to know what woke her, and the
  board would still have said "release" over work that is on her list.
- **Stop asking her to account for the row.** It is there because merged work
  that nobody releases was once seen by nobody.

## Consequences

- The board names Queen on such a task from the moment the row is raised,
  where it said "release" for the rest of the day.
- Her hold lasts until the task moves, the operator answers, or production
  carries the work (ADR 0266).
- Every other kind of attention in her wake already had a move that settles
  it. A test walks them all and fails on a new kind until its move is named.

## Evidence

- `merged_work_raised_to_queen_is_hers_and_her_hold_covers_it`,
  `the_operators_answer_ends_the_row_and_the_next_wait_raises_a_new_one` and
  `every_attention_her_review_counts_has_a_move_that_settles_it`. Taking out
  the owner rule, the clock or the key makes at least one fail.
- To check once live: 24 hours with no review incomplete over work in Awaiting
  release on which she was refused a hold.
