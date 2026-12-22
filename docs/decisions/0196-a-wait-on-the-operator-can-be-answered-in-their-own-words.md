# 0196 — A wait on the operator can be answered in their own words

- Status: Proposed. It adds a third answer beside Done and Open the task, so it
  takes effect when it merges after review.
- Date: 2026-12-04
- Asked for by: the operator, on 2026-12-04, looking at a Waiting on you item
  that asked them to sign in somewhere. They did not want to press Done; they
  wanted to tell the worker to drive a browser itself, and the card offered
  only Done or Open the task.
- Amends: ADR 0119, Decision 3. An `operator_action` wait now has three
  answers: Done, an answer in the operator's own words, and Open the task.
  Decision 4 is unchanged: an answered wait comes back exactly as a done one
  does.

## Context

ADR 0119 gave a wait on the operator one answer, Done, because it was built
for things only the operator can do: sign in, approve, plug something in.
Done records that they did it, and the task goes back to its worker.

Many of these waits ask for words, not an act. On this Hive, 113 of the 319
`operator_action` waits recorded ask the operator to say, tell or answer
something, or carry a question mark. And the operator does not always want
to do the thing asked. The case that raised this asked them to connect a
browser extension and sign in; they wanted the worker to do the browsing
itself.

There were two ways to say that, and both were wrong:

- **Press Done.** The history then says they did something they did not, and
  the worker goes on as if they had.
- **Type into the worker's terminal.** Nothing records it, the worker may be
  busy with other work, and it is lost when that conversation is compacted.

## Decision

### 1. A wait on the operator takes an answer in their words

Each Waiting on you item has **Answer instead** beside Done. It opens a box,
"Tell the worker what to do instead", with **Send this instead** and
**Cancel**.

- The answer goes to `POST /api/v1/tasks/{id}/wait-answer` as `{ "answer" }`,
  with the operator's token, like Done.
- It is trimmed, and must then be 1 to 4,000 characters. Anything else is a
  422 `invalid_operator_wait_answer`, and the wait stays owed. A task with no
  wait on the operator is a 404.
- A failed send keeps the words in the box and says why. Cancel keeps them
  too, so reopening the box does not lose what was typed.

### 2. An answer clears the wait as Done does

The answer sets `done_at` as Done does, so everything in ADR 0119 Decision 4
holds unchanged:

- the task goes from Blocked to Ready for its worker, and the brief is
  re-armed behind its current work, interrupting nothing;
- a wait parked from Awaiting Release goes back to Awaiting Release.

### 3. The record says it was an answer, not Done

The answer is kept on the wait, in `task_waits.answer` (schema 237). A check
allows it only on an `operator_action` wait that has been cleared, and only at
1 to 4,000 characters, so Done and an answer cannot be confused in storage.

The history line the operator is credited with reads:

| Answer | History line |
| --- | --- |
| Done | `Done: <what was needed>` |
| Words | `Answered in their own words instead of doing it: <what was needed>`, then `Their answer: <answer>` on the next line |

### 4. The worker is told what was said

The task comes back with the system's note, and the brief its worker is handed
quotes the answer.

- **The note.** Done reads, as before, "Came back by itself: the operator
  pressed Done on "<needs>"." An answer reads "Came back by itself: instead of
  pressing Done on "<needs>", the operator answered in their own words:
  "<answer>". Go on from their answer."
- **The brief.** It carries the answer to the most recent wait on the operator
  that was cleared. When that wait was cleared with Done, nothing is quoted,
  so an old answer is never repeated past a later Done.

An answer longer than 600 characters is not quoted in either. A transition
note is capped at 4,000 bytes, and a note over the cap would leave the task
held instead of returned; the brief is one terminal line. Both then point to
the history line, which holds the whole answer:

- the note says the answer is the history line just before it;
- the brief says to read it in `swarm_read_task_history` before going on.

The brief passes the answer through the same filter as the operator's
instruction, so control characters cannot reach the terminal.

No tool description changes. The note and the brief are where the worker
learns what the operator said.

## Alternatives considered

- **Done with a note.** One box beside Done that adds a note. Rejected: the
  history would still say Done, which is the thing the operator objected to.
- **Turn the wait into a decision request.** A decision is the worker asking
  for a ruling between options. Here the operator is declining what they were
  asked to do and saying what to do instead. That is an answer to the wait.
- **Deliver the answer straight to the worker's terminal.** Rejected for the
  reasons in Context, and because ADR 0119 Decision 4 already has the path
  that waits behind current work and survives a restart.

## Consequences

- Schema 237 adds one nullable column. No existing row changes.
- The Needs you card has a third control on every item.
- An answer the worker cannot act on (for example "do it yourself" when it has
  no way to) comes back to the operator the usual way: the worker blocks
  again with a new wait that says so.

## Not covered

- **Waits on Queen, on an outside party, or until a time.** Only a wait on the
  operator takes an answer. Queen answers hers by message (ADR 0166).
- **Screenshots with the answer.** ADR 0174 lets an answer to a decision carry
  them. An answer to a wait carried text only until ADR 0335.
