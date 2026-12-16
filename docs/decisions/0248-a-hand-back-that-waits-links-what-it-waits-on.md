# 0248 — A hand-back that waits links what it waits on, and names who moves it

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator's ruling of 2026-12-11 (UTC) behind ADR 0244 and
  ADR 0246: every task's next move names someone who will act, with a time
  limit, and anything past its limit is Queen's. This ADR applies that ruling
  to reviews that wait on another task. Queen split it out of ADR 0243's task.
- Amended by: ADR 0280. Merged work names the task its release waits for.
- Amended by: ADR 0303. When the last task a hand-back waits on finishes, its
  worker is told.
- Amended by: ADR 0304. A hand-back that waits goes to Blocked behind what it
  waits on, instead of staying in Review, and comes back by itself.
- Amends:
  - ADR 0135, what a Review behind a prerequisite shows;
  - ADR 0240, the task a wait names;
  - ADR 0241, the hand-back hold.

## Context

Queen hands reviewed work back with `swarm_return_reviewed_work`. The task
stays in Review, and its next move becomes the worker's. Her request is
prose. When the request says the worker must wait for another task first,
nothing records that wait:

- the board says the worker owes the move, and the worker cannot make it;
- ADR 0241's stalled-work alarm follows the worker's silence, and puts the
  task on Queen's recovery list still labelled as the worker's;
- nothing tells anyone when the other task finishes.

Queen already has `swarm_set_task_prerequisite`, and its description tells
her to link such a wait. A description is a reminder, and the wait is
written in the hand-back, not in the link.

Linked work had the opposite fault. A Review behind a prerequisite reads
`blocked`, which the board shows as "Dependency or hold". It names nobody,
though the task it waits on always has a next move of its own.

Measured on this Hive on 2026-12-11 at about 19:10Z, of 25 tasks in Review:

- 8 had a hand-back still owed by its worker. 3 of those named an
  unfinished task in another repository only in the request text, and read
  "worker". Each said, in words like "do nothing until Platform has run it",
  that the worker could not move.
- 18 waited on a linked prerequisite and read "Dependency or hold". Every
  one waited on a task that was Ready in that other repository's shared
  queue, whose own next move named that repository's workers.

At 12:05Z the same day, 24 such reviews waited on that repository, and 10 of
them said so only in prose.

## Decision

1. **A hand-back links what it waits on.** `swarm_return_reviewed_work`
   takes `waits_on`, at most 8 full task ids. In the transaction that
   records the hand-back, Swarm links each one as a prerequisite of the
   reviewed task, with Queen as the actor and the same checks as
   `swarm_set_task_prerequisite` (no self-link, no cycle, the graph limits).
   A link that already exists is kept as it is. Only Queen or the operator
   hands work back.

   While any of them can still finish, the review is held as every Review
   behind a prerequisite is (ADR 0135, ADR 0241): off Queen's wake, off the
   worker's stalled-work alarm. When the last one finishes, the hand-back is
   the worker's again, and the alarm follows the worker's silence from then
   as for any hand-back.
2. **A wait written only in prose is refused.** The request is read for task
   ids, written whole or as the board's short form of at least eight and
   four characters (`0d00d1e5-0042`). The hand-back is refused when it names
   a task in this Hive that:
   - can still finish, so is neither completed nor abandoned;
   - is not the reviewed task;
   - is not in `waits_on`, and is not already a prerequisite that can still
     finish;
   - is not in `not_waiting_on`, at most 16 ids, where Queen says the request
     mentions it without the worker waiting on it.

   The refusal names each such task and says which field takes it. A short
   form that matches more than one task is refused too, asking for the full
   id. Nothing is written when a hand-back is refused.
3. **Work behind a task names who moves that task.** A task's
   `lane_through` names the first prerequisite that can still finish. It now
   does so for a Review and a Draft as well as for a Blocked task. It also
   carries that task's own next move: its owner, its assigned worker if any,
   and its workspace. The board's Next move then reads, for example:
   - "rcg-platform workers, on “Write the fr labels”" for shared Ready work;
   - the worker's name, for work someone holds;
   - "Queen, on “…”" once that work's own limit has passed (ADR 0244, ADR
     0246).

   A Review or Draft row reads "Waits on “…” · <who>". The waiting task's own
   `next_move_owner` stays `blocked`, so nothing nudges its worker and no
   hold changes.

The limit is the waited-on task's own. Swarm adds no timer for the waiting
task: its row names whoever the waited-on task's row names, and that row
already turns Queen's when its limit passes.

## Alternatives considered

- **Infer the link from the request's text and link it silently.** A request
  also names tasks it does not wait on: the task a check covers, or a
  duplicate. A guessed link would hold a review behind work it never needed,
  and Queen's recovery guidance already says not to invent links from prose.
  The refusal makes her say which it is.
- **Make the waiting task's next move the other task's worker.** Every
  reader of `next_move_owner` takes "worker" to mean this task's own
  assignee. Its nudges, its alarm and the board would then press the worker
  who cannot move. The mover goes beside the hold instead.
- **Hold the hand-back's message until the wait clears.** The worker would
  learn what is asked only once it could act, and messages about a worker's
  own task in Review are never held (ADR 0149). It is delivered at once, as
  before.
- **Link the open prose hand-backs by migration.** That is the guessed link
  again, applied to records nobody can ask about any more. Queen links them
  with `swarm_set_task_prerequisite`.

## Consequences

- A hand-back can no longer leave a worker holding a move it cannot make
  while the board says it can.
- Queen's hand-back has one more thing to say when it names other tasks.
  The refusal costs one retry, and says exactly what to add.
- Every Review or Draft behind a prerequisite names a mover. The 18 measured
  above would each name the shared queue they wait on.
- The tool surface revision moves to 58.

## Not addressed here

- A wait described with no task id ("after Platform runs it") cannot be read
  from prose. Queen files the task first, then links it.
- A worker's own Review note naming a task it waits on. Review is Queen's
  move, so that note already reaches her as hers, and the transition tool
  tells a worker to block with `prerequisite_id` instead.
- Blocked rows keep ADR 0240's "Blocked by “…”" line. Only the detail's Next
  move adds the mover there.
- The three open prose hand-backs on this Hive. Queen links them.

## Evidence

- `a_request_names_task_ids_whole_or_as_the_board_writes_them` and
  `a_hand_back_says_each_task_once_and_within_its_bounds` (domain): whole and
  short ids are read once each; commit SHAs and bare hex are not ids; the
  bounds and a task in both lists are refused.
- `work_behind_a_task_names_who_moves_that_task` (domain): a Review and a
  Draft name the first prerequisite and its mover; the shared queue, the
  worker holding it, and Queen once that task's own row says so. Active,
  Ready and Blocked tasks are read elsewhere or hold no wait.
- `a_hand_back_that_waits_links_it_and_names_who_moves_it` (store): the
  link, the `blocked` next move, the named mover read from the waited-on
  task's own row, and one request message. When the waited-on task
  completes, the move is the worker's again and nothing is named. A second
  hand-back on the same link keeps one link.
- `a_wait_written_only_in_prose_is_refused_and_writes_nothing` (store): a
  short id and a whole id in the request are both named in the refusal, in
  order. Nothing is linked or sent. Linking one and listing the other in
  `not_waiting_on` is accepted, and only the wait is linked.
- `what_a_hand_back_may_name_without_a_link` (store): the task itself,
  finished work, a current link, a message id, a commit SHA and an id of no
  task pass.
- `a_short_id_for_two_tasks_and_a_bad_link_refuse_the_whole_hand_back`
  (store): an ambiguous short id is refused; a self-link refuses the hand-back
  and rolls back the link before it; a worker that is not Queen is refused.
- `a_hand_back_that_waits_links_it_and_a_prose_wait_is_refused` (MCP): the
  refusal text names the task and both fields; a short id in `waits_on` is
  refused; the linked hand-back answers `blocked` and names the mover.
- Board: `TaskRow`, `TaskDetailDialog` and `taskWait` tests read "Waits on
  “…” · rcg-platform workers", the worker's name, and Queen.
- Ablations, each restored afterwards:
  - with the prose refusal cut out, the prose test and the ambiguous short
    id test fail;
  - with a Review's named task dropped, the link test fails.
- Seen in a browser on the harness surface `reviews-behind-tasks`, at 1280,
  768 and 390 wide: three rows naming the shared queue, a worker and Queen,
  and the detail's Next move, with no sideways scroll.
