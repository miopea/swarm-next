# 0286 — Work that waits is blocked, and Ready can start now

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, asked on 2026-12-12 why a worker was not handed
  the shared work in front of it. In their words, "Ready means work can be
  picked up. There are states for scheduled or blocked tasks".
- Amends:
  - ADR 0105: Queen's checked outside wait covers only work that is not Active
    or Ready;
  - ADR 0223: a task's own words naming a start date hold it from being
    started before that date.
- Relates to: ADR 0282, which hands shared Ready work only to a worker with no
  Active task.

## Context

A worker sat idle beside 23 shared Ready tasks it could have started. Its one
Active task waited on another team's cache purge, due about two hours later.
Shared work goes only to a worker with no Active task (ADR 0282), so it got
none.

Queen had checked the wait four times in 15 minutes and recorded each check as
an outside wait. That record covered her run, and the task stayed Active. In
the 7 days to 2026-12-12 she recorded 473 such checks on 81 tasks. When she
first recorded one on a task, 56 of those tasks were Active, 1 was Ready and 24
were in Review.

Ready has the same gap. One shared Ready task's own text says not to start it
before 2026-12-15. Nothing stopped it being handed out and started.

## Decision

1. An outside wait (`verified_external_wait`) does not cover a task that is
   Active or Ready. Swarm refuses to record one on such a task. The refusal
   tells Queen to block it with `swarm_transition_task`, and how:
   - `prerequisite_id` for a task on the board;
   - `decision_id` for a pending card;
   - a note with Waiting on, Needs and Recheck for someone off the board.
   Blocked, the task frees its worker for other work, and it comes back by
   itself when the wait ends. In Review an outside wait still covers the row,
   as it did: the work is finished, and the wait is on its delivery.

   A wait shorter than an hour is blocked too, with a Recheck a little over an
   hour ahead, the shortest a hold takes. When the wait ends sooner, Queen
   moves the task to Ready, or tells its worker, who may take it back itself.
2. The store reads the task's state again when it judges the record. An
   unreadable state covers nothing.
3. A worker or Queen cannot move Ready work to Active while the task's own
   words say "do not start before" or "do not start until" a date still to
   come. The date is ISO, and it starts at midnight
   in the operator's Night Watch time zone, or in UTC while they have none. The
   refusal gives the note that holds the task until then:
   - `Blocked until: <that time>`;
   - `Source: task text "<those words>"`.
   A hold reaches at most 30 days. A date further off is held for 30 days and
   looked at again then. A date less than an hour away does not hold the task.
4. Which date holds:
   - The newest amendment that names a start date decides. An amendment only
     appends, so this is how a date is corrected, earlier or later. To lift
     it, the amendment names a day that has come.
   - With no such amendment, the latest date in the title, the description
     and the operator's instruction holds.
   - The amendments of the worker starting the task are not read, so a worker
     cannot move its own start. It asks Queen.
   - In an amendment that names two dates, such as one quoting the old date
     to replace it, the later of the two holds. A start is never let through
     on a misread correction, so the refusal gives the one form to write:
     "Do not start before YYYY-MM-DD".
5. The operator can start such a task anyway, and Swarm's own moves are not
   checked.
6. Other wordings are not read. A start refused on a guess would stop work
   that can go on, so only the plain form refuses.

## Consequences

- When Queen finds waiting work held Active, her run stays incomplete until
  she blocks the task. That is her move, and she can always make it: she may
  block any visible task.
- The worker is handed shared work on the next pass after the block. The
  recheck, prerequisite or card brings the task back.
- A shared Ready task with a later start date can still be handed to a worker.
  The worker is refused when it starts the task, blocks it with the note it is
  given, and is free again. One of the three open tasks whose words name a
  later start date is Ready.
- Not proven here: whether Queen now blocks such work rather than checking it
  again. The bar is how many Active or Ready tasks get a new outside-wait
  record after this release, which should be none.

## Evidence

- `an_outside_wait_never_covers_active_or_ready_work`, in the domain: a wait
  covers Review work, and never Active work, Ready work, or a state not read.
  Its refusal says how to block a wait under an hour.
- `an_outside_wait_on_active_work_is_refused_with_how_to_block_it`, in the
  store: the refusal names `swarm_transition_task`, covers nothing, and moves
  nothing.
- `a_worker_whose_waiting_work_is_blocked_is_handed_shared_work`: no shared
  work while the waiting task is Active, and the shared task is handed over on
  the first pass after it is blocked.
- `a_start_date_is_read_only_where_the_text_says_so_plainly`, in the domain.
- `ready_work_its_own_words_date_later_is_held_not_started`: the start is
  refused, the task stays Ready, and the note the refusal gives is accepted
  as a hold. The hold ends at midnight in New York, 05:00Z in December.
- `a_start_date_that_has_come_or_the_operator_s_own_start_holds_nothing`.
- `a_newer_correction_moves_or_lifts_a_start_date_but_not_the_worker_s_own`:
  the worker's own amendment does not lift the date. Queen's amendments move
  it later, then earlier, and a day that has come lets the task start.
- The store's carried-check tests and
  `recovery_tool_round_trip_replays_checked_wait_without_completing_work` now
  record their wait on finished work whose worker owes Queen an answer.
