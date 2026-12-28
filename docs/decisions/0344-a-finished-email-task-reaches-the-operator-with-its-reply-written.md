# 0344 — A finished email task reaches the operator with its reply written

- Status: Accepted
- Date: 2026-12-28
- Decided by: The operator, shown a card that said "No reply has been written":
  "I shouldn't have to do it, there should be a reply generated for me when I
  see the card". Swarm's owner in this repository chose how.

## Context

A worker is asked to write the reply as it hands an email task off, and most do.
When one does not, nobody was asked again, and the card offered the operator an
empty box. On the task that raised this, Queen's note said no reply was to be
*sent* from the task, and the worker took it to mean none was to be written.

## Decision

1. **Swarm writes a missing reply itself.** Two minutes after an email task
   completes with none, it writes one from the original message and the work's
   report, in the same bounded turn "Ask Claude" uses, and saves it as a draft.
   It never sends one.
2. **The card and the phone wait for it**, for at most ten minutes after the
   task completes. The wait is read from the clock, so a writer that never runs
   delays the card and cannot hide it.
3. **After three failed tries the card shows at once** and says why.
4. **A reply somebody wrote, or an email closed without one, is left alone**,
   including when that happens while Swarm is writing.

## Consequences

- A worker told not to write a reply still gets one drafted for the operator,
  who may press "Don't send".
- The task's log says when Swarm wrote the draft.
- No schema change. A restart starts the count of tries again.
