# 0310 — A worker's question at night goes to a card

- Status: Accepted
- Date: 2026-12-17
- Decided by: Swarm's own worker, on a task Queen routed after a worker's
  terminal question stood open for seven hours of night watch. The task asked
  for the question to go to a card, the task to wait on it, and the worker to
  take its next task.
- Builds on:
  - ADR 0275, under which a question is never answered for the operator;
  - ADR 0119 Decision 5, under which a card about a worker's own Active task
    blocks that task until the card is answered;
  - ADR 0308, which nudges a resting worker that has work.
- Leaves alone: questions by day, Queen's questions, and ADR 0307.

## Context

A worker that asks with `AskUserQuestion` waits at the dialog until someone
answers. Its task stays Active, so it takes no other work. It is not resting,
so ADR 0308 does not nudge it. ADR 0275 never answers a question no (its
Decision 2), because a question is the operator's to answer.

By day that is right. During night watch nobody answers. On 2026-12-17:

- A worker filed a card on its Active task at 04:40:20Z. The task stayed
  Active.
- 32 seconds later it asked the same thing in its terminal.
- The dialog stood open until 11:43:24Z, seven hours into the operator's
  night. The worker did nothing else meanwhile.

The operator does answer at the night's edges. From 2026-12-03 to the end of
night watch on 2026-12-17, 500 terminal questions were answered. 51 of the
answers came in the first two hours of night watch, and 13 in its last hour.
None came in between.

## Decision

1. **During night watch a worker's question is refused before it opens.**
   - The grant mod's `tool.call` hook on `AskUserQuestion` runs a new engine
     helper, `provider-night-question`.
   - The helper asks Swarm. Swarm answers with words while the operator's
     presence is night watch, and with nothing otherwise.
   - That presence is what every other night rule reads. It is night watch
     when the operator turned it on by hand, or when the schedule's hours have
     begun and the operator has not yet returned to Swarm on desktop that
     night.
2. **The question moves to a card. It is not answered, and nothing is refused
   for the operator.** The words tell the worker where it goes:
   - **Its own pending card on its Active task already asks.** Swarm moves the
     task to Blocked on that card in the same request, as filing the card
     without `keep_working` would have done. The task comes back by itself
     when the card is answered, and the worker takes its next task.
   - **It has an Active task and no card there.** It asks on a card with
     `swarm_request_decision`, without `keep_working`, which blocks the task.
     Then it takes its next task.
   - **It has no Active task.** It asks on a card and goes on with what it can
     do without the answer.

   Each time it is told not to ask in the terminal again that night.
3. **The refusal is at `tool.call`, before Claude's PreToolUse.** Measured
   with Claude Code 2.1.351:
   - A `tool.call` refusal fires no PreToolUse, and the model reads the
     refusal's words as written.
   - A `tool.check` refusal fires PreToolUse first.

   PreToolUse starts Swarm's capture of a terminal question. A captured
   question that never completes is reported to the operator as asked and
   never completed, which tells them to choose an option in a terminal where
   nothing is open.
4. **Otherwise the question opens as before.** That covers the day, Queen, a
   worker with no live session, and any time Swarm does not answer or cannot
   be reached. A question is refused only on Swarm's own word.

## Consequences

- **An operator back at their desk gets terminal questions again.** Returning
  to Swarm on desktop ends that night's watch, so questions open as by day.
- **An operator awake elsewhere answers on the card.** It sits in Needs you,
  where the terminal question showed before, and a phone does not end the
  watch. Their answer brings the task back to the worker. The worker has
  meanwhile taken other work, and comes back to this task when it is next
  free.
- **The question is refused at once, not after a wait.** A five-minute wait,
  as in ADR 0308, would keep the terminal for an operator awake away from
  their desk. But the wait opens the dialog, and closing it leaves the
  asked-and-never-completed report from Decision 3. The worker would also
  stand still for those minutes. Not taken.
- **The hook and the helper wait for the worker engine update.** Swarm's
  route works from the reload. An engine that asks before the reload gets no
  answer, and the question opens.
