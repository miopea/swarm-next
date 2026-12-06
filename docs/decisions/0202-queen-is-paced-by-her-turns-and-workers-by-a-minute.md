# 0202 — Queen is paced by her turns, and workers by a minute

- Status: Accepted
- Date: 2026-12-06
- Decided by: the operator, on 2026-12-06, agreeing to the pacing change in a
  dogfood and performance review: Queen's terminal gets no gap, a worker's gets
  sixty seconds, and one delivery per resting pause is kept.
- Amends:
  - ADR 0173, whose target was delivery "within one cooldown" of five minutes.
  - ADR 0140, which wakes the supervisor when a cooldown ends. It still does,
    for workers' terminals only.

## Context

Since 2026-09-02, coordination has not written to the same terminal twice
within five minutes. The operator had reported being flooded by a write at
every pause. The gap stopped the flood, and it applied to Queen like anyone
else.

Measured read-only on this Hive over the seven days to 2026-12-06:

- Workers' messages reached Queen at a median of 8.2 minutes and a 90th
  percentile of 28.6.
- On one busy afternoon, Queen's review waited 84 minutes. Each delivery to
  her restarted the gap, and something new was always ready to go first.
- Everything that waits on Queen waits on that gap: reviews, drafts to route,
  answers to Blocked workers and release goes.

The gap is no longer what stops the flood. Since 2026-10-23 a Claude session
reports its own turns: the hook that fires when Claude takes a prompt marks
the turn Working, and the turn ends when Claude stops. A delivery writes only
into an empty resting prompt, and it is accepted only once the turn it starts
is seen. So a terminal whose turns are reported takes one delivery per resting
pause, whatever the gap is. Two writes at one pause cannot happen.

Turn reports exist only for Claude Code. For another provider, only the screen
says when a turn ended.

## Decision

1. **Queen on Claude has no gap.** A delivery to her goes at her next resting
   pause. Her turn, which Claude reports, holds the next one until she rests.
2. **A Queen on another provider keeps a worker's gap**, because her turns are
   not reported.
3. **A worker's terminal is left alone for sixty seconds** after a delivery,
   down from five minutes. That spaces pauses that come close together, such
   as a worker answering one line and resting again.
4. **One delivery per resting pause is unchanged**, for everyone. A write
   still needs an empty resting prompt, and acceptance still waits for the
   turn it starts.
5. **Queen's review is no longer held back by a recent delivery.** The
   waiting reason that said so is removed, because nothing paces her now.
6. A stranded write, left unsent in a prompt, is sent once the recipient's
   gap has passed, as before. Queen on Claude has none, so a stranded write
   to her is sent on the next pass.

## Consequences

- Something waiting on Queen reaches her at her next pause, not up to five
  minutes later. The oldest item still goes first (ADR 0173).
- The supervisor still wakes when a worker's gap ends (ADR 0140). Queen on
  Claude sets no such wake, because nothing of hers is waiting on a timer.
- If Claude's hook fails to report a turn, the screen still shows Claude
  working ("esc to interrupt"), which reads as Active. The next delivery then
  waits for the pause the screen shows, and a write still needs an empty
  prompt.
- Tests cover Queen on Claude without a gap, a Codex Queen keeping it, a
  worker's sixty seconds, a stranded write on each side, and a Queen run held
  by her open turn and delivered at her next pause.
- No schema change and no domain change, so the worker engine build is
  unchanged.
