# 0302 — Returned work starts when word of it reaches its free worker

- Status: Accepted
- Date: 2026-12-16
- Decided by: Swarm Next, on a failed check of ADR 0298. Measured on one Hive.
- Amends:
  - ADR 0298, which starts returned work only as it comes back.
  - ADR 0287, whose start on delivery covered only hand-overs.

## Context

ADR 0298 starts work its worker blocked while Active as the work comes back
from its wait. It does that only when the worker holds no other Active task.
A busy worker gets the work back Ready with its brief queued, as before.

The check on ADR 0298 read the day after it went live, 2026-12-15 11:30Z to
2026-12-16 11:30Z:

- 119 tasks came back from a wait, 64 of them blocked while Active.
- 21 of the 64 came back to a worker busy with other work, so they stayed
  Ready.
- 3 of the 21 were written on by their worker, holding nothing else Active,
  before the task moved again. The check passes at 0, so it failed.

Nothing started those 21 later. When the worker finished the other work and
was told of the returned one, it went on with it while the board said Ready.

Five of the 21 were told to their worker, free of other work, while still
Ready: three by a message from Queen and two by the brief. Every one was
worked next. Four went Active 10 to 345 seconds later. The fifth was worked
for three minutes from Ready and blocked again without ever going Active.

## Decision

1. **The brief starts it.** When the brief for returned work is confirmed
   delivered, Swarm moves the work to Active, as ADR 0287 does for a
   hand-over. The brief says so.
2. **A message on it starts it.** So does a message on the work confirmed
   delivered to the worker that holds it.
3. **Only work that has not moved since it came back.** Its latest state
   change is Swarm's return from Blocked to Ready, from a block entered from
   Active.
   - Work its worker set aside since stays where the worker put it.
   - Work nobody had started, a Check among it, is still handed out
     (ADR 0282).
4. **The lifecycle still decides.** The move goes through the ordinary
   transition, so a worker still Active on other work gets the work Ready,
   and the API logs why.
5. **A repeated move is not a fault.** A worker that moves the work to Active
   again is told Swarm already did, as under ADR 0298.

## Consequences

- Returned work a worker is told of while free shows Active as it starts.
- A worker that rests with the brief and does nothing shows Active work that
  has not moved. Queen's coordination attention covers that, as it does for
  hand-overs.
- Two of the three returns the check counted are not covered. In each, the
  worker went on with the work in the same turn, told of it by nothing Swarm
  delivered:
  - A recheck done within a minute of the other work ending.
  - A note recording a grant, written between other tasks.

## What it was weighed against

- **Starting returned work as soon as its worker is free of the other.** It
  would have covered all three counted returns. But 17 returns saw their
  worker come free while they waited, and for 9 of them the next thing
  started was other work, 6 of those started by Swarm itself. Each of those
  starts would have been refused, and the board would have shown the
  returned work Active while the worker did the other.
- **Starting it on the worker's first note or message on it.** In one counted
  case, the note was written between tasks. Starting the work there would
  have refused ADR 0298's start of the next returned task 11 seconds later,
  which the worker then worked. The fault would have moved to that task.
