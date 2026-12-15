# 0297 — A newer question, once answered, releases the hand-back before it

- Status: Accepted
- Date: 2026-12-15
- Decided by: Swarm Next, on a defect the operator reported: finished work sat
  in Review when Queen should have moved it on or sent it back. Measured on one
  Hive.
- Amends: ADR 0066, which hand-back holds a Review.

## Context

ADR 0066 counts a returned review as answered only when the worker names its
request with `reply_to_message_id`. Until then the next move is the worker's,
Queen is not prompted, and automatic settlement waits. That includes moving
merged work to Awaiting release. ADR 0066 refused to treat every message as an
answer, because a progress report or a question is not one.

Queen often moves past her own hand-back. She hands a review back ("hold the
merge until the release"), then sends a GO that needs an answer (ADR 0269).
The worker answers the GO, as ADR 0292 asks: one plain message. The hand-back
stays open, because nothing named it.

Measured on 2026-12-15 at 03:20Z:

- 9 tasks were in Review and none was Queen's move.
- 5 were held by a hand-back Queen had followed with a GO that the worker had
  answered. 3 of the 5 were merged, and the merge sweep was refused every pass
  ("automatic settlement is waiting for the worker's exact review answer").
- Over the week before, 11 of 289 hand-backs were held this way, 8 of them
  never answered by name. The rule below would have released them a median of
  23 minutes sooner, and one 16 hours sooner.

## Decision

1. **Her newer question, answered, releases the hand-back.** Queen sends the
   worker a message on the task that needs an answer after her hand-back. If
   that message is not withdrawn, the worker's first message to her after it
   releases the hand-back. The task is then read as if the hand-back were
   answered: the next move is Queen's, and settlement no longer waits on it.
2. **Until the worker writes, nothing changes.** The worker owes her either
   way, and nothing settles on its silence.
3. **A message with no newer question still answers nothing.** A worker
   reporting progress on a hand-back has not answered it (ADR 0066). The one
   Review held that way on 2026-12-15 was held as Queen asked.
4. **Naming the request still works.** A reply naming the hand-back is accepted
   as before, so no worker meets a refusal it did not meet before. Delivery
   still offers the request as answerable (ADR 0292), and its history still
   reads "awaiting_answer" until a reply names it.

This is read where the hand-back is read: the next move, the request shown on
the task, the stalled-work alarm, and both settlement sweeps. No schema change.

## Consequences

- Merged work that Queen gave a GO for, and that the worker reported, moves
  to Awaiting release on the next merge pass.
- A hand-back that only progress followed stays the worker's, as before.
