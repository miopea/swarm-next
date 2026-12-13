# 0293 — A held release can wait for a date

- Status: Accepted
- Date: 2026-12-13
- Decided by: Swarm Next, on a task it filed after measuring what parked work
  waits for. No operator ruling was asked: this gives a date the record that
  ADR 0280 gave a task.
- Amends: ADR 0280, what a held release names.

## Context

ADR 0280 lets Queen record the task a parked release waits for. Swarm then
chases nobody while it waits, and tells whoever releases it when that task is
done. Some releases wait for a date instead, such as a launch. Swarm had no
record for that, so the date lived only in the park note.

Measured on one Hive on 2026-12-13:

- 15 tasks were in Awaiting release. 4 waited on something the park note
  named only in words. Two waited on the PostgreSQL upgrade. The other two
  waited on the Dec 22 go-live, which the operator set in a decision.
- Queen recorded holds for the two upgrade parks once asked. Their notes had
  named the card for the upgrade, not its task, so the park answer
  (ADR 0280, decision 3) had not asked. The go-live parks could not be
  recorded at all: no task stands for "go-live has happened".
- About 5 parks in 30 days waited for a date. Few, but the go-live will bring
  more at once.

The task asked whether unmerged work should be refused in Awaiting release,
or sent to Blocked. The numbers say no to both:

- Of 546 stays with recorded commits in 14 days, 314 were not yet merged when
  they were parked. That is the ordinary path: Queen gives the go and parks
  the work, and its worker merges it. Where Swarm saw the merge, half came
  within 25 minutes.
- Swarm cannot tell a held one from the rest at the moment of the park. A
  squash merge reads as never merged, and a go given without an exact command
  is not recorded. A refusal would have turned away ordinary parks.

## Decision

1. **A release can wait for a date.** Queen names it as she parks the work,
   on a line of the note, as a block names its date:
   `Held until: <UTC time>`, with `Source: <who set the date>`. Work already
   parked gets one from `swarm_hold_release_until`, which also takes it back.
   The date is between an hour and 30 days ahead. Only Queen and the operator
   give one, as only they park work.
2. **A line Swarm cannot act on refuses the park,** with the form, and the
   task stays in Review. A date written only in words is not read: Swarm reads
   dates only where they are written plainly (ADR 0286).
3. **It holds the release as a task does (ADR 0280, decision 5).** While the
   date stands, the merged work raises no row, sends no reminder, and raises
   no card for the operator (ADR 0281).
4. **It ends on the day.** Swarm tells whoever releases the work once, as
   Swarm, naming the date and its source. When a task held the same release,
   one notice says both, once both are over: a date that comes while that task
   still holds the release ends with the task's hold, not before. The notice
   authorises nothing (ADR 0180).
5. **The wait for a release starts again then** (ADR 0280, decision 7).
6. **A date lends nothing to the ranking.** A task the release waits for is
   ranked by all the release carries (ADR 0280, decision 4). A date has no
   task to lend to.
7. **Unmerged parks are not refused.** Awaiting release stays where accepted
   work waits for its merge and release, as it is used now.

## Alternatives not chosen

- **Refuse unmerged work that names no hold.** See the measurement above. It
  would refuse the ordinary path to catch a few held parks.
- **Send work that cannot merge yet to Blocked.** Blocked already has a date
  and a link, and ADR 0280's case against a prerequisite does not apply to
  work that cannot ship. But no move goes from Review to Blocked, so Queen
  would make two moves per park. The worker would also be briefed on accepted
  work, and merged work waiting for a date would still be chased.
- **Read the date from the note's words.** "Before GO" means a review, and
  "Dec 11" is often a timestamp. A date that held work by mistake would hide
  it.

## Consequences

- Schema 269 adds one table. A date is dropped 30 days after its work shipped.
- The two go-live parks of 2026-12-13 have no date until Queen gives them one
  with the new tool, once this is reloaded.
- The operator's release card lists a date still to come among what the
  releases of its repository wait for.
- Not done: the park answer still reads only task ids, and only 13 characters
  or more, so a note that names a card for the task it waits on is not asked
  about. An eight-character id cannot be told from a commit.

## Evidence

- `parse_release_date` tests: the line, its Source, and what is refused.
- `a_release_held_until_a_date_is_chased_by_nobody_and_told_on_the_day`: no
  row, reminder or notice before the date, one notice on the day naming it,
  and the wait starting there.
- `a_release_waiting_for_a_task_and_a_date_is_told_once_when_both_are_over`.
- `a_date_that_comes_while_a_task_holds_the_release_is_told_with_that_task`:
  nothing told on the day while the task holds it, the card no longer listing
  the date, and one notice naming both when the task is done.
- `only_queen_or_the_operator_gives_parked_work_a_date_within_range`.
- `a_park_names_its_date_on_a_line_or_parks_nothing`: the line recorded with
  the move, a bad one refusing it, and the date kept across a second stay
  until it has come.
- `queen_gives_a_parked_release_the_date_it_waits_for`: the park line and the
  tool, through Queen's tools.
- **Not proven:** no live Hive has recorded a date yet.
