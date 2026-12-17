# 0299 — A reply_to that names no open request is an ordinary message

- Status: Accepted
- Date: 2026-12-15
- Decided by: Swarm Next, on a failed Check of ADR 0292 on one Hive. No
  operator ruling was asked: the refused answers could only be sent again
  without the id, and this sends them the first time.
- Amends: ADR 0066, which answers are refused, and ADR 0292, point 3.
- Amended by: ADR 0314. Naming a hand-back whose task is still Blocked behind
  other work also goes as an ordinary message.

## Context

ADR 0292 stopped telling workers to name Queen's GO messages with
`reply_to_message_id`. Over the two days after it reached a Hive, worker
messages that said a `reply_to` answer had been refused fell from 27 in the
week before to 1. The Check still failed, because its bar was none:

- A worker answered a returned-review request with its id after moving the task
  out of Review. Leaving Review supersedes the request (ADR 0066), so the answer
  was refused and sent again without the id.
- A worker answered a GO with the GO's id, though the delivery no longer asked
  for it. The answer was refused and sent again without the id.

In both cases nothing open could be answered, so the refusal added only a
second call.

## Decision

1. **A `reply_to` that names one of Queen's messages to the worker on that task,
   while no returned-review request is open for it there, goes as an ordinary
   message.** It answers no request, revives none, and moves no review marker.
   To a GO that waits for an answer, it is the answer, as the worker's next
   message on the task always is (ADR 0269).
2. **While a request is open, naming any other message stays refused.** The
   worker may have meant the request and named the wrong message. Sent as an
   ordinary message, it would leave the request unanswered while the worker
   believed it had answered it. "Open" is ADR 0066's current, unanswered request
   to this worker on a task in Review, unless a newer question it has answered
   released it (ADR 0297).
3. **Unchanged:**
   - An exact repeat of a saved answer returns that answer.
   - A different text naming an answered request is refused, as ADR 0066 has
     it.
   - An id that is not Queen's message to this worker on this task is refused.
   - Another worker's answer is refused, except the managed Scout answering the
     second opinion Queen asked of it (ADR 0028).

## Consequences

- A worker who names a GO, a superseded request or an unlinked old request sends
  one message, not a refused call and a resend.
- The answer's result is the ordinary message's. It does not say the id was set
  aside, because nothing waited on that id.
- No schema or protocol change. The tool description says which ids are sent as
  ordinary messages.
