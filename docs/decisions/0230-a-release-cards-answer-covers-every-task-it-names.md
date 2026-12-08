# 0230 — A release card's answer covers every task it names

- Status: Accepted
- Date: 2026-12-08
- Asked for by: Queen, routing a task filed after the operator had to press
  Release it twice for one checkout.
- Amends: ADR 0205. One card per checkout now holds after the operator
  answers it, not only while it is pending. ADR 0181's rule, that an answered
  card starts the wait again, now applies to every task a release card names.

## Context

ADR 0205 files one Release it card per checkout. It hangs off the task that
has waited longest and names every merged task waiting there. While it is
pending, it holds the checkout, so a second pass files nothing.

An answered card starts a task's wait again (ADR 0181). That was read through
the decision's own task, which for a release card is only the task it hangs
off. The other tasks it named kept their clocks.

Observed on 2026-12-08. Two merged tasks waited in one checkout. Swarm filed
one card naming both. The operator pressed Release it, and in that same
second the next pass found the other task still due, with no pending card left
to hold the checkout. It filed a second card naming the same two tasks, and
the operator pressed Release it again 13 seconds later.

## Decision

- Filing a release card records every task it names, with the stay each waits
  in (`release_wait_card_tasks`, schema 252).
- The operator's answer to a release card starts the wait again for each task
  it named, in that stay. The rule is the one that reads the answered card for
  the task it hangs off, so the two cannot disagree.
- Swarm taking a card down does not count for the other tasks. When
  production already carries the work a card hangs off, the other work still
  waiting raises its own card at once, as ADR 0216 says.

## Rejected

- **Linking each named task to the card as a task decision link.** It would
  reuse the existing membership rule, but that membership is read in 43
  places across 14 files, among them who owes a task's next move. Linking
  would change how each named task reads, not only its clock.
- **Counting any answered card in the checkout filed after the task merged.**
  It needs no table, but a merge read after the card was filed carries an
  earlier merge time, and that task would be covered by a card that never
  named it.

## Not proven

Cards filed before schema 252 named their tasks only in words. An answer to
one of them still restarts only its own task.
