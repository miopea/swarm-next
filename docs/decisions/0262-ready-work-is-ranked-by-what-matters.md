# 0262 — Ready work is ranked by what matters

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, 2026-12-12 (UTC). Their words: "actually set a
  priority on things that matter and not just put tasks in a line. It needs a
  system".
- Amends: ADR 0198, decision 10 (tasks went in board order), and ADR 0244,
  decision 1 (which task heads a queue).
- Amended by: ADR 0280. A task that a release waits for is ranked by all the
  merged work that release carries.
- Amended by: ADR 0283. Work in Review counts for what it waits on, and what it
  has waited raises that task.
- Amended by: ADR 0263, which adds a step for work due soon and puts broken and
  security work in the urgent one, and ADR 0270, which keeps a placing until its
  work is handed in, blocked or closed.
- Amended by: ADR 0291. A Check whose time has come is due that day.

## Context

Ready work was handed out in board order, which is the order it was filed in
unless somebody moved it. Its priority travelled with the brief and decided
nothing. An important task filed last came last.

Measured on one Hive on 2026-12-12:

- One repository had 84 Ready tasks. Work for a page that members were seeing
  in the wrong language stood 78th. Work that 8 other tasks waited on stood
  27th.
- Queen had moved tasks to the front by hand at least 134 times in 30 days, 10
  of them that day.
- She also had tasks marked Blocked only to keep them out of the way, so the
  board said they waited on something they did not.
- Two definitions of the first task existed. Work was handed out by position.
  ADR 0244 read the head of a queue as the task Ready longest.

A plain sort by priority was rejected earlier, and rightly: while high work
keeps arriving, normal work would wait without limit.

## Decision

1. **One ranking.** `rank_ready_work` in `swarm-domain` orders every Ready task
   that can start. A task with an unfinished prerequisite or an open decision has
   no place until that clears. The steps, first to last:
   1. placed first by the operator, then by Queen, the latest placing first;
   2. urgent;
   3. waited too long;
   4. high;
   5. normal;
   6. low.
2. **What waits on a task counts for it.** A task takes the best placing and the
   highest priority among itself and every open task waiting on it, through any
   number of links. A low task that holds up urgent work is urgent. A Draft lends
   nothing, because nobody has agreed to it yet.
3. **Inside a step,** the task that frees the most open tasks goes first, then
   the one Ready longest. Work that has waited too long goes oldest first
   whatever it frees, or newer work that frees more could pass it for good.
4. **Waiting counts.** Each 2 days in Ready raises a task one step. The step
   above high is "waited too long", so a low task gets there after 6 days. Only
   urgent and placed work can pass it then. Urgent and placed work is not raised.
5. **The place is stored once.** `ready_places` holds each task's place and the
   reason in words. Whoever hands work out ranks first, in the same transaction.
   The shared hand-over, the routing of Ready work, the briefings, Queen's list,
   the head of a queue and the board all read that one answer.
6. **The board says it.** A Ready task's row reads, for example, "2nd in its
   queue · high priority, 3 tasks wait on it". One that cannot start says so.
7. **Placing by hand is for what the facts cannot say.** The operator puts a
   Ready task first or drops it among the first ten places of its queue. Queen
   puts one first with `swarm_promote_task`, and must say why. Both are on the
   task's history. A placing ends when the task starts, and the operator can give
   the place back to the ranking.
8. **Queen corrects a wrong priority** with `swarm_set_task_importance` and what
   shows it, on the task's history. She had no way to, because a priority decided
   nothing. The operator still changes it on the task.
9. **A queue past its limit** (ADR 0244) is still two hours with a sleeping
   worker. The task on Queen's list is now the first in the ranking, and the two
   hours count from the longest wait in that queue. Otherwise an urgent task
   filed a minute ago would hide a queue that has waited all day.

## Measured

Both are replays over one Hive's stored history, read-only.

The queue above, old place to new:

| Task | Old | New |
| --- | --- | --- |
| Work 8 tasks wait on | 27 | 1 |
| The page in the wrong language | 78 | 2 |
| A normal task that others wait on | 28 | 3 |

The last 7 days, 951 tasks that became Ready and 774 picked up, in hours waited:

| Priority | Order | Median | 90% within | Longest |
| --- | --- | --- | --- | --- |
| High | filed | 1.3 | 17.1 | 21.1 |
| High | ranked | 0.1 | 1.9 | 4.7 |
| Normal | filed | 0.2 | 15.1 | 25.5 |
| Normal | ranked | 0.3 | 6.2 | 25.5 |
| Low | filed | 0.3 | 16.8 | 20.7 |
| Low | ranked | 1.2 | 17.4 | 36.9 |

Low work pays for it, and its wait stays bounded.

## Rejected

- **Sorting by priority alone.** It starves normal work.
- **A score that adds priority, age and links.** Nobody could say why one task is
  before another, and the reason has to fit on a row.
- **Ranking in each query.** The rule follows links through any number of tasks,
  and three queries already disagreed about a simpler one.
- **Letting a drop reach any depth.** A drop places every task above it too.
  Dropped at 40, it would hold urgent work filed tomorrow behind 39 others.
- **Raising urgent work with age.** Everything would end up urgent.

## Consequences

- A place can be one delivery pass old on the board. The hand-over never uses an
  old one.
- A place moves as other work comes and goes. It is not evidence about the task,
  so it does not reopen a wait Queen has already recorded.
- The order of work that is not Ready is still its position, which the operator
  can still change. It decides nothing about who gets what.
- Two days and ten places are starting values.
- A ranking does not shrink a queue. When more due work is filed than a
  repository finishes, somebody has to cut, move or add, and Swarm does not say
  so yet.

## Not addressed here

Each comes as its own change:

- a due date and who is affected, as fields Queen confirms, each with its own
  step in the ranking (added by ADR 0263);
- a warning when due work will not fit the rate a repository finishes at (added
  by ADR 0264);
- asking why when a task is blocked on another only to order it (added by ADR
  0265).

## Tests

- `ready_rank`: the steps, links through a chain, what frees most, age, placings
  and their order, work that cannot start, and a steady arrival of high work that
  a low task still gets past within 8 days.
- `ready_order`: the stored order and its reason, every reader agreeing on the
  head, a link that lifts until its task closes, a placing that ends at the
  start, a board move that stays where it was dropped, the ten-place limit, and a
  moving place that leaves Queen's recorded wait alone.
- `the_operator_places_ready_work_and_takes_the_placing_back`,
  `promoting_a_draft_is_refused_and_a_promotion_states_what_the_task_is` and
  `queen_corrects_a_priority_and_the_task_moves` at the API.
- The board: Ready rows in ranked order, moves only within a queue, and the row's
  words.
