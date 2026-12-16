# 0306 — A card run in the background is over when its task ends

- Status: Accepted
- Date: 2026-12-16
- Decided by: Swarm Next, on the follow-up Swarm filed when ADR 0294's check
  failed. No operator ruling was asked. The operator's rule from ADR 0289
  stands; this changes how Swarm learns that a run has ended.
- Amends: ADR 0294, its "Not done" on commands run in the background.

## Context

ADR 0294's check read the card runs of three days on one Hive, from the
worker engine update that carried it. Of 221 runs, 52% were seen over within
two minutes of starting, against the 80% it asked for. The API's log tells
the two ways a run is seen over apart:

- 123 runs were reported by the grant mod when their call came back. 90% of
  those were over within two minutes, and all of them within ten.
- 86 runs, 39% of all, waited for their worker's next rest. Only 2 were over
  within two minutes. 28 waited more than an hour.

All 86 were script cards: run scripts, swaps and releases. Workers' own notes
say they run long cards in the background on purpose, for example a removal
run that kept going for hours. ADR 0294 left those to the resting rule,
because the call returns while the command runs on.

A probe on Claude Code 2.1.350 showed how such a command's end reaches the
worker. A Bash call moved to the background returns a result naming its
background task. When that task ends, the engine raises a prompt of its own,
`prompt.submit` with the origin `task-notification`. Its text names the task,
how it ended, and the call that started it. A hook cannot set that origin, so
a person typing the same words does not raise it.

## Decision

1. **The mod keeps a card sent to the background.** When a card's call
   returns naming a background task, the mod keeps the card by that task.
2. **The task's end ends the run.** When a `task-notification` prompt says
   that task completed, failed or was killed, the mod tells Swarm through
   `provider-run-over`, as ADR 0294 does for a call that came back.
   Swarm's side is unchanged: only that worker's own open run, never before
   it started.
3. **Nothing else counts.** Another task's end, typed text naming the task,
   and a notification that names no end tell nothing. A run is told over
   once.
4. **The rest keeps ADR 0289's rule**: a result the mod cannot read, a merge
   card, a worker whose engine is older than this change, and a session that
   restarted while its card ran in the background. Those are over at the
   worker's next rest, or when the session ends.
5. **The list's note says so.**

## Consequences

- A card run in the background is listed as over when its end reaches its
  worker. That is at the worker's next step, or at once if it is resting,
  rather than at its next rest with nothing in the background.
- The change is in the worker engine. It applies to a worker once the engine
  update has installed and that worker has restarted.
- The mod reads a notification's text as the engine writes it. If a later
  engine writes it otherwise, nothing is told, and the run waits for a rest
  as before. It never ends a run early.

## Not done

- A script that detaches from its shell, as in ADR 0289.

## Evidence

- `the_grant_mod_tells_swarm_when_a_background_card_ends`: the real mod, in
  node. The card's task ending tells Swarm once, naming the card. Another
  task's end, a person's typed text, a status that is no end, and the same
  end again tell nothing.
- Three ablations each fail that test: without the report, without the
  origin check, and without the status check.
- The mod type-checks in strict mode against the engine's types, and a wrong
  origin kind fails that check.
- A live probe: the mod Swarm writes, run in `claude -p` on 2.1.350 with a
  stand-in helper. A card in the background and one in the foreground were
  both told over. The mod on main told only the foreground one.
- **Not proven:** no worker on this Hive runs the new engine yet.
