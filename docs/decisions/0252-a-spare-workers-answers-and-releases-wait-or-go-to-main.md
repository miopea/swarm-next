# 0252 — A spare worker's answers wait, and its releases go to the main worker

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, at a worker's prompt on the evening of
  2026-12-11, after the case below: "Hold the wake, send release cards to
  main".
- Amends: ADR 0250 (spare workers wake only when every condition allows).
- Builds on: ADR 0180 (merged work waiting for a release, its row and
  reminder), ADR 0205 (the operator's Release it card), ADR 0251 (a squash
  reads as merged).

## Context

ADR 0250 holds two wakes of a spare worker: Queen's start and a wake for
assigned work. Two more paths start a sleeping worker, and neither checked the
hold.

- **Answering a card** wakes the worker that filed it, so the answer does not
  sit behind a sleeping process.
- **A message that has waited 10 minutes** for a sleeping worker records an
  intent to bring it back. The revival path then starts it.

The first one happened within minutes of ADR 0251 going live. ADR 0251 made a
spare worker's merged work read as merged, so its line came due, and ADR 0205
filed the Release it card for that line's releaser, the spare worker. The
operator pressed Release it. The press woke the spare worker while weekly usage
was over the limit, and it then picked up the next task assigned to it.

ADR 0180's reminder is a message to the same releaser, so the second path
would have woken it ten minutes later had the card not.

## Decision

1. **A card's answer does not wake a spare worker Swarm holds.** The hold is
   ADR 0250's, read under the worker lifecycle lock as Queen's start reads it.
   The answer stays queued and reaches the worker on its next run. A worker
   already running is not woken, so nothing holds it. The main worker's card
   wakes it as before.
2. **A waiting message does not wake a spare worker Swarm holds.** No revival
   intent is recorded for it. The message waits for its next run, as work
   assigned to it does. If the holds cannot be read, no worker is woken for a
   delivery that pass, as ADR 0250 does for assigned work.
3. **A spare worker's release goes to its repository's main worker.** This
   covers the worker Queen named to release a stay, or else its assignee. When
   that worker is spare, ADR 0180's row and reminder and ADR 0205's card name
   the main worker instead, and say whom it stands in for. Release it then
   wakes a worker Swarm wakes. While the stay lasts, the main worker may tell
   Queen what the release waits on, as a named releaser may.

The substitution does not depend on whether the spare worker is held right
now. A release card can wait hours for the operator, and the hold can change
under it, so the card is filed for a worker who will be there when the
operator answers.

## Alternatives

- **Hold the wake only, and keep filing release cards for the spare worker.**
  Rejected by the operator: the release would then wait until a spare worker
  may run, which at high usage can be days.
- **Leave the answer's wake unheld, as the operator's own action.** Rejected
  by the operator. Pressing Start names a worker; answering a card does not,
  and here the operator did not know whom the press would wake.
- **Hold every revival of a spare worker.** That would also hold the return
  after an engine update, which ADR 0250 leaves unheld on purpose: it restores
  a worker the update stopped while it ran.

## Consequences

- A question a spare worker asked is answered on the card at once, but the
  worker reads the answer only on its next run.
- A main worker can be handed a release for a task assigned to another
  worker. The card and the reminder say so by name.
- The main worker's own queue gains that release. Queen's go still releases
  the work meanwhile, as before.
- No schema, tool surface or worker engine change.

## Not addressed here

- The operator's own Start button stays unheld; whether a "no spare workers"
  order should hold it is on a card of its own (`docs/09-open-questions.md`).
- A spare worker woken before this change keeps running until someone stops
  it, or usage passes the stand-down limit while it rests.
