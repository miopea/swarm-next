# 0316 — Queen returns held work to its repository's shared work

- Status: Accepted
- Date: 2026-12-18
- Asked for by: the operator, on 2026-12-18 at about 02:10Z, who asked for
  every Blocked task held by a worker in one shared repository to go back to
  that repository's shared work, with one of those workers about to sleep.
  Queen had no call to do it. Queen triaged the request as an improvement.
- Amends: ADR 0282, decision 6 ("Started work never returns").
- Relates to: ADR 0198 (shared work), ADR 0119 (a Blocked task's wait),
  ADR 0295 (a worker put to sleep), ADR 0315 (started work handed on, and the
  brief that names where its work is).

## Context

A task a worker has started stays with that worker, Blocked or Ready, because
its branch is in that worker's folder (ADR 0282, decision 6). ADR 0315 moves
started work Ready behind a busy worker, but nothing moves Blocked work. So a
worker put to sleep kept every Blocked task it had started.

Queen could not return one. `swarm_assign_task` always names a worker, and
assigning started work gives it to that worker. The operator's own unassign
sends a task to Queen's unrouted work, not to shared work. In the task
history, 'unassigned' lines came only from Swarm (153, from ADR 0282's two
return rules) and from the operator (5, the last on 2026-09-05). The only way
round it was to give the tasks to another named worker, as was done for two
sleeping workers' tasks.

At 02:20Z on 2026-12-18, 46 Blocked tasks and 4 Ready ones were held in
shared repositories. 28 of the Blocked ones had been started, and 7 had
recorded commits. 2 were pinned and 2 waited on Queen's answer.

## Decision

1. **One call.** `swarm_assign_task` takes `return_to_shared`, the reason, in
   place of `worker_id`. It takes a Ready or Blocked task, started or not, from
   the worker that holds it and makes it Shared in that worker's repository.
   Where that repository has one worker, it refuses and says to name another.

2. **The state and the wait stay.** The call writes an 'unassigned' line by
   Queen with the reason, and no state change. A wait belongs to the task's
   last state change (ADR 0119), so a Blocked task keeps its wait, comes back
   Ready when that wait clears, and goes to the first free worker of its
   repository, as any shared work does.

3. **Started work says where its work is.** Its holder's folder is read as for
   ADR 0315. Recorded commits must be on a remote branch, with no later work
   unpushed on the branches that hold them, or the call refuses and says to ask
   the holder to push. The branches go into ADR 0315's record, so the worker
   that takes it is told what to fetch. Started work with no recorded commit
   moves too, and its history line and the brief say that nothing was
   committed and that anything left uncommitted is in the holder's folder.

4. **What only the holder can settle keeps the task.** The call refuses, each
   time saying what to do instead, while:
   - a command card is pending on it, or a grant or GO has not been run;
     either one runs only in its holder's session;
   - its current block waits on Queen's answer, which goes to its holder;
   - its latest routing is a pin;
   - its latest routing is the operator's choice of worker.

## Consequences

- Queen can carry out "put these back in the shared queue" with one call per
  task, and a worker put to sleep need not keep its Blocked work.
- The worker that takes started work may not have the holder's context. Its
  brief and the task's history are what it has.
- Agent tool surface revision 83. No schema change: this uses ADR 0315's
  table. No change to the worker engine build.

## What it was weighed against

- **A separate tool.** Every Queen session would carry it, and the operator
  asked for Queen's context to be cut (ADR 0313). One field on the call that
  already routes work costs a few lines of its description.
- **Returning every Blocked task of a worker as it is put to sleep.** The task
  asked that this be considered. It would move work whose holder wakes again
  in minutes, and the sleep call is the operator's, not Queen's. Left for a
  measurement of how often sleeping workers' Blocked work waits.
- **Moving a card, grant or wait on Queen with the task.** Each is bound to its
  holder's session or answered by a message to the holder, so moving it needs
  new rules about authority. Settling it first costs one answer.
- **Moving started work whose commits are not pushed.** The worker that takes
  it could not reach them, and nothing would say so.

## Removal condition

None.

## Check

Over 7 days of a development Hive: every 'unassigned' line by Queen. Pass when
each such task, once Ready, went to a worker other than the one it was taken
from, or still waits on its wait. An unseen case is dropped.
