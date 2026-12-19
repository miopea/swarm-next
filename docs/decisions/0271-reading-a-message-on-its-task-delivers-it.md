# 0271 — Reading a message on its task delivers it

- Status: Accepted
- Date: 2026-12-12
- Decided by: Queen, who routed this work on the operator's standing aim: "we
  are still seeing friction at the transition points for tasks, so we need to
  make sure that works more smoothly".
- Amends: ADR 0067, where a message was delivered only by being typed.
- Extended by: ADR 0323, to the answer of a worker's own card.
- Builds on: ADR 0145 and ADR 0147 (how much of an answer reaches an agent),
  ADR 0173 (Swarm settles its own unconfirmed writes), ADR 0254 and ADR 0269 (a
  message that needs an answer moves the task to its worker).

## Context

A message between Queen and a worker waits until its recipient's terminal rests.
It is also readable at once on its task, with `swarm_read_task_history`, and the
briefs tell agents to look there. A busy agent does, and acts on what it finds.
Nothing recorded that it had. So when it rested, Swarm typed the same message to
it, and the agent spent a turn working out that the work was done.

Measured on one Hive over seven days:

- Queen: 4,017 messages typed, 546 of them already shown to her in a history
  reply. That is about 945,000 characters. Of 2,461 writes into her prompt, 175
  held nothing she had not read. The size limit in decision 4 leaves 521 of the
  546.
- One worker: 168 messages typed, 37 already read.
- 748 one-time approvals used by workers: 111 were typed to the worker after it
  had run the command they approved.

Only those two agents' own sessions were read, so there is no figure for what
the other workers had already seen.

## Decision

1. **A waiting message that a history read hands to its recipient is delivered
   by that read.** Swarm records the time and the session, as it does for a
   typed one, and "read in the task history" as how. It is then not typed.
2. **Only the recipient's own read counts**, in its running session. Queen
   reading what she wrote to a worker, a worker granted a look at the task, and
   the operator's pages deliver nothing.
3. **Only a message still waiting is recorded.** One being typed at that moment
   keeps its claim and its own outcome. So does one Swarm is sending again
   because its first write was never confirmed: that text may stand unsent in
   the prompt, and the second write is what sends it.
4. **Only a reply that reaches the agent whole counts.** Claude Code shows a
   preview of an answer past about 50,000 characters and saves the rest to a
   file. The limit is the 40,000 bytes ADR 0147 set for listings. Nobody has
   measured another provider's limit, so a read on one counts for nothing and
   its messages are typed as before.
5. **The reply says so**, in `read_now`: how many messages this read delivered,
   that they will not be typed, and whether one needs an answer. Nothing repeats
   them, so this is the agent's one prompt to act.
6. **Everything that follows a delivered message follows this one too.** The
   30-minute wait for a quiet worker starts at the read. A one-time approval is
   not affected: it is given with the message, not with its delivery.

## What was considered and left out

- **Counting it as read once the recipient answers on the task.** An answer does
  not say which messages its writer had seen, and a message sent a minute
  before it would be lost.
- **Dropping the message's text and typing a one-line reminder.** It still costs
  a turn, and still starts a run of Queen's.

## Limits

- **An agent's helper reads through the same connection.** If a helper reads the
  history, Swarm takes it for the agent. Of about 5,650 history reads in the two
  agents' sessions, one was a helper's. The message stays on the task, and one
  that needs an answer raises the quiet-worker alarm.
- **A reply lost on its way back** leaves a message recorded as delivered and
  not seen. The same two things find it.

## Consequences

- Queen's message on a task that then closes is no longer handed back to her as
  unread when its worker had read it.
- A message read in the middle of a run no longer changes the task again when it
  would have been typed, so a hold Queen recorded after reading it stays valid.
- No schema or protocol change. Tool list revision 70, wording only.

## Verification

- In the store: a message its worker read is not typed and one it did not read
  is; Queen's read of a worker's message counts; a read by another worker, by
  the sender or from a session that is not open does not; a message being typed,
  or sent again, keeps its own outcome.
- Through the tool: the first read says what it delivered and the second says
  nothing; Queen's read of her own message delivers nothing; a reply past the
  limit, and a read by a worker on another provider, leave the messages to be
  typed.
- Not yet observed on a Hive.
