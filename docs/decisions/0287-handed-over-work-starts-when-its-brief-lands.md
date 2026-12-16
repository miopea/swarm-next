# 0287 — Handed-over work starts when its brief lands

- Status: Accepted
- Date: 2026-12-13
- Decided by: the operator, on 2026-12-13, after seeing several workers marked
  "Working with no task Active". In their words, "A task should come from the
  shared list and be assigned to the worker and set as active." Of three fixes
  offered, they chose this one.
- Amends:
  - ADR 0198: a hand-over is no longer Ready work its worker starts. Swarm
    starts it.
  - ADR 0282: a hand-over the worker is "about to start" lasts only until its
    brief is delivered.
- Amended by: ADR 0298. Work its worker blocked while Active starts again as
  it comes back from its wait.
- Amended by: ADR 0302. A brief, or a message, also starts work that came
  back to its worker while the worker was busy.

## Context

Swarm hands shared Ready work to the first of a repository's workers to rest
(ADR 0198). The task reached the worker still Ready, and the worker had to
move it to Active itself.

Most did, quickly. In the 7 days to 2026-12-13 this Hive made 892 hand-overs.
885 went Active, with a median of 17 seconds from hand-over to Active. But 32
took more than 10 minutes, and one took 83 hours. A worker that began without
the move worked with nothing Active. Its card said so, and nothing on the board
showed what it was doing.

A Ready hand-over is also not settled. Ready work nobody has started returns to
the shared work when its holder starts something else (ADR 0282). 4 of the 892
went back before their worker started them.

## Decision

When a brief for a hand-over is confirmed delivered, Swarm moves that task to
Active itself. The move is recorded as Swarm's, with a history line naming the
worker.

- **Only a delivered brief starts it.** A brief that fails, or that Swarm
  cannot confirm, leaves the task Ready and shareable, as before. So no task
  is ever Active with nobody on it.
- **Only a fresh hand-over.** The latest routing line must be Swarm handing
  the task to that worker, with no state change since. Work Queen or the
  operator gives a worker is unchanged, and so is work that was set aside.
- **The lifecycle still applies.** The move goes through the ordinary
  transition, so a worker that is already Active on another task, a start date
  not yet reached, or an open prerequisite refuses it. A refused move leaves
  the task Ready, as before, and the API logs why.
- **The brief says so.** It tells the worker that Swarm moves the task to
  Active, and to move it itself only if it still reads Ready, which is what a
  refused move leaves.
- **Repeating the move is not a fault.** A worker that moves the task to
  Active again is told that Swarm already started it, that nothing is wrong,
  and how to leave a note on picking it up. It is not told "task cannot move
  from active to active".

## Consequences

- A handed-over task is Active for as long as its worker is on it, so the card
  and the board name the work.
- Once started, a hand-over never returns to the shared work (ADR 0282).
- A worker that receives the brief and does nothing now shows as Active work
  that has not moved while its worker rests. Before, it showed as Ready work
  whose delivered brief did not start. Queen's coordination attention covers
  both.
- The move to Active also moves a linked Jira ticket, as a worker's own move
  always did.

## What it was weighed against

- **Moving it to Active at hand-over.** That is one transaction, but the brief
  might never arrive. The task would then be Active with nobody on it: the
  same lie in the other direction.
- **Leaving the move to the worker, with more reminders.** The routing rules
  already ask workers to go Active on pickup. The 32 slow starts happened
  anyway, and a reminder does not change who owns the move.

## Removal condition

None while hand-overs exist. If Swarm stops handing out shared work, this goes
with it.
