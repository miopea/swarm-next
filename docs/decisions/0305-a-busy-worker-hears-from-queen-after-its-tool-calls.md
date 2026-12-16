# 0305 — A busy worker hears from Queen after its tool calls, not when it next rests

- Status: Accepted
- Date: 2026-12-16
- Decided by: the operator, in a worker's session on 2026-12-16. They asked
  for it after seeing how long messages wait for busy workers, discussed the
  danger of pulling a worker off its work, and chose "Heads-up only
  (Recommended)" for messages about a worker's other tasks.
- Amends: ADR 0067, a task message goes only to a terminal at rest.
- Leaves alone:
  - ADR 0067's hold on a message about a worker's other task while another
    task is Active;
  - ADR 0149, the answer to handed-off work is not held;
  - Queen's own deliveries;
  - ADR 0157, how the API drives an older engine.

## Context

Swarm types a task message into a worker's terminal only when the engine
sees the terminal at rest. A busy terminal answers `ProviderBusy`, and the
message goes back to the queue for the next pass. Typing into a busy
terminal is not safe: Claude may be showing a permission prompt, and the
typed text could answer it (ADR 0067).

Under load a worker's turn runs for an hour or more. Measured over the three
hours to 17:49Z on 2026-12-16, using each worker's Active spans from the
task activity:

| While the worker was | Messages | Average wait | Longest |
| --- | --- | --- | --- |
| Working the task the message is about | 33 | 4.4 min | 21.7 min |
| Working another task | 46 | 17.1 min | 109.3 min |
| Not on an Active task | 33 | 12.4 min | 134.2 min |

Messages to Queen arrive in about a minute, because her terminal
rests between review runs.

The first row waits only for the turn to end. Two rulings Queen sent a
platform worker about the task it was building waited 16 and 18 minutes,
while it went on building on what it knew.

The second row is mostly ADR 0067's other rule: a message about one of a
worker's other tasks is held while it has a task Active, so it does not
switch mid-task. ADR 0149 already exempts handed-off work, because a go
held behind other work waited 186 minutes.

Claude Code runs a hook after every batch of tool calls (`PostToolBatch`).
Swarm already installs one for every Claude worker, to capture interviews.
What a hook prints as `additionalContext` is attached to the tool result
the model reads next.

## Decision

1. **The engine holds what it cannot type.** When the API asks the engine to
   write a task message and the terminal is busy (`ProviderBusy`), an engine
   that speaks protocol 20 holds the text for that session instead of
   refusing it. Nothing is typed.
2. **The worker's next batch takes it.** The after-batch hook asks the
   engine for held text and prints it as `additionalContext`. The worker reads
   it with the result of the tool calls it just made. Held text is at most
   8,000 characters, because Claude shows longer hook output only as a saved
   file with its start. Messages that do not fit wait for rest, as today.
3. **Only the worker's own batch.** A batch that carries `agent_id` is a
   subagent's, and its hook takes nothing. Handed to a subagent, a message
   would never reach the worker.
4. **What goes in full is what would be typed at rest.** A message about the
   worker's Active task, or about work it has handed off (ADR 0149), under the
   same claim and the same checks just before writing. Nothing new becomes
   deliverable: the operator being engaged in the terminal still holds every
   message.
5. **A message held behind other work gets a heads-up, not its text.** The
   hook prints one line naming the task, who wrote, and that the message waits
   for the worker to finish or set aside its Active task. The message itself
   stays queued and is typed at the break, as today. Each held message is named
   once. Reading it in the task history delivers it, as before (ADR 0271).
6. **Held text arrives with one instruction.** Finish the step you are on,
   then act on this, unless it changes what you are doing now.
7. **Exactly once.** The engine settles held text one way only: taken by the
   hook, or withdrawn by the API. Each delivery pass first ends every hold the
   last pass made: it withdraws what the hook has not taken and decides those
   messages again, typing them at rest or holding them again while the worker
   is busy. It types only what came back withdrawn. Taken is
   delivered, and the delivery records that it was handed over mid-turn. If
   the engine no longer knows the text (it restarted), the message is queued
   again and marked as possibly repeated, as for a write whose arrival could
   not be confirmed (ADR 0173).
8. **Failing hands nothing over.** If the engine does not answer within the
   hook's deadline, or speaks an older protocol, the hook prints nothing and
   its other work is unaffected. The text stays held until the API withdraws
   it, and the message goes at rest.
9. **Only engines that know.** The API asks an engine to hold text only when it
   speaks protocol 20. Older engines are driven as today (ADR 0157).

## Alternatives considered

- **Type into the busy terminal.** It would be the smallest change: Swarm
  already does it for a broadcast (`BusyPolicy::WriteThrough`), and Claude
  queues what is typed while it works. The API reads the screen first and
  does not write while a question or permission prompt is showing. But
  nothing closes the gap between that read and the Enter. A prompt that
  opens in between takes the Enter as its default answer, and nothing in the
  engine refuses the write at that moment. Broadcasts are rare. Swarm wrote
  112 task messages to workers in the three hours measured above.
- **A hook after every single tool call (`PostToolUse`).** It also works,
  and a probe proved it. It runs more often and needs a new hook entry. The
  after-batch hook already runs once per batch.
- **The hook asks the API directly.** The hook has no API credential, only
  its session's capability on the engine socket. Giving it one would put a
  worker's credential in every hook process.
- **Every message in full, any task.** The operator weighed it. It would
  cover the largest group of waits, but a worker could switch tasks halfway
  through a change in its one checkout. It could also put off a message that
  already counts as delivered and lose it to a long turn or a compaction. And
  it could work on a task the board does not show as Active.
- **Nothing for other tasks.** It keeps today's hold exactly. Only the
  first row of the table gets shorter.

## Consequences

- Queen's ruling reaches a busy worker after its current tool calls, before
  it builds further on what it knew.
- A worker learns that something waits on another task without being handed
  it. Switching stays a deliberate set-aside, which the board shows.
- `delivered` can now mean "taken by the worker's hook", with the time and
  session, beside "typed at rest". While held, a message reads as being
  delivered, for one pass at most.
- The change is in the engine. A Hive takes it through the worker engine
  update, which applies once every worker rests. Until then nothing changes.
- Codex workers have no such hook and are unchanged.

## Risks this build must cover

- **Taken and typed.** A held text must never also be typed. Withdraw and take
  are one decision in the engine, and the API types only after a withdraw.
- **A slower batch.** The hook already makes one round trip to the engine per
  batch. Taking held text adds one more, on the same local socket.
- **A held text the hook never takes.** The worker may finish its turn without
  another batch. The next pass withdraws it, and types it once the terminal
  is at rest.
- **The engine restarts with text held.** Recovery on the API side queues the
  message again as possibly repeated. It never assumes the text was taken.
- **A heads-up every batch.** A held message is named once. A second heads-up
  names only messages not yet named.

## Evidence

Probes on Claude Code 2.1.348, each one `claude -p` run with a stand-in hook:

- A `PostToolBatch` hook printing `additionalContext` reached the model. It
  quoted the text back as "hook context" attached to the tool result.
- A `PostToolUse` hook did the same.
- A subagent's batch carried `agent_id` and `agent_type`. The main agent's
  two batches carried neither.
- A `PostToolBatch` hook's `additionalContext` of 9,500 characters arrived
  whole. At 10,500 characters and at 28.5 KB, Claude saved it to a file and
  showed a preview without its end.
