# 0323 — An answer its worker read or used is not typed as new

- Status: Accepted
- Date: 2026-12-19
- Asked for by: a worker's report that two grants it had already used were
  given to it again. Queen routed it to be built.
- Extends: ADR 0271 (reading a message on its task delivers it) to answered
  cards.
- Amends: ADR 0129 (an approved command runs once), in what the worker is told.

## Context

The answer to a card waits until its worker's terminal rests, as a message
does. A worker that is still working reads the card itself with
`swarm_list_decisions`, finds its command granted, and runs it. Nothing recorded
that it had been told. Once it rested, Swarm typed the same answer: "you may now
run this exact command".

The report took this for a second delivery. It was the first: both records show
one attempt, 35 and 26 minutes after the command had started.

Measured on one Hive over seven days to 2026-12-19:

- 864 grants were used. 181 of them were typed after their command had started,
  and 119 of those after it had finished.
- The typed line came a median of 8 minutes after the command started, and at
  most 5 hours 52 minutes.

No grant ran twice. A grant is spent as its command starts, so a second run goes
through the worker's ordinary permission checks. The harm is a wasted turn, and
a worker that has lost its context being told to run a production release again.

## Decision

1. **A worker's own full read of its answered card delivers the answer.** Swarm
   records the time and the session, and does not type it. The limits are those
   of ADR 0271: only the worker that filed the card, in its running session, on
   Claude Code, in a reply short enough to reach it whole, and only while the
   answer is still queued.
2. **The reply says so in `read_now`,** and says what the typed line would have
   said: whether the command may run, and whether images came with the answer.
3. **Finding the card in the index delivers nothing.** The index leaves out the
   note and the answers, so its reader has not been told them.
4. **An answer typed after its command started says the grant is used,** and
   when. It is the same answer arriving late, so the worker is told not to run
   the command again. It is still typed, because its note may be unread.

## Limits

- An answer being typed at the moment of the read keeps its own outcome, so it
  may still be typed. Decision 4 covers it.
- A grant whose session ended before it was used is still typed to the next
  session as one it may use. The permission check refuses it. Not changed here.

## Verification

- In the store: an answer its worker read is not typed and one it did not read
  is; another worker, Queen, and a session that is not open deliver nothing; an
  answer claimed after its command started carries the grant as used, with the
  time.
- Through the tool: the index and Queen's read deliver nothing; the worker's
  first full read says the command may run and that nothing will be typed; its
  second says nothing.
- Not yet observed on a Hive. What to read there: grants whose answer was typed
  (`decision_deliveries.attempts` above 0) after the command started
  (`decision_command_grants.consumed_at`), against those a read delivered
  (`attempts` 0).
