# 0283 — Finished work counts for what it waits on

- Status: Accepted
- Date: 2026-12-12
- Decided by: the builder. Queen filed the task and left one question to it:
  whether work that holds back much finished work moves up a step. The operator
  had asked the same day, "How do we get those tickets in review moving?"
- Amends:
  - ADR 0262, decisions 2 and 4: which tasks lend their standing, and which
    waiting raises a task;
  - ADR 0263, decision 6: whose due date and impact reach what they wait on.
- Relates to: ADR 0280, which did the same for merged work in a held release.

## Context

A finished task often cannot close until another task is done, such as a fix
whose text somebody else must write to production. It stands in Review with a
link to that task.

The ranking left Review out. It counted what was Ready, Active or Blocked, so
the needed task was ranked as if the finished work were not there.

Measured on one Hive on 2026-12-12:

- Of 30 tasks in Review, 27 had an unfinished prerequisite. 25 of them waited
  only on four Ready tasks of one repository.
- One of the four had 19 finished and 9 blocked tasks waiting on it. Its reason
  said that 10 tasks did. It stood 20th in its queue and had not started in 15
  hours.
- Queen put all four first by hand, and wrote why: the ranking does not count
  the ones in Review.

Counting them is not enough. That task already led its step, "normal", and what
a task frees only orders work inside a step.

## Decision

1. **Work in Review counts like any other open work.** It lends its priority, its
   due date and whom it affects to the task it waits on, through any number of
   links. It gets no place of its own, because nothing is left to do on it.
2. **The reason says how much of it is finished**: "29 tasks wait on it, 19 of
   them finished", or "2 finished tasks wait on it".
3. **What finished work has waited on a task raises it, as its own wait does.**
   Two days of waiting is one step (ADR 0262). The wait of everything finished
   behind the task is added up. 15 finished tasks are one step in a little over 3
   hours. One finished task takes two days.
4. **The longer of the two waits counts, never their sum.** They pass together.
   Added, every task with one finished task behind it would climb twice as fast
   as the rest.
5. **The step stays below urgent, placed and due-soon work**, like every step
   that waiting gives.
6. **A finished task waits from the later of two moments**: when it was handed
   in, and when its first link to unfinished work was made. Before that, nothing
   was waiting for the needed task. A link to a task that was abandoned or
   removed counts for nothing, so a replacement starts from its own link.
7. **Finished work is not due.** The warning about due work that will not fit
   (ADR 0264) reads the date on what the finished task waits for, not on the
   finished task.

Merged work in a held release keeps what ADR 0280 gave it. It lends its standing
and is counted, and its wait raises nothing: it would wait for the next release
with or without the needed task.

## Measured

The task above, replayed hour by hour from the stored history, read-only. The
place is among the work of its repository that could start:

| UTC | Before | Review counts | With the wait | Urgent or due soon, ahead of it |
| --- | --- | --- | --- | --- |
| 04:45 | 20 | 15 | 15 | 6 |
| 09:00 | 22 | 16 | 9 | 8 |
| 14:00 | 25 | 18 | 11 | 10 |
| 16:10 | 32 | 22 | 12 | 11 |

From 09:00 it is the first task after the urgent and due ones. No rule that
stays behind those could have started it earlier. The due dates are the ones
known now, and some were confirmed during that day.

How often it happens, over 30 days: 81 tasks stood Ready with finished work
behind them. 78 had one finished task, and the others had 2, 3 and 19.

Over the last 7 days, four repositories and about 1,560 starts, hours waited by
90% of the work:

| Priority | Before | Decided here | Finished work lends one step more |
| --- | --- | --- | --- |
| High | 2.2 | 2.3 | 3.0 |
| Normal | 8.6 | 9.3 | 10.3 |
| Low | 24.6 | 24.8 | 24.8 |

## Rejected

- **No step, and a person places it.** That is what happened. Queen found it
  after 15 hours, and only because somebody asked about Review.
- **One step at a fixed number of finished tasks.** Any number from 4 to 19 gives
  the same answer over 30 days, because one task decides it. The number would be
  fitted to that task.
- **Finished work lends one step above its own priority.** Most tasks this
  reaches have one small finished task behind them. They would go before high
  work, which then waits longer (the table).
- **Ranking what closes the most first, whatever its step.** Normal work that
  frees many small tasks would pass urgent work.

## Consequences

- A task with many finished tasks behind it can reach the step above high in
  under a day. Inside that step the longest Ready goes first, so it passes no
  task that waited there before it.
- A finished task with no link still counts for nothing. Only the link says what
  it waits for.
- No schema change.

## Tests

- `finished_work_counts_for_what_it_waits_on`: the count and its words, directly
  and through another finished task.
- `finished_work_that_waits_raises_what_it_waits_on`: many at once, one alone,
  and that it passes neither urgent nor due-soon work.
- `its_own_wait_and_the_finished_works_are_not_added` and
  `a_held_release_lends_its_standing_and_not_its_wait`.
- `finished_work_lends_its_date_to_what_it_waits_for_and_is_not_due_itself`.
- `finished_and_stopped_work_count_for_the_write_they_wait_on` and
  `work_that_waited_on_an_abandoned_task_starts_waiting_anew`: from the store,
  with a Review waiter, a Blocked waiter and an abandoned prerequisite.
- **Not proven:** no hand-over on a live Hive has been decided by it yet.
