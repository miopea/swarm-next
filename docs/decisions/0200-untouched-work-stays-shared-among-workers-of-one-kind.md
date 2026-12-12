# 0200 — Untouched work stays shared among workers of one kind

- Status: Accepted on 2026-12-06. It revises ADR 0198's pins, and lets
  Shared work be Blocked as that ADR already said it could.
- Date: 2026-12-06
- Asked for by: the operator, on 2026-12-06, in chat. Seeing two workers of
  one repository with different numbers of Ready tasks, they asked why "those
  worktree should have shared ready tasks across them", and then: "I thought we
  updated the task system to reflect all workers on a work tree to have
  acceses to ready work." Asked to fix the pins, they said: "Yes, fix the pins
  and make sure the system works end to end."
- Amended by: ADR 0265. Blocking keeps a later batch back only when it needs what
  the earlier one makes (decision 4). Order alone is the ranking's, by ADR 0262.
- Amended by: ADR 0282. Queen's pin also holds on a Check, whose reason says
  what only that worker has (decision 1), and other untouched Ready work one
  worker holds returns to Shared as her pins do (decision 3).
- Relates to: ADR 0198 (workers in one repository share its untouched work),
  ADR 0119 (typed waits), ADR 0076 (prerequisites).

## Context

ADR 0198 shared untouched work between the workers of one repository, and
kept a pin so Queen could give a task to one worker "for example that it needs
a browser one of them lacks". It works: on this Hive, in its first 36 hours,
Swarm handed shared work to a resting worker 82 times.

The pin did not stay an exception. Measured read-only on 2026-12-06, Queen
pinned 47 tasks in those 36 hours. None of the reasons named a tool a sibling
lacked. They named continuity: who ran the earlier batches, who knows the
code, who wrote the plan. Of the eight Ready tasks then held by single workers
in the two shared repositories, six were Queen's pins and two had been
started. A pinned Ready task waits on its busy holder while a sibling rests,
and a worker holding pinned Ready work is never handed shared work either.

Every counting worker in each of those repositories runs the same provider.
The ephemeral worker that runs another model does not count (ADR 0198,
Decision 1). So within a pool no worker lacked anything a pin could protect.

Two pins said why they existed: "Temporary, only so it can be parked Blocked
behind" another task, and "blocked on B1, so it needs an owner". ADR 0198's
Decision 5 lets a Shared task be Blocked and come back Ready still Shared, and
the store allows it. The application refused it: blocking work that no worker
holds is refused, so that no block goes unowned. A Shared task has no holder,
so Queen could park it only by pinning it first. No Shared task on this Hive
had ever been Blocked, and eleven untouched Blocked tasks sat pinned.

## Decision

1. **A pin holds only where a repository's workers differ in kind.** Queen's
   `pin_reason` gives untouched work to one worker only while that
   repository's counting workers do not all run the same provider. Where they
   do, the pin is declined. The task is shared, and the answer says
   `routing=shared` with `pin_declined`, which explains why. Continuity is
   not a reason to pin: whoever is free takes the next task in board order.
2. **The operator's own choice still pins.** A worker the operator names on
   the board is pinned "chosen by the operator", as ADR 0198 Decision 7 says.
   That is a choice made in the moment, not a routing habit.
3. **Queen's pins on untouched work return.** Each delivery pass returns
   Queen's pinned, never-started Ready and Blocked work to its repository's
   shared work once every worker there is the same kind. The history line
   says so. A Blocked task keeps its wait. Started work and the operator's
   pins stay. The pass releases only the pinned worker's queued briefing,
   assignment and its own queued outcomes, so a Blocked report on its way to
   Queen still arrives.
4. **Shared work can be Blocked.** A Shared task is owed by its repository's
   workers, so Queen may block it on a prerequisite, a decision or a typed
   wait, as she blocks held work. When the wait clears it comes back Ready and
   still Shared, and the next resting worker is handed it. Order within a
   chain (batch 1 before batch 2) is kept this way: block the later task
   behind the earlier one. A block on work that is neither held nor Shared is
   still refused.
5. **The words Queen reads say the same.** The assign tool's description, the
   answer to a shared assignment, and the refusal to start a Shared task now
   point to blocking with `prerequisite_id`, and no longer to pinning.

## Consequences

- In a repository whose workers are all one kind, untouched Ready work is
  taken by whichever worker is free. Only started work stays with one worker,
  because its branch is in that worker's folder.
- Queen keeps a pin for a pool that mixes providers. No such pool exists on
  this Hive today, and nothing in this decision depends on one.
- The six pinned Ready tasks and eleven pinned untouched Blocked tasks return
  to their pools on the first pass after the reload.
- A Shared Blocked task has no holder, so the unattended-block chase, which
  asks the holder, passes it by. It is not lost: once nothing holds it, it
  is in Queen's queue like any Blocked task, and she owns Shared work no
  worker holds (ADR 0198).
- The return runs on every pass. It is one bounded query, capped like the
  hand-overs, and it returns nothing once the pins are gone.
- No schema change and no domain change, so the worker engine build is
  unchanged. Tool arguments are unchanged; only their descriptions are new.
