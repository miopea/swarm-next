# 0229 — An answered wait waits on its gates

- Status: Accepted
- Date: 2026-12-08
- Asked for by: Queen, routing a task filed after one blocked task kept
  raising her review runs after she had answered it.
- Amends: ADR 0166. A wait on Queen is hers until she answers. Her answer
  now hands the task to its gates when one still holds it, rather than
  leaving it with her. The same holds for the operator's Done on an operator
  action (ADR 0119).

## Context

A wait clears when it is answered and its gates are clear: every
prerequisite completed and no linked decision pending (`wait_cleared`). The
owner rule (`NextMoveOwner::after_wait`) read an uncleared wait by its kind
alone. So an answer given while a prerequisite was still open left the wait
uncleared, and a wait on Queen read as Queen's.

Observed on 2026-12-08. A worker blocked a task on Queen to learn a
prerequisite's full id. She answered on the task, and the prerequisite was
linked, still Active. The task stayed in her queue with an answered wait.
Three review runs arrived within about three minutes, each needing a fresh
external check of the same condition. Coordination attention listed it as
reviewed 66 times. The worker later re-blocked it on the prerequisite, which
hid the fault without fixing it.

## Decision

An answered wait that has not cleared is held only by its gates, so it reads
as Blocked: nobody's move until the gate moves.

- Owner: `after_wait` returns Blocked for a wait with `done_at` that has not
  cleared. A pending decision still makes it the operator's, as before.
- Lane: the lane reading follows the prerequisites of an answered wait, as
  it does for a wait on a task (ADR 0219). Behind a dated task it lists in
  Scheduled through that task; behind work someone is moving it is Blocked.
- Row: the board row of an answered wait names the unfinished prerequisite
  ("Waiting on “<title>”") instead of "Queen answered" or "You: done".

When the gate clears, `resume_cleared_waits` brings the task back exactly
as before: to its worker, or to Queen for a block entered from Draft.

An unanswered wait on Queen is unchanged: hers, even with an unfinished
prerequisite, because her answer is owed either way.

## Rejected

- **Clearing on the answer alone.** The task would come back to its worker
  while its prerequisite was still open, and Active is refused then.
- **Rewriting the wait to a task wait when she answers.** That loses the
  history of what was asked and answered, and it would need a write on every
  answer for a rule the projection can state.

## Not proven

Covered by domain, persistence and web tests, each shown to fail without its
change. No blocked task on this Hive had an answered wait as its current wait
when this was built, so the live effect is unobserved.
