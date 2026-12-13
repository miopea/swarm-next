# 0290 — Swarm sends a card it left unsent in a worker's prompt

- Status: Accepted
- Date: 2026-12-13
- Decided by: the operator, reporting on 2026-12-13 that they had to press
  Enter on a couple of messages Swarm had typed into a worker's terminal. The
  task they filed asks that a message Swarm has already pasted is never left
  unsent because control changed before its Enter.
- Amends: ADR 0173. Its recovery of unconfirmed task-message writes now also
  covers command and decision card deliveries.

## Context

Swarm delivers a card's answer by pasting it into the worker's prompt and then
pressing Enter about a second later, once the paste has rendered. The
operator's view can take control of the terminal in that second (ADR 0062).
The engine then refuses the Enter as the operator's, the delivery ends
uncertain, and the answer stays typed in the prompt.

Swarm's journal shows this twice on 2026-12-13, both with Queen's grant of a
command card: at 15:15Z and 16:42Z. The operator pressed Enter both times.

ADR 0173 already finds a task message left like this and presses Enter on it.
Nothing did that for a card. An uncertain card delivery stays uncertain until
its session ends, and the text in the prompt holds up every later delivery to
that terminal.

ADR 0062 forbids writing an unconfirmed payload again, since a second copy
could repeat or merge instructions. Pressing Enter on text already in the
prompt is not a second write.

## Decision

**Each coordination pass reads the prompt of every terminal holding an
uncertain card delivery, and sends the card if its own text is waiting
there.** The checks are ADR 0173's:

- the session is still running;
- the operator is not using the terminal;
- automation is allowed;
- the provider is resting;
- the card's marked paste is whole in the prompt, with nothing typed after it.

When all of them hold, Swarm presses Enter once, records the card as
delivered, and clears its hold. An empty prompt, or one holding anyone else's
text, writes nothing, and the card stays uncertain as before.

The prompt read and the Enter press are one implementation, shared with the
task-message recovery.

## Consequences

- A card the operator's view stranded goes out once they leave the terminal,
  with no Enter from them. While their view holds the terminal, the text waits,
  marked "[Swarm delivery <id>]", for their Enter or for them to leave.
- A card is never pasted a second time. One whose text is not in the prompt
  stays uncertain, as it was.

## What it was weighed against

- **Waiting out the hold inside the delivery and pressing Enter then.** That
  would hold the delivery pass for as long as the operator stays in the
  terminal. A later pass that reads the prompt waits for nothing.
- **Telling the operator in their terminal that Swarm's text waits for their
  Enter.** The marked lead already names it as Swarm's delivery. A notice would
  only add a step the recovery now takes for them.

## Removal condition

When the engine takes a paste and its Enter as one write, which the operator's
view cannot split, this recovery has nothing left to find.
