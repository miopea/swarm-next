# 0298 — Work blocked while Active starts again as it comes back

- Status: Accepted
- Date: 2026-12-15
- Decided by: Swarm Next, on a defect the operator reported: several workers
  were working with no task Active, "even if they are working on the new
  ready one". Measured on one Hive.
- Amends: ADR 0287, which started only shared hand-overs, on delivery.
- Amended by: ADR 0302. Work that came back to a busy worker starts when
  its brief, or a message on it, reaches that worker free of other work.
- Relates to: ADR 0282, which hands out Ready work that nobody has started.

## Context

A worker blocks its Active task on a wait, often a card, and stays in its turn.
When the wait clears, Swarm moves the task back to Ready and queues its brief.
The brief reaches the worker only when its terminal rests. The worker never
rests: it goes straight on with the task. So the board shows the task Ready
and the worker working with nothing Active.

Measured on 2026-12-15 at 03:12Z:

- Two workers were busy with no Active task, each working its own task that
  showed Ready, each with its brief queued. One ran a granted command and
  noted the result while its task showed Ready.
- In the 24 hours before, 34 of 196 tasks that came back were worked while
  they showed Ready. 12 never went Active. The rest went Active a median of
  24 minutes later.
- Of the returns worked with a note or a message, 13 of 14 had been blocked
  from Active.

ADR 0287 starts a shared hand-over when its brief is delivered. A task that
comes back is not a hand-over, and its brief is not delivered to a working
terminal.

## Decision

1. **Swarm starts it as it comes back.** A task whose wait clears moves to
   Ready as before. Swarm then moves it to Active itself, with a history line,
   when all of these hold:
   - its worker blocked it while it was Active;
   - its worker has a session open;
   - its brief is queued for that worker.
2. **The lifecycle still decides.** The move goes through the ordinary
   transition. A worker Active on another task, a start date still to come,
   or an open prerequisite leaves the task Ready, as before.
3. **Work nobody had started comes back Ready.** A Check, or a task blocked
   before anyone started it, is still handed out as ADR 0282 says.
4. **The brief still goes.** It reaches the worker when the worker rests, so
   a resting worker is told. A worker that moves the task to Active itself is
   told that Swarm already started it and nothing is wrong, as under ADR 0287.

## Consequences

- A worker that goes on with returned work shows it Active, and the board
  names what it is doing.
- A worker that rests with a returned task Active is still briefed on it. If
  it does nothing, the task shows as Active work that has not moved, which
  Queen's coordination already covers.
- A worker with another Active task gets the task back Ready. On 2026-12-15,
  12 of the 34 worked returns were in that state.

## What it was weighed against

- **Starting it when its worker acts on it, with a note or a message.** That
  misses a worker that works without writing, and it starts the task only
  after the board has already shown it wrongly.
- **Starting every returned task.** A Check or work nobody had started is
  meant to go to whoever is free (ADR 0282), not back to its last holder.
