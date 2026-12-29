# 0256 — The operator's two daily notices

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, who confirmed the Queen scope spec
  (`docs/specs/queen-scope.md`) as written on 2026-12-11. Its "What the
  operator sees" section asks for both notices; this ADR is part 4 of its
  "To build" list.
- Builds on: ADR 0209 (read-later notices), ADR 0247 (recorded orders and
  the Hive's morning), ADR 0249 (Queen's own limits), ADR 0250 (spare
  workers), ADR 0255 (one ask reaches the operator once).
- Amended by: ADR 0345. The two are one notice, and shorter.
- Amended by: ADR 0346. It has named sections and short lines.
- Amended by: ADR 0274. Queen's notice also lists what she did on the word of a
  worker the operator named.
- Amended by: ADR 0275. The list of what waited also has the prompts nobody
  answered, which Swarm answered no.
- Amended by: ADR 0281. It also has the parked work that an answer of the
  operator's put back in the queue.
- Amended by: ADR 0303. It also lists every release held, with what it waits
  for, its age and its reason.

## Context

The spec asks for two notices on the Notices page each morning:

- a list of what has waited on the operator a day or more, oldest first,
  with what each holds up, deciding nothing;
- a summary of what Queen did on her own: counts of grants, releases, wakes
  and routing, anything she undid and anything that failed, with the details
  left in task history.

It sets 07:00 New York as a default it did not ask about. Notices already
exist (ADR 0209): a title, a plain-text body, read and marked read on their
own page, never a wait. Nothing posted them on a schedule.

## Decision

1. **When.** Both notices fall due at the end of the Hive's Night Watch
   hours, read whether or not Night Watch is on. That is the morning recorded
   orders already end at (ADR 0247), and 07:00 New York on this Hive. A Hive
   with no hours set has no morning, and posts neither. The coordination pass
   sets its deadline to that moment, so the notices go at it, not at the next
   tick.
2. **Once.** Each morning's two notices are recorded as they are written
   (schema 256), so a second pass, a reload or two passes racing post nothing
   more. A morning missed by more than six hours, with the API down for
   example, is skipped: a morning list read in the evening says what was true
   hours ago.
3. **Nothing to say posts nothing.** An empty list, or a day with nothing of
   Queen's counted and nothing failed, is recorded and not posted, so the
   page does not fill with empty notices.
4. **What waited on the operator.** Every card still pending that reaches
   the operator and was filed a day or more before the morning, with its
   asker and up to three open tasks it holds up; and every operator wait,
   and every silence three Rechecks found, that began a day or more before.
   A command card Queen may still grant is hers, not the operator's, and is
   left out, as are Queen's late drafts and reviews (ADR 0249): those wait on
   her. A wait that joined a card is listed as that card (ADR 0255). Oldest
   first, at most 40 lines, with the rest counted and pointed to
   Needs you.
5. **What Queen did.** Counted from the record between yesterday's morning
   and this one:
   - tasks she routed (a draft made Ready, or assigned);
   - tasks she reviewed, accepted into Awaiting release, completed or
     abandoned;
   - command cards she granted;
   - merges and deploys she released, each a GO carrying its command, counted
     once however often she sent it. Two tasks whose deploys read the same are
     two deploys;
   - sleeping workers woken for work waiting on them.

   A count of nothing is left out. Then what failed: her runs that ended
   incomplete, out of how many, wakes not confirmed to have started, and each of her messages
   that was refused or may not have arrived, with its reason.
6. **From Queen.** Both notices are posted under Queen's profile, so the page
   shows who they are about without a new kind of poster.

## Consequences

- The operator reads one list each morning instead of walking Needs you to
  find what has sat longest.
- Undone work is listed from ADR 0259, which records an undo. Until it was
  built, nothing did.
- Wakes are Swarm's, done within Queen's limits (ADR 0250); the summary
  counts them because the spec puts them in her day.
- A Hive whose operator never set Night Watch hours gets no daily notices.
  Setting the hours turns them on.
- No new tool, endpoint or page. The Notices page shows them as it shows any
  notice. Schema 256 adds one table; the worker engine does not change.

## Tests

`daily_notices.rs`:

- a card and a wait a day old are listed oldest first with what they hold
  up; a younger card and a card Queen holds are not; the list posts once a
  morning, the next morning lists what has since turned a day old, and a
  morning missed by six hours is skipped;
- Queen's summary counts only her own routing within the window, her GO
  for a merge, and a completed wake; it lists her incomplete runs, an
  unconfirmed wake and her refused message, and not a worker's;
- a wait that joined a card is listed once, as its card;
- a notice another pass has already claimed is not posted again, while the
  other one is;
- nothing posts with nothing to say, a morning already settled stays
  settled, and a Hive with no Night Watch hours posts nothing and sets no
  deadline.
