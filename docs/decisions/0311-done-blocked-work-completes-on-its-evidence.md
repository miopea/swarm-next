# 0311 — Done Blocked work completes on its evidence

- Status: Accepted
- Date: 2026-12-17
- Decided by: the operator, who chose "Close done work as Completed" on
  2026-12-17, when shown what Queen's notes on the board said she could not do.
  Swarm's own worker built it on the task that followed.
- Builds on:
  - ADR 0073, under which a worker's no-deployment claim is evidence only once
    someone else approves it;
  - ADR 0115, the check gate every completion passes;
  - ADR 0222, under which a Check task closes by its own handoff;
  - ADR 0239, under which the operator's task view offers the lifecycle's moves;
  - ADR 0257, under which Queen names her ground when she closes work as not done.
- Leaves alone: Review and Awaiting release, the coordinator's sweeps, and
  abandoning work.

## Context

A task reached Completed only from Review or Awaiting release. Work that
turned out done while it waited Blocked had no way to say so. Queen closed it
as Abandoned, which records it as given up.

From 2026-12-12 to the evening of 2026-12-17, Queen moved 37 tasks from
Blocked to Abandoned:

- 15 named the task carrying their work;
- 11 handed a check to another list at the operator's word;
- 3 cited the operator's ruling or word;
- 8 said "No work:".

5 of those 8 describe finished work:

- "the test is done and PASSED";
- the pass condition met, on another worker's read;
- "the repo and installed CLAUDE.md are identical after merge";
- a release step "done by" another worker, with both slots checked;
- a fixture write that "ran and read back 2/2", whose note adds that it was
  "closed as finished, not as given up, because the board has no
  Blocked-to-Completed".

None of the 5 had a deployment or a no-deployment claim recorded.

## Decision

1. **Blocked to Completed is a move of the lifecycle.** It is offered
   wherever the lifecycle's moves are listed: the operator's task view and the
   move tool's text.
2. **It completes only on evidence that closes a task.** The store refuses it
   unless the task has a deployment recorded, or a no-deployment claim its
   worker made that Queen or the operator approved. That is the rule for
   reviewed work, asked inside the move's own transaction, so no path completes
   Blocked work by assertion. Blocked work rarely has a deployment, and one
   cannot be recorded while it is Blocked. Its evidence is usually the claim,
   so the refusal says that the worker records it and Queen approves it.
3. **Only Queen and the operator make the move.** A worker still cannot
   complete its own work, from any state. Both still write a note saying what
   shows the work is done, and the check gate still applies.
4. **A Check is never completed from Blocked.** Its handoff is what records how
   it came out, so its worker hands it in through Review once it is due (ADR
   0222). A Check that will not be read is abandoned.
5. **The shared ledger walks the move through Active and Review.** A Keeper on
   an older release refuses Blocked to Completed, so a shared task closed this
   way reaches Completed there by the steps it always took, as ADR 0270 does for
   Active to Ready.
6. **Queen is told.** Her closing procedure says that done Blocked work is
   completed and not abandoned, and how its evidence is made.

## Consequences

- **Done work is counted as done.** Queen's morning notice counts every move
  to Completed, so this one is counted there and no longer under Abandoned.
- **Completing done Blocked work takes the worker's claim first.** Queen
  cannot claim for the worker, and approving her own claim would be completion
  by assertion.
- **Abandoned keeps its meaning.** It is for work superseded, ruled out, or
  with nothing to do, and still asks for Queen's one line (ADR 0257).
