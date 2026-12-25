# 0340 — A later switchboard message reaches its task and Queen

- Status: Accepted
- Date: 2026-12-25
- Decided by: Queen, who routed task 01a2ae1b-eb6a-7b41-8e11-f683788e272f with
  its done line.
- Builds on: ADR 0338 and ADR 0339.
- Amends: ADR 0180. Swarm wrote only to workers. It now writes to Queen for
  this one thing.

## Context

Swarm filed a switchboard task once and never looked at its thread again. The
answer to a question Queen asked there, or a result its sender sent back, was
shown nowhere. A note alone would not have been enough: a note on work a worker
holds, or on a closed task, is on nobody's list.

## Decision

1. **Each later message becomes one note on its task**, words included, whether
   the task is open or closed here.
2. **Queen gets one message for it**, from Swarm. It says what happened and
   where the words are. It does not carry them: they are another agent's, and a
   message is typed into Queen's terminal. When the task is closed here, it says
   that work asked for needs a new task. A bare acceptance is noted only.
3. **Once, by the message's place in its conversation**, kept with the task in
   the same transaction as the note and Queen's message.
4. **A conversation is read whole, and marked read only up to what was read.**
   One conversation holds every task between two agents, and a mark covers all
   of it, so a mark set for one task could pass a message on another.
5. **A message whose task is not filed yet waits for it**, unless that task
   ended before it could be filed.

## Consequences

- Schema 285: `task_messages` lets Swarm write to Queen, and `task_intake` keeps
  how far the thread was read.
- Nothing starts and nothing is answered because of a message.
- Talk in a conversation that is about no task was marked read and not shown.
  ADR 0341 puts it in front of Queen.
