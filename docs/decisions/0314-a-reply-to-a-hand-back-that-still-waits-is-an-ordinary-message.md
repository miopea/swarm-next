# 0314 — A reply to a hand-back that still waits is an ordinary message

- Status: Accepted
- Date: 2026-12-17
- Decided by: Swarm Next, on a failed Check of ADR 0299 on one Hive. No
  operator ruling was asked: the refused answer could only be sent again
  without the id, and this sends it the first time, as ADR 0299 does for the
  other such cases.
- Amends: ADR 0304, decision 1 ("A reply to a hand-back still Blocked is
  refused"), and ADR 0299, decision 1.

## Context

ADR 0299's Check read every worker message to Queen over the two days after
it reached a Hive: 1,571 of them. One said a `reply_to` answer had been
refused. Neither case ADR 0299 removed came back. The refusal was a new one,
added the next day by ADR 0304:

- Queen handed a review back to wait on another worker's release. The task
  went from Review to Blocked behind it.
- Forty minutes later its worker had news for her: part of the work was in
  production, and it could not record that deployment while the task was
  Blocked. It answered with the hand-back request's id.
- The store refused it. The refusal told the worker that the task comes back
  by itself, and that anything about the wait goes to Queen in a message that
  does not reply to the request. The worker sent the same words again without
  the id.

ADR 0304 refused that reply because the reply would bring the task back to
Review, and a task that still waits must not come back early. That reason
holds for the move. It does not hold for the words. The hand-back is not
settled by a reply here: the task re-entering Review settles it, as it did in
this case when the release shipped. So the refusal cost a second call and
kept nothing safe.

## Decision

1. **A `reply_to` that names the open hand-back of a task still Blocked behind
   other work goes to Queen as an ordinary message.** It answers nothing,
   moves nothing, and leaves the request owed. The task stays Blocked and
   comes back by itself, as ADR 0304 has it.
2. **The answer says so.** Its `hand_back` field tells the worker that the
   message does not answer the hand-back, that the task comes back to it when
   what it waits on finishes, and that it answers the hand-back then by moving
   the task back to Review. ADR 0299 sent its cases with no such line because
   nothing waited on those ids. Here something does: a worker who believed it
   had answered could otherwise leave the hand-back unanswered.
3. **Unchanged:** a reply to a hand-back on a task in Ready or Active answers
   it and brings the task back to Review (ADR 0304); one on a task in Review
   answers it (ADR 0066); the refusals ADR 0299 keeps still stand.

## Consequences

- A worker never needs a second call to tell Queen something about a task
  whose hand-back still waits.
- The store's refusal for this case is deleted, with its API error code.
- The tool description of `swarm_message_queen` names the case.
- No schema, protocol or engine change: a reload applies it.

## Evidence

Each test below was run with its change taken out, and failed at the
assertion named. The changes were then restored.

| Decision | Test | Change taken out | Failed at |
| --- | --- | --- | --- |
| 1 | `hand_back_waits::a_reply_to_a_hand_back_still_waiting_goes_as_an_ordinary_message_and_moves_nothing` | the ordinary message (refused again) | the send |
| 1 | `agent::a_reply_to_a_hand_back_that_still_waits_reaches_queen_and_says_it_answered_nothing` | the same | the send's `isError` |
| 2 | the same API test | the `hand_back` line | no `hand_back` in the answer |
