# ADR 0332: Work left unstarted stops keeping shared work away

Status: Accepted, 2026-12-20. Builds on ADR 0265 (shared work goes before a
worker's own only when it is placed before it), ADR 0270 (started work can make
way and comes back by itself) and ADR 0282 (Ready work nobody has started is
shared).

Swarm briefs a worker on its own Ready task. If the worker leaves the task
unstarted for 30 minutes after the brief reaches it, that task no longer ranks
the worker's next work when Swarm hands out its repository's shared work. The
task stays with the worker.

## A set-aside fix kept a worker idle for over an hour

A worker set its security fix aside, because Queen's pull request order put it
last. ADR 0270 briefed the worker on it again, and the brief reached the worker
a minute later. The worker had nothing else Active, so it rested and did not
start the fix.

The fix ranked first among the worker's work. Shared work goes to a worker only
when it is placed before the worker's own next task (ADR 0265), so none of the
repository's shared work reached this worker. It rested for 72 minutes, and
later for 37 more, while 6 to 11 shared tasks waited and no other worker of the
repository was free. It went back to work only when Queen told it to.

Swarm already had a line for this. A brief delivered 30 minutes ago and not
acted on is given up (`ABANDONED_BRIEF_SECONDS`):
- the worker's later briefs go out past it;
- the worker counts as free for shared work again.

The ranking was the one place still counting that task.

## What changes

`free_workers` ranks a worker's own next work only from Ready tasks that are
still its next work (`still_its_next!`). A task whose current brief was
delivered, or whose delivery is uncertain, at least `ABANDONED_BRIEF_SECONDS`
ago is left out.

That rank also decides whether a due check goes before the worker's own work
(ADR 0324). The same task is now left out there too.

## What does not change

- The task stays assigned and Ready. It keeps its age and its place among the
  worker's own work (ADR 0270, ADR 0325).
- A brief that is still queued, or that reached the worker less than 30 minutes
  ago, ranks as before.
- A worker that has no shared work waiting is left alone.

## Not chosen

- **Nudge the resting worker.** This is what the resting nudge does for an
  Active task. But the worker had been told about the task, by the brief, and
  chose not to start it. A second message would cost a turn and leave the shared
  work waiting until the worker answered.
- **Let any set-aside task stop counting at once.** A worker that sets its task
  aside for a merge or a reload of a few minutes comes back to it. The 30
  minutes is the line Swarm already draws between still reading a brief and
  having left it.

## Consequences

The worker takes the shared task, which starts Active on delivery (ADR 0287).
The task it set aside waits Ready while it works. Nothing briefs the worker on
that task again. The worker still holds it on the board and in its own
conversation.

**Validation.** `work_set_aside_and_left_unstarted_stops_keeping_shared_work_away`
covers it. A worker sets a high-priority task aside, and the task's brief
reaches it again. Thirty minutes later:
- with nothing shared waiting, the worker is handed nothing;
- with a normal-priority shared task waiting, the worker is handed it, and the
  set-aside task stays Ready and assigned to that worker.

Taking `still_its_next!` out of the rank fails that test and none of the
other shared-work tests.
