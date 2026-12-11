# 0253 — Queen clears a handed-back message without a claim

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, at a worker's prompt on the evening of
  2026-12-11: "Build it now", for the work below. Their words on what it is
  for: when Queen is done with something, it should go back to the worker.
- Amends: ADR 0184 (Queen is told when her message cannot reach a closed
  task).

## Context

ADR 0184 hands Queen's message back to her when its task closes before it
arrives. The delivery waits as `rejected` and keeps the task on her review
list until she resends it on an open task or clears it. Her tool says how:
the hand-back has no claim id, so she clears it with
`retry_may_duplicate=false` and no claim id.

That holds only for a message Swarm never tried. A message to a worker that
is busy is claimed, deferred, and put back in the queue, and it keeps the
claim of that try. When its task closed, the hand-back kept the claim too.
Her clear, sent as her tool says, matched no row, and Swarm answered
`stale_or_superseded`.

On 2026-12-11 four of her messages, on two completed tasks, were stuck like
this from 18:31Z and 19:34Z. They had been tried 18 to 173 times before their
tasks closed. She tried three times to clear them, and each time Swarm
refused. A review run counts as finished only when nothing on her list is
still hers. The two tasks kept 260 of her 369 incomplete runs since 12:25Z
incomplete, and in 53 of those they were all that was left.

## Decision

Queen's clear of a message handed back because its task closed matches it
with no claim id, whatever claim the delivery still carries. A clear that
names a claim still has to name the delivery's own claim.

Only a clear matches this way. A resend on the closed task is refused as
before, so the claim has nothing left to protect: the task is closed, and
nothing can try the message again.

## Alternatives considered

- **Drop the claim when the message is handed back.** That is what her tool
  already describes, but the four deliveries stuck now would still need a
  database repair. Matching the clear fixes both the stuck rows and future
  ones, and changes no stored data.
- **Tell Queen to pass the claim she sees.** Her tool said the opposite,
  and she followed it correctly. When Swarm's own instruction fails, the
  instruction is not the thing to fix.

## Consequences

- The four stuck messages clear on her next attempt after the reload, and
  the two completed tasks leave her list.
- Her review runs can finish covered again once nothing else that is hers
  remains.

## Not addressed

- An approved review still stays Queen's move until its worker merges it
  and moves it on. That is the next piece of the same work, with its own
  decision.
- Why a message to a busy worker is tried more than a hundred times before
  it reaches the worker. It is not wrong, since each try defers before
  writing anything, but it has not been measured.
