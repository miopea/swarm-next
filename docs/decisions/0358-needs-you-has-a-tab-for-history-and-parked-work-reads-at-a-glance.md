# 0358 — Needs you has a tab for History, and Parked work reads at a glance

- Status: Accepted
- Date: 2026-12-31
- Decided by: the operator, 2026-12-31: "I uncheck history on the needs you and
  now and again it is coming back. Should need you history be its own tab. Also
  have a look at parked, that UI needs to be cleaned up and operator key items
  available with a quick scan. history, parked and activity need to explain what
  they are."
- Amends: ADR 0301, whose Show history control is gone; its search is History's.

## Context

Show history turned itself on. A card opened from a link or a notification was
remembered after it was shown, so each return to the page opened it again. Once
answered, it was a settled card, and showing it meant turning history on.

Parked listed every item in full: a title, a line of facts and two lines of what
a worker wrote, in board order. With 68 of them nothing stood out.

## Decision

1. **History is a tab** beside Parked and Activity, with its own search over all
   settled requests. Needs you lists only what waits.
2. **A card is opened once.** The page forgets the one asked for as soon as it is
   shown. A link to a settled request opens History.
3. **Parked is one line each**, grouped by when it comes back: the next 24 hours,
   7 days, 30 days, later. The line has the day, the title, the worker and whom
   it waits for. What the worker wrote, and Open task, unfold under it.
4. **Three filters pick out what matters to the operator:** back within a day,
   high priority, and Mentions you. The last is literal: what the task waits for
   says "the operator". It marks where to look and claims nothing is owed; what
   is owed is in Needs you (ADR 0119).
5. **Parked, History and Activity each say what they are** in a sentence at the
   top, and that nothing there waits for the operator.

## Consequences

- A search on Needs you no longer finds answered requests; it says they are in
  History.
- Web only. No migration.
