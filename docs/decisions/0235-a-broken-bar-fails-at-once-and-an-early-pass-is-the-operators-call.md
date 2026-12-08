# 0235 — A broken bar fails at once, and an early pass is the operator's call

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in the third interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decisions 14 and 15).
  - Asked whether a Check whose bar is "none in the window" should be handed
    in as a fail the moment it breaks, they chose "Yes, fail it at once".
  - Asked whether a Check should pass before its window closes once it has
    enough cases, they answered in their own words: "I should be asked for
    my judgement".
  - Asked how Swarm should know they said yes, they chose "A card Swarm
    checks".
- Amends: ADR 0222, decision 3, and ADR 0233, decision 2. A result handed in
  before its time is no longer refused outright.

## Context

A Check task hands in its result once it is due (ADR 0222). ADR 0233 added
one exception: a bar that is a count, restated as "at once".

Two kinds of early answer had no way in:

- **A bar that has already broken.** "None has a NULL tool" can only pass at
  the end of its day, but it fails at the first case that breaks it. One such
  Check had failed 18 hours into its day and would have waited 5 more hours
  in Scheduled. The rest of the day could not change its result.
- **A pass the operator judges has read enough.** A week-long Check on
  command cards had 189 cards by its second day. The operator wanted it read
  then, and later passed a 24-hour Check at hour 21.

The only early path was the count restatement, so all three went through it.
Each Check task's history now says it was handed in early "because its bar
is a count". That is false for all three.

## Decision

1. **A fail is handed in once the Check has started.** "Result: fail"
   before the Check is due is accepted, with no other line.
   - The deployment must be recorded first. Nothing has run before then, so
     nothing can have broken.
   - It still quotes its bar as filed, and still files its follow-up.
   - The window stays as filed. The Check task notes it was handed in as a
     fail before its time, because a bar that has broken cannot pass.
2. **A pass before its time cites the operator's answer on a card on the
   Check.** Its worker asks with `swarm_request_decision` on the Check task,
   then hands it in with:

   ```
   Early: decision <the card's full id>
   ```

   - Swarm checks the card the way a date hold's decision source is checked
     (ADR 0223): resolved, on this task, not superseded, and not a command
     card Queen granted. A prefix is refused.
   - The Check task notes the card and quotes the operator's answer.
3. **A count keeps ADR 0233's restatement.** "After: at once from the <its>
   deployment" still hands in a count early, for a pass or a fail, and is
   still recorded as an After of 0.
4. **A pass with neither is refused**, and the refusal names all three ways:
   wait, restate a count, or ask the operator on a card.

## Rejected

- **Counting a pass's cases.** "Enough cases" depends on the bar, and some
  failures only show at certain hours. The operator kept the judgement.
- **The worker quoting the operator.** The operator answers at the worker's
  prompt, as in the interview, and the hand-in quotes them. Swarm could
  record those words but never confirm them, and a card shows in Needs you
  even when the operator is not at that worker.
- **Rewriting the window on an early fail or pass.** ADR 0233 rewrites
  After to 0 because a count was always due at once. A span was not, so its
  row keeps the window it was filed with. The note says why it closed inside
  that window.

## Consequences

- An early pass costs the operator one card. It is theirs to answer when
  they choose, and the Check stays Scheduled until then.
- Swarm checks that the operator answered the card, not which answer. The
  note quotes the answer beside the result, so a pass cited on "Wait for its
  time" is visible in the Check task's history.
- A worker can still hand in a count early by saying it is a count, as
  ADR 0233 allows. Neither path can confirm that claim. What changes is that
  a fail or an operator's call no longer has to borrow it.
- The Early line parser lives in swarm-domain, so this change moves the
  worker engine build id. Nothing in the engine reads it.
- The transition tool teaches the early fail and the card, at tool surface
  revision 55. Its arguments did not change.

## Not proven

- Covered by tests in the domain and the store, each failing when its rule
  is removed. Not yet observed on a live Check: the first one will be the
  next Check whose bar breaks before its time.
