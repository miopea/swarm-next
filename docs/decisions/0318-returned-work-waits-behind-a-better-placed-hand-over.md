# 0318 — Returned work waits behind a better-placed hand-over

- Status: Accepted
- Date: 2026-12-18
- Asked for by: Swarm's own records, read while watching a shared
  repository's workers. Queen routed the draft to be built.
- Amends: ADR 0298 (work blocked while Active starts as it comes back).
- Relates to: ADR 0282 (a hand-over goes back to shared work once its worker
  starts something else), ADR 0287 (a hand-over starts when its brief
  arrives), ADR 0302 (returned work starts when its brief arrives).

## Context

Two passes decide what a free worker of a shared repository does next, and
they did not agree.

The hand-over pass gives a resting worker the best-placed shared task that
ranks ahead of the worker's own Ready work, and its history line says the
worker "will start it before its own Ready work". Its brief starts it on
arrival (ADR 0287).

When a task the worker blocked while Active comes back from its wait, ADR
0298 starts it at once if the worker has nothing else Active. A hand-over
that has not started yet is Ready, not Active, so it did not count. The
returned task started, and ADR 0282 then sent the hand-over back to shared
work, because its worker had started something else first.

From 2026-12-13 to 12-18, 32 hand-overs went back to shared work for that
reason. In 12 of them, all since 12-15, what started first was the same
worker's returned work. In the case that showed it, work marked broken for
people went back to the queue 8 seconds after it was handed over. Nobody
else was free, so it waited six and a half minutes for the worker to block
its own task.

Brief delivery already ranks by the ready order: a worker is briefed on its
best-placed Ready task first, and later briefs wait while it has Active work.

## Decision

1. **Returned work starts only when no fresh hand-over ranks ahead of it.**
   Before ADR 0298 starts a returned task, Swarm ranks the Ready work again,
   because the task has only just come back and has no place until then. If
   the same worker holds a hand-over it has not moved (the definition ADR
   0282 already uses), and that hand-over is placed ahead of the returned
   task, the returned task stays Ready with its brief queued.

2. **Then delivery decides, as it already does.** The hand-over's brief
   reaches the worker first and starts it (ADR 0287). The returned task's
   brief waits while the worker is Active, then starts it when it arrives
   (ADR 0302).

3. **Better-placed returned work still starts at once.** Where the returned
   task ranks ahead of the hand-over, ADR 0298 applies unchanged, and ADR
   0282 sends the hand-over to whoever is free.

## Consequences

- A hand-over's history line is true: the worker starts it before its own
  work, unless that work ranks ahead of it.
- A worker still in the turn that blocked its task may go on with it from
  Ready, the case ADR 0298 was made for. If it moves that task Active, the
  hand-over goes back to shared work as before. That is the worker's choice,
  and its own move says so on the board.
- One ranking is made per returned task that would start, which is a few a
  day.
- No schema change, no agent tool change and no worker engine change.

## What it was weighed against

- **Holding every returned task behind any better-placed Ready work of its
  worker.** That would change ADR 0298 for work the worker already holds,
  which this case does not need.
- **Keeping the hand-over with its worker however the returned work
  ranks.** Work that matters more would then wait behind work that matters
  less.
- **Also holding a start by a message on the returned task (ADR 0302).** A
  worker told about a task works it next. ADR 0302 measured that, so starting
  it there matches what the worker does.

## Removal condition

None.

## Check

Over 3 days of a development Hive: every 'unassigned' line "started other
work before it", and what started on the same worker between that task's
hand-over and its return. Pass when none of the tasks started that way is a
returned task ("Swarm started this as it came back") placed behind the
hand-over. An unseen case is dropped.
