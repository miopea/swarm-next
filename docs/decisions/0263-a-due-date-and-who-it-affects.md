# 0263 — A due date and who a task affects are facts, proposed and confirmed

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, 2026-12-12 (UTC), who ordered the priority system
  ADR 0262 starts: "actually set a priority on things that matter and not just
  put tasks in a line".
- Amended by: ADR 0280. Merged work that waits for a task lends it its date too.
- Amended by: ADR 0283. So does finished work in Review.
- Amended by: ADR 0291. A Check whose time has come is due on the day it came
  due, in the ranking alone.
- Amends: ADR 0262, decisions 1, 3 and 4. It adds a step for due work and puts
  broken and security work in the urgent one.

## Context

ADR 0262 ranks Ready work by priority, by what waits on it and by age. Priority
is one word that somebody picked. It cannot say that a page is broken for people
now, or that a task is needed by Tuesday.

Both were on the board already, in prose. On one Hive on 2026-12-12, 9 of 84
Ready tasks in one repository named the day or the launch they were needed by,
and nothing could read it. The wrong-language page stood 78th of them while its
text said people were seeing it.

A worker often learns such a fact first. But a fact that decides the order is
worth stating wrongly, because every filer thinks their task matters.

## Decision

1. **Two facts, apart from priority.**
   - *Due date*: a day.
   - *Who it affects*: broken for people now; a security risk; needed for a
     launch; an improvement; tidying up.
2. **Anybody proposes, Queen or the operator confirms.** A worker gives
   `importance` with the task it files, or uses `swarm_propose_task_importance`
   on any open task, and always says what shows it. An outside tool can propose
   only on what it files. A proposal decides nothing until it is confirmed. A
   newer one replaces it.
3. **Three ways to confirm.** Queen takes a proposal as it stands, or sets her
   own value, with `swarm_set_task_importance`. The operator uses it, turns it
   down or sets the fields on the task. And when either of them moves a draft on,
   its proposal is confirmed, because judging the draft is the moment its facts
   are read. A worker moving its own draft confirms nothing.
4. **An unanswered proposal on work past Draft is on Queen's list**, under
   `proposed_importance`, until it is answered.
5. **The steps of the ranking**, first to last:
   1. placed by hand;
   2. urgent: urgent priority, broken for people now, or a security risk;
   3. due soon: due within 7 days, or overdue. The nearest date goes first;
   4. waited too long;
   5. high;
   6. normal;
   7. low.

   The other three impacts set no step. They say what the work is for, so that
   somebody choosing what to cut can see it.
6. **Both facts reach what the work waits on**, as priority does. A task takes
   the nearest due date, and any urgent impact, among itself and every open task
   waiting on it. Moving a date moves everything under it.
7. **Inside the other steps** a nearer due date decides between tasks that free
   the same number, before how long each has been Ready.
8. **Days are the operator's.** "Today" is read in the time zone set for Night
   Watch, or UTC when none is set.
9. **The board shows them.** The two fields are on the task. A standing proposal
   says who proposed what and why, with Use it and Turn it down. A row says the
   due date once: in its place in the queue, or among its facts.
10. **An answer is on the task's history and names what it answered.** A proposal
    is not, because a new line there would reopen a wait Queen has recorded. The
    two facts are left out of that evidence for the same reason.

## Measured

A read-only replay of the queue from ADR 0262, with due dates taken from each
task's own words:

| Task | Filed order | Dates alone | Dates, and the page marked broken |
| --- | --- | --- | --- |
| The page in the wrong language | 78 | 7 | 1 |
| Work 8 tasks wait on, due in 3 days | 27 | 1 | 2 |
| A normal task that due work waits on | 28 | 2 | 3 |

So the dates alone do not carry a broken page. Somebody has to say it is broken.

Over the last 7 days, in hours waited:

| Work | Order | Median | 90% within | Longest |
| --- | --- | --- | --- | --- |
| Due in that week | filed | 14.9 | 21.0 | 21.1 |
| Due in that week | ranked, with dates | 0.8 | 1.9 | 3.5 |
| Low | ranked, no dates | 1.2 | 17.4 | 36.9 |
| Low | ranked, with dates | 1.2 | 17.4 | 36.9 |

Only 17 tasks in those days named that date, so the dates cost low work nothing
there. A week full of due work would be different.

## Rejected

- **Reading dates out of the text.** Words such as "before Dec 15" also name what
  must wait until after it, another task's date, or the day something was found.
- **A proposal that counts until somebody objects.** Each filer would raise their
  own work, and Queen would spend her time taking it down.
- **Due work behind work that has waited too long.** Its date would pass while
  older work with no date went first.
- **A date and a time.** Nobody on the board plans by the hour, and a time brings
  the question of whose clock.

## Consequences

- Due soon goes before waited too long. If due work takes all that a repository
  can finish, other work waits for as long as that lasts. ADR 0262's bound on
  low work then holds only between those stretches.
- A wrong "broken now" puts work first. The history says who confirmed it.
- Seven days is a starting value.
- A session keeps the tool list it connected with, so a running worker can
  propose only after it reconnects.

## Not addressed here

- A warning when due work will not fit the rate a repository finishes at (added
  by ADR 0264).
- Asking why when a task is blocked on another only to order it (added by ADR
  0265).

## Tests

- `ready_rank`: broken and security work is urgent whatever its priority, due
  soon goes before high and by its date, and a date reaches what it waits on and
  moves with it.
- `task_importance` in the store: a draft moved on by Queen or the operator
  confirms and by a worker does not; a proposal is listed until answered; a
  confirmation keeps what it did not name; the operator sets, moves and clears a
  date; a closed task takes no proposal.
- `a_task_is_due_soon_by_the_operators_own_calendar`.
- `a_worker_proposes_a_due_date_and_queen_confirms_it` at the API, with who is
  refused.
- The board: each fact is sent only when it changed, a proposal is used, turned
  down and kept when saving fails, and a row says its date once.
