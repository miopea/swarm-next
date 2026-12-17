# 0309 — An amendment to Active work is sent to its worker

- Status: Accepted
- Date: 2026-12-17
- Decided by: Swarm's own worker, on a task Queen routed after a worker built
  for 45 minutes without her amendment. No operator ruling was asked for: the
  change adds a delivery and takes nothing away.
- Amends: how an amendment reaches a worker. Only `swarm_list_tasks` and
  `swarm_read_task_history` showed one.
- Leaves alone:
  - what an amendment may say: it still cannot change scope or acceptance;
  - ADR 0305, how a message reaches a busy worker;
  - ADR 0180 and ADR 0308, when Swarm's reminder and nudge are cancelled.

## Context

An amendment travels beside its task. A worker reads it when it lists its
tasks, which a brief tells it to do, or when it reads the task's history.
Nothing else showed it to the worker.

A worker already Active on the task has no reason to list again. On
2026-12-17:

- A platform worker's task went Active at 04:10:25Z.
- Queen amended it at 04:23:14Z. The amendment set the contract another worker
  was building its client against.
- The worker handed in at 05:08:50Z without what the amendment asked for.
- It learned of the amendment from Queen's reply to the handoff, and went back
  to Active at 05:10:49Z: "Queen's amendment …, which I missed".

In the seven days before, 18 amendments were written by someone other than the
assignee on tasks Swarm had already started.

## Decision

1. **Someone else's amendment to an Active task is sent to its worker.** When
   the amendment's author is not the task's assignee, and the task is Active,
   Swarm sends the worker a message on the task in the amendment's own
   transaction.
   - The message says who amended the task, and that an amendment says what is
     true but cannot change scope or what done means, and authorises nothing.
   - It carries the amendment. One too long for a message is cut at a
     character, and says the whole of it is on the task.
2. **Only Active work.** A Ready or Blocked task is briefed again before its
   worker goes on, and the brief has the worker list its tasks, amendments
   included. A draft or unassigned task has no worker to tell. The assignee's
   own amendment is not sent back to it.
3. **It arrives like any message about the worker's own task.** A busy worker
   reads it after its next tool calls (ADR 0305).
4. **A relay is kept until its task closes.** The delivery pass cancels
   Swarm's other messages once their task leaves the state they are about. A
   relay still matters after a handoff, because the handoff may be missing
   what it asks for. `task_amendment_relays` records which message carried
   which amendment, and the delivery pass leaves those alone until the task is
   completed or abandoned.
5. **A full message queue does not refuse the amendment.** The amendment is on
   the task either way, and Queen's attention list already shows a full queue.

## Consequences

- A worker hears of a correction while it can still act on it.
- The amendment on the task still governs. The message is a copy, and says so.
- Schema 274 adds `task_amendment_relays`.

## Not done

- A relay does not hold automatic settlement, as Queen's messages do. Swarm's
  messages never have, and Queen, who wrote the amendment, reviews the handoff.
- An amendment to work in Review or Awaiting release is not sent. Queen answers
  those on the task.

## Evidence

- `amendment_relays` tests:
  - an amendment by someone else to an Active task queues one message to its
    worker, and the delivery pass keeps it;
  - the worker's own amendment, and one on a draft, a Ready or a Blocked task,
    queue none;
  - a relay is still delivered after a handoff, and cancelled once the task is
    abandoned;
  - an amendment too long for one message is cut at a character.
- Ablations: without the call that sends it, two tests failed. Without the
  delivery pass's exception, the same two failed. Restored, all passed.
- The whole store crate passed (1,573 tests), as did the API's tests that amend
  a task.

## Not proven

- A relay delivered to a live worker has not been seen. It needs a reload and
  an amendment to someone's Active task.
