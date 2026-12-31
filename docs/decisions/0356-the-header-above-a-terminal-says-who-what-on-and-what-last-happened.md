# 0356 — The header above a terminal says who, what on, and what last happened

- Status: Accepted
- Date: 2026-12-31
- Decided by: the operator, 2026-12-31. They asked for "a bit of a rethink" of
  the desktop header: "Tools up there that are rarely used, potential reorg,
  what should be showing and clear". From mock-ups they liked "the rarely used
  tools behind a hamburger menu", refused a full-width task title as "just too
  much use of the space", asked to "break this into 3 sections", and answered
  "Yes, let's try that" to Worker, Working on and Latest.
- Amends: ADR 0334, for this header only. It names whatever model the worker
  replies with. The worker list keeps showing only the costly ones.

## Context

The header and the strip below it took 146 px. They held the worker's name, a
row of chips that wrapped, "Persistent terminal", "Connected", "At Hive", and a
row of buttons. Little of it changed or was used: 32 messages to every worker
since September, and two problem reports ever. Nothing said what the worker had
last done, which was readable only on its task.

## Decision

1. **Three sections side by side.**
   - **Worker:** name, model, state, branch and files changed.
   - **Working on:** the Active task on two lines at most, then the next one.
     With nothing Active the label changes, so a waiting task never reads as
     being worked on.
   - **Latest:** the last update the worker wrote and its age, then how many
     tasks finished today, wait, and are not live yet. A count of none is left
     out. The ids, commit numbers and links a worker cites are left out of the
     line; its hover and the task keep the whole note.
2. **A question takes Latest over** until it is answered, with Answer. So does
   another device holding the worker, with Work here.
3. **What is normal is not said.** A lost connection, Night Watch and an
   unconfirmed briefing show only while they are true.
4. **Rarely used tools are in one menu:** Redraw terminal, Session details,
   Refresh everything, Tell every worker, Report a problem, and the theme. Find
   keeps its button.
   *Amended 2026-12-31, by the operator after using it: "now that we have a
   hamburger menu more [can] go there, including settings. any other tools that
   are useful with a menu so we don't have to drill down in the same way."* The
   menu has three groups. The worker's: its tasks, its settings (its own form,
   already open), a shell, redraw, session details, and sleep. Swarm's: a new
   task, what's new and Lock join the ones above. Settings: every page.
   *Amended again 2026-12-31, by the operator on seeing three groups at once:
   "main items in there and then a > to a next set of items for settings ...
   Then we can pull settings from the left [navigation] to save space. the IA of
   this isn't great."* The menu is short. The worker, Settings and Help each open
   a side menu, by pointing, pressing or the arrow keys, and no side menu opens
   another. Settings has left a desktop's navigation, and shows there only while
   the operator is in it, above its list of pages. Queues and Apiary, reached
   from that list, are in its side menu too.
   *And Refresh everything has its own button again, beside quick navigation.
   The operator, 2026-12-31: "the refresh option should be easier to get to,
   that is a good way to fix a stuck shell."*
5. **The header is 124 px whatever it says.** The terminal takes what is left,
   so a header that grew would resize every worker's screen. The strip below is
   gone; what passes, such as a picture uploading, lies over the terminal. What
   lasts keeps a row: Queen's automation controls, a recovery note, and another
   view having control.
6. **Phones are unchanged.** They keep their switcher and their buttons.

## Consequences

- `GET /api/v1/workers/{id}/latest?since=` reads the last update and the count
  finished since the operator's midnight, from the activity log. It looks at a
  bounded number of the newest entries, so a worker silent for longer has no
  update to show. No migration.
- It is read when the worker changes and when tasks change, not on a timer.
- Queen's header is taller than the others by her controls' row.
