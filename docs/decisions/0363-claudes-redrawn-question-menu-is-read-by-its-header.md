# 0363 — Claude's redrawn question menu is read by its header

- Status: Accepted
- Date: 2027-01-01
- Decided by: Swarm's own worker, on the operator's report the same day: "A
  number of times I answer questions on a card, the terminal is still stuck in
  an askuser prompt and I have to ESC to cancel the questions and tell it that I
  answered on the card."
- Restores ADR 0134 and ADR 0307. What counts as the card's own question does
  not change.

## Context

Swarm closes a worker's terminal question when the operator answers its card,
and knows that question by reading the menu on the screen. Claude Code 2.1.358
draws that menu differently:

- its bottom line no longer starts "Enter to select", and drops hints from the
  front as the terminal narrows, down to "esc to cancel";
- a question that fits on one row has no `│` border;
- the "Chat about this" row and the rule above it are gone;
- it has a header, "Ask · Jar", or a tab for each of several questions.

Swarm found no menu on any screen, so it closed none. Nothing said so: a menu
that cannot be read looked the same as no menu. In the seven days before the
report, nine cards were answered while the same question, in the same words,
stood open in the terminal.

## Decision

1. **The menu is known by its "Ask" header under the lowest rule, with "esc to
   cancel" as the last row.** Claude's other dialogs end the same way and have
   no such header, so Swarm never presses Esc on one. A header that has scrolled
   off the screen reads as no menu.
2. **The match stays exact,** as ADR 0134 and ADR 0307 set it: the card's
   question word for word or, for a card of buttons, exactly its buttons.
3. **The older drawing is still read,** because a Hive may run an older Claude
   Code. That reader goes once none does.
4. **A question Swarm cannot read is logged.** When Claude reports that it is
   asking and no menu can be read, Swarm warns once for each waiting answer. The
   next redraw shows in the log on its first day.

## Consequences

- A worker that asks something different in its terminal than on its card still
  waits there for the operator.
- The permission banner for a card's own question is hidden again (ADR 0307).
- The reader is part of the worker engine's sources, so the engine's build id
  changes. Closing a question runs in the app, so it works from a reload.

## Evidence

The menu was drawn by Claude Code 2.1.358 in a throwaway session at 120, 48 and
30 columns, with one question, two questions and a pick-several question, and
on a 14-row screen. Swarm's reader matched each to its own question and to no
reworded one. One Esc closed the real menu.
