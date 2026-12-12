# 0265 — A block on a task says what it needs, and order is not a block

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, 2026-12-12 (UTC), in the words behind the priority
  system ADR 0262 starts: "unless a task truly blocked by another task it
  shouldn't be set to blocked, it should be set to ready so it is just in a pool
  of tasks that can be picked up".
- Amends: ADR 0198, decision 9 (who can be handed shared work), and ADR 0200 (how
  work is kept in order).
- Amended by: ADR 0270. Active work that only makes way goes back to Ready, so
  decision 3 and the first point under "Not addressed here" no longer hold.
- Builds on: ADR 0240 (Blocked is a wait on another task), ADR 0262 (the
  ranking), ADR 0263 (due dates).

## Context

Blocked is also used as a place in the queue. The other task matters more, so
this one is blocked behind it. The board then shows work that could start as work
that cannot, and nobody who is free is handed it.

Swarm taught this. The tool Queen routes with said: "To keep work in order, block
the later task". The refusal a shared task gives said the same.

Workers also had a reason of their own. A worker was handed shared work only when
it held no Ready task. So one Ready task of its own, however small, kept the
whole repository's queue away from it. On one Hive, a worker was told to park its
other Ready work so that the first task in the ranking could reach it, and it
did. With the ranking live, two repositories still had a worker whose own next
task was placed below the shared head: 30th against 1st, and 74th against 19th.
Each would have done its own first.

The link itself said nothing about why. When a worker blocked on a task, the
board's reason was one fixed sentence.

## Decision

1. **A block on a task says what it needs from that task**, on a line of the note:
   `Needs from it: <what that task makes that this one cannot go on without>`. It
   becomes the link's reason, so the board shows it. A block without the line is
   refused with the format. A link the task already has keeps the reason it has.
2. **Order is not a need.** When the line says only which of the two goes first,
   the block is refused, and the refusal names the moves that do order work:
   leave it Ready, propose when the other one is due or who it affects, or have
   Queen put it first. Queen's own tool for links refuses such a reason too.
3. **Active work is the exception.** It has no move back to Ready, so a block is
   still the only way it can step aside. It says so on the same line, and is not
   refused.
4. **The operator's own links are not checked.** Their word on the board stands.
5. **Better-placed shared work goes before a worker's own.** A resting worker is
   handed a shared task when that task is placed before the best Ready work the
   worker holds. The ranking decides, as it does everywhere else.
6. **It goes to the worker with the least to do next.** When several could take
   the task, it goes to the one whose own next task is placed lowest, and one with
   none comes first. Otherwise a worker with work of its own would take the only
   shared task while another one sat idle.
7. **A briefed worker is left alone.** A task still reads Ready between its
   briefing and its start. A worker briefed in the last 30 minutes is handed
   nothing else, so it is never given two tasks at once.
8. **Ready work that cannot start keeps nothing away.** It has no place in the
   ranking.

## How order is recognised

By 24 phrases, such as "goes first", "taken after" and "one at a time". They are
phrases because the bare words also name things: an order for a magazine, a queue
of messages, the first page.

They were tried on one Hive's own records before they were chosen:

| Read | Count | Refused |
| --- | --- | --- |
| Reasons written for links, 30 days | 172 | 0 |
| Notes of blocks that made a link, 14 days | 219 | 9 |

Six of the nine were about order alone. All six were on Draft or Ready work. The
other three used a phrase in passing, in a part of the note the rule does not
read. So the phrases catch the plain cases. The question itself does most of the
work: a block that needs nothing has no honest answer to give.

## Rejected

- **Letting a model judge the reason.** It would make a move wait on a call that
  can fail, for a rule a writer can meet by naming one thing.
- **A field on the tool for the need.** A session keeps the tools it connected
  with, so running workers could not have used it. A line in the note works for
  every session, and the refusal teaches it.
- **Reusing the `Needs:` line.** That line says what a person must do, and a note
  can carry both.
- **Returning a worker's own Ready work to the shared pool.** Work it has started
  has a branch and context in its own folder (ADR 0198).

## Consequences

- A worker's own lower-placed work waits while better shared work keeps coming.
  The limit is the ranking's: after 6 days only urgent, due or placed work can
  still pass it.
- Started work can wait behind work nobody has started, when that matters more.
- A worker writing the old kind of block is refused once, and told the line.
- A refusal can be wrong when a real need is worded as order. Naming the thing
  that is needed is the way through.

## Not addressed here

- **Active work has no honest way to step aside.** In 10 days, 49 of 1,486 blocks
  of Active work read as setting it aside, about half of them behind a date or an
  outside wait. A worker that tries to move its Active task to Ready is told that
  Ready means unstarted, so opening that move is a decision of its own.
- Links made before this change keep the reason they have.

## Tests

- `prerequisite_need` in the domain: the line is read and is not the `Needs:` of a
  wait on a person; order is refused with the moves that do it, except on Active
  work; a need that mentions an order or a queue is still a need.
- `a_worker_blocking_ready_work_on_a_task_says_what_it_needs_from_it`: a refused
  block moves nothing and leaves no link; an accepted one keeps the need.
- `active_work_may_step_aside_for_a_task_that_goes_first`, and
  `queen_cannot_link_waiting_work_only_to_order_it`, which also takes a link away
  in words of order.
- `a_block_on_a_task_is_refused_until_it_says_what_it_needs`, through the tool.
- `better_placed_shared_work_goes_before_a_resting_workers_own`, with one
  briefing; `a_worker_with_nothing_of_its_own_takes_shared_work_before_one_that_has`;
  `a_worker_briefed_on_its_own_work_is_not_handed_a_second_task`;
  `own_work_that_cannot_start_does_not_keep_shared_work_away`.
