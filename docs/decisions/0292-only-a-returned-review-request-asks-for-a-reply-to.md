# 0292 — Only a returned-review request asks for a reply_to answer

- Status: Accepted
- Date: 2026-12-13
- Decided by: Swarm Next, on a defect measured on one Hive. No operator ruling
  was asked: this makes Swarm's delivery text say what ADR 0066 already
  decided.
- Amends: ADR 0066, the delivery of a returned-review request.
- Amended by: ADR 0299. Point 3 no longer holds: an answer naming no open
  request goes as an ordinary message.

## Context

ADR 0066 lets a worker answer a returned-review request by naming its message
with `reply_to_message_id`. Swarm accepts that only for the task's current,
unanswered request, sent to that worker while the task is in Review. Anything
else is refused: "review reply does not match the current request, worker, or
saved answer".

Swarm's delivery text added a "Reply correlation" paragraph after every message
from Queen, telling the worker to name that message if it was the request. Most
of Queen's messages are not. Measured on one Hive on 2026-12-13:

- Queen sent 411 task messages in a day, and 43 were returned-review requests.
  The other 368 carried the paragraph.
- A GO arrives with "Queen waits for your answer to message X" and the
  paragraph naming X. Workers took both as one instruction and answered with
  `reply_to_message_id` set to X. In 7 days, 13 worker messages said that answer
  had been refused, from 6 workers. Each cost a refused call and a resend.

## Decision

1. **The paragraph goes only with an open request.** A message from Queen
   carries it only when it is its recipient's current returned-review request
   on that task, unanswered, while the task is in Review: the one message an
   answer can name. Swarm reads that from the returned-review record when it
   delivers the message.
2. **Everything else Queen sends carries none.** A GO that waits for an answer
   still says "Queen waits for your answer", and that the worker's next message
   on the task counts as it (ADR 0269). That is all the worker needs.
3. Nothing about answering changes. The same check refuses the same answers.

## Consequences

- A worker answering a GO sends one plain message, not a refused call and a
  resend.
- About 100 words less in each of the roughly 370 deliveries a day that it
  could not apply to.
- A request queued before the worker answers it in another way, or superseded
  by a newer one before delivery, is delivered without the paragraph, because
  it can no longer be named.
- No schema, protocol or tool-surface change.
