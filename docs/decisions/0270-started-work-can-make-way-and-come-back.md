# 0270 — Started work can make way, and comes back by itself

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator's standing rule, "The task status needs to be honest
  with what it is", and the one ADR 0265 rests on: "unless a task truly blocked
  by another task it shouldn't be set to blocked, it should be set to ready".
- Amends: ADR 0265, decision 3 (Active work could be blocked behind work that
  only goes first), and ADR 0262, decision 7 (a placing ended when its task
  started).
- Builds on: ADR 0119 (a wait is named and comes back by itself), ADR 0198
  (started work stays with its worker), ADR 0262 (the ranking).

## Context

A worker holds one Active task. When something else has to go first, such as a
granted command, a merge, a reload or work Queen orders, it has to leave that
task. The only moves out of Active were Blocked, Review and Abandoned. So a
pause was written as a wait that did not exist.

On one Hive, in 14 days, workers moved 1,924 tasks from Active to Blocked. 76 of
those notes read as a pause, and two say why: "A worker cannot move Active→Ready,
so this is Blocked". The count is rough, since it was made by looking for
phrases. What the notes named instead was a date, an outside wait, Queen or
another task, and each of those then told somebody something untrue.

The move was refused because "Ready means unstarted". That was about finished
work: in Ready it would be handed out to be done again. Work that started
already comes back to Ready today, when its wait ends.

## Decision

1. **Active work can go back to Ready.** The worker that holds it can do this,
   and so can Queen and the operator. It is called setting the task aside.
2. **An agent says what goes first**, in the note. A note that names a wait
   ("Waiting on:", "Recheck:", "Blocked until:") is refused and sent to Blocked,
   because Ready holds no wait. The operator's note is optional.
3. **It stays with its worker**, whose folder has the branch and whose
   conversation has the context.
4. **It keeps its age and its placing.** The time it has waited is counted from
   when it first became Ready, and a placing by hand holds while the task is
   Active and while it is set aside. A placing now ends when the work is handed
   in, blocked or closed. Otherwise a pause of five minutes would put half-built
   work behind work nobody has begun.
5. **It comes back by itself.** Its briefing is queued again as it is set aside,
   and the ranking decides when the worker gets it. The briefing says that the
   task had started, and carries the start of the note.
6. **The tool says when it comes back**: next, after a task it names, or not
   before something open on it is settled.
7. **The move is not refused when nothing else is waiting.** A granted command, a
   merge and a reload are not tasks, and they are the common reasons.
8. **The board shows the note** on the task while it is set aside, and Queen reads
   it beside the task.
9. **A linked Jira ticket stays in progress.** The work has started, and whoever
   raised it gains nothing from hearing about a pause. A sync does not take that
   status for a start. Moving the ticket itself still moves the task.
10. **The Apiary's copy stays Active too.** Keeper gives a claim back once it has
    read Ready for 30 minutes, because nobody started the work. A task set aside
    was started, and another Hive must not be handed it half built. So a Hive on
    an older release sees nothing it does not know.
11. **ADR 0265's exception is gone.** A block that only orders work is refused for
    Active work too, and the refusal names this move.

## Rejected

- **Refusing a note that reads as finished work.** The best phrase, "ready for
  review", is in 33 of 2,079 notes written with finished work. "Done when" is in
  794, but also in the notes of pauses. No list of words tells the two apart, so
  the tool text and each refusal say that finished work goes to Review.
- **A fixed line in the note.** It would add a refusal to a move that exists to
  take friction away, and no reader needs the line.
- **A new state for paused work.** Every reader of the board would have to learn
  it, to say what Ready with a reason already says.
- **Letting a worker hold two Active tasks.** Active is how Swarm and Queen know
  what a worker is doing now.

## Consequences

- A worker that hands a finished task to Ready is briefed on it again, reads its
  own note, and moves it to Review. It costs one briefing.
- A worker could keep setting the same task aside. It keeps its age, so it keeps
  rising in the ranking, and every move is in its history.
- Sessions that connected before this change keep the old tool text. The move
  works for them, and the refusal of a block that only orders work teaches it.

## Tests

- `set_aside` in the domain: the note says what goes first, and one that names a
  wait is sent to Blocked.
- `set_aside` in the store: the other task is done and the first is briefed again
  with the reason, with nobody moving it; with nothing placed before it, it is
  next; with an open decision, it is held; its age and its placing stay.
- `setting_work_aside_leaves_its_ticket_in_progress`, through two syncs, and a
  move in Jira that still counts.
- `work_set_aside_keeps_its_claim_on_the_shared_ledger`, an hour after the start,
  with Keeper's rule run on it.
- `active_work_makes_way_by_going_back_to_ready`, which replaces the test of the
  exception, and
  `a_worker_sets_its_active_task_aside_and_is_told_when_it_comes_back`, through
  the tool.
- On the board: the task's row, the queue view and the status form.
- The new briefing, the kept age, the kept placing, the untouched ticket, the sync
  and the kept claim were each broken once, and a test failed each time.
