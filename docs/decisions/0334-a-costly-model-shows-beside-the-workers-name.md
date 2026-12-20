# ADR 0334: A costly model shows beside the worker's name

Status: Accepted, 2026-12-20. Builds on ADR 0116 (the worker model) and ADR
0330 (keeping a worker out of shared work).

A running worker whose latest reply came from a costly model shows that model
in brackets after its name, as in "Petal 2 (Fable 5.2)". It shows on its card in
the worker rail, on its row in the phone's worker switcher, and in the terminal
header when that worker is open.

## Swarm could not say which workers run a costlier model

The operator runs some workers on a costlier model for one job. They asked to
see which ones at a glance, with the model beside the name.

Swarm's worker model (ADR 0116) cannot answer this. It is one setting for the
whole Hive, and it is the model a worker starts with. The operator moves a
worker to a costlier model with `/model` inside its running session. Every
worker on this Hive had started on the default and recorded nothing else, while
five of them were replying on Fable.

The worker's own transcript does know. Every assistant line Claude writes names
the model that wrote it, and the usage panel already reads those lines to price
them.

## Decision

1. **The roster carries `reply_model`.** For a running Claude worker this is the
   model named on the latest assistant line of the conversation Swarm has for
   it, as Claude names it (`claude-fable-5-2`). Lines Claude makes up itself
   (`<synthetic>`) and a subagent's replies (`isSidechain`) do not count.

2. **It is read where it is cheap.** The roster is built on every control-room
   poll. The first read of a transcript starts 512 KiB from its end, and after
   that only the bytes added since are read. The cursor is kept in memory, and
   a restarted API reads the tails again. A half-written line waits until it
   ends. A transcript is opened without following a link and never as a pipe,
   as the conversation check opens it.

3. **Only a running worker has one.** A sleeping worker runs no model, and the
   one its last session ended on is no promise about its next start. So it
   shows nothing, rather than a model it may not run.

4. **Only a costly model is shown.** Fable is shown. Opus is the everyday model
   on this Hive, and Sonnet and Haiku cost less, so they show nothing. This
   keeps the label a warning, not a column every worker fills. The rule is one
   list in the web app (`COSTLY_FAMILIES`), so adding Opus is a one-line change.

5. **The phone's header button is left alone.** The operator ruled that row down
   to the name and Work here. The switcher it opens shows the model on each row
   instead.

6. **The name is never cut to make room.** In a rail too narrow for both, the
   model drops under the name instead of cutting the name to "Pet…".

## Consequences

- A switch with `/model` shows after the worker's next reply, not at once.
- A worker whose conversation Swarm no longer has pinned is read from the
  conversation it has. If that is not the one the worker is in, the model can be
  stale until Swarm records the new one.
- After more than 512 KiB of output with no reply, a freshly started API finds
  no model for that worker until its next reply. One that followed the
  transcript keeps the model it saw.
