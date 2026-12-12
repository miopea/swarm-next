# 0264 — When more work is due than a repository finishes, Swarm asks what gives way

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, 2026-12-12 (UTC), who ordered the priority system
  ADR 0262 starts and, in its brief, this warning: tell Queen, tell the operator
  which tasks and by how much, and let them choose.
- Builds on: ADR 0262 (the ranking), ADR 0263 (due dates), ADR 0205 (a card
  Swarm files itself).

## Context

The ranking puts due work first. It cannot make more of it fit. If 30 tasks are
due on Friday and a repository finishes 5 a day, the order decides only which of
them are late, and nobody learns that until Friday.

Swarm holds both numbers: what is due, and what each repository hands in.

The second one is easy to misread. Where the queue runs dry, a day's count says
how much was asked of the repository, not how much it can do. On one Hive, over
7 days, 8 of 30 repositories had work waiting from the start to the end of every
day. In 20 it ran out every day, and a warning made from those counts would be
about nothing.

## Decision

1. **A repository's rate** is the number of tasks it handed in per day, over the
   last 7 whole days. A task is handed in when it first reaches Review or goes
   past it. A day counts only when Ready work waited there at its start and at
   its end. A repository with no such day has shown no limit, and gets no
   warning.
2. **A Check does not count.** Swarm files it, and it waits by design.
3. **Due work** is every Ready, Active or Blocked task with a confirmed due date,
   its own or that of work waiting on it. A Draft is not agreed work yet.
4. **The comparison.** For each due date: how many tasks are due by then, against
   how many fit at that rate before that day ends. Overdue work has until the
   end of today, and keeps its own date, so midnight does not make it new.
   The date with the most tasks over is the one named, the earliest of two
   alike. The tasks named are the last ones in the order due work is done in. The
   card names 12 and counts the rest; Queen has them all.
5. **Queen sees it at once**, under `due_work_over` in her list. She corrects what
   is wrong: a date nobody set, a link that is not needed, work already done.
6. **The operator gets one card** when a repository has been short for an hour.
   Queen has that hour first, and a run that confirms ten dates does not raise a
   card halfway. A repository has one such card at a time.
7. **What the card offers:**
   - take the date off the tasks that come last;
   - wake another worker, only while one of that repository's sleeps. It is
     Queen who wakes it, inside the operator's limits for spare workers;
   - keep every date.

   A new date is an answer in their own words. Queen carries the answer out.
8. **Swarm takes the card down** when the work due by its date fits again, and
   nobody else can. It stays while its date is short, also when another date
   becomes the worse one.
9. **An answer holds** for the whole repository for a day. After that, the same
   date is asked about again only when more tasks are over than its card said.
10. **It changes nothing itself.** It starts no worker and moves no date.
11. **Days are the operator's**, as in ADR 0263. A day that has ended is counted
    once and stored, because reading every task's history takes too long to do on
    each pass.

## Measured

With this code, on a copy of one Hive's database, over the 7 days before
2026-12-12:

| Repository | Tasks handed in, day by day | Days that count | A day |
| --- | --- | --- | --- |
| A | 40, 78, 38, 56, 78, 44, 87 | 7 | 60 |
| B | 13, 12, 19, 42, 51, 72, 60 | 7 | 38 |
| C | 20, 40, 31, 20, 25, 21, 10 | 7 | 24 |
| 5 more | | 7 | 0 to 8 |
| D, and 1 more like it | 15, 19, 3, 13, 9, 8, 8 | 1 | one day's count |
| 20 others | | 0 | no limit seen |

About 14 open tasks named a date, most of them 3 days away. Repository A alone
finishes many times that in 3 days, so nothing would have been said. That is the
intended answer today. With every open task of repository A given that day's date
on the copy, 79 were due, 54 fitted, and the card named the 25 that come last.

The first pass of a day took 0.18 seconds, on 91,000 history entries. Every pass
after it took 6 milliseconds.

## Rejected

- **A forecast of each task.** Tasks differ in size, and nothing records the size.
  A count per day is rough. It is also the only number that exists, and the card
  says what it was read from.
- **Counting every day.** It reads a quiet week as a slow repository.
- **Asking the operator at once.** Most shortages should be a wrong date or a
  link that Queen can correct.
- **Starting a worker.** Whether another one may run is the operator's, by ADR
  0250's limits and their orders.
- **Putting the card on a task.** A task with a pending card cannot start, and the
  task it hung on would be one of the late ones.

## Consequences

- The rate moves from day to day: repository A's highest day was more than twice
  its lowest. A repository close to its limit can be short in the morning and fit
  by noon. The hour's wait and the card that takes itself down are for that.
- A repository with one day that counts is judged on that day. The card says how
  many days there were.
- Urgent work with no date takes the same capacity and is not counted, so the
  real shortage can be larger.
- A repository that gets its first worker has no rate until a day after that has
  ended.

## Not addressed here

- Asking why when a task is blocked on another only to order it (added by ADR
  0265).
- Showing each repository's rate on the board.

## Tests

- `due_fit` in the domain: due work includes what it waits on, in the order it is
  done; the last tasks are the ones named; the date with the most over is named,
  and overdue work has until tonight; no counted day means no warning.
- `due_fit` in the store: Queen at once and the operator after an hour, with one
  card; a wake offered only while a worker sleeps; the card goes when the work
  fits and stays while another date is worse; a shortage keeps its date once that
  has passed; an answer holds for a day and then until more is over; only Swarm
  takes the card down; only days that work waited through count, and a Check does
  not.
- `a_day_starts_at_midnight_on_the_operators_clock`, through both clock changes.
- `due_work_that_will_not_fit_says_where_and_by_how_much` for Queen's row.
