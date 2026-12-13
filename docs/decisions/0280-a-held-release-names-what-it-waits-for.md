# 0280 — A held release names what it waits for

- Status: Accepted; amended by ADR 0281 (held work raises no card to the
  operator while its hold stands) and ADR 0293 (a held release can wait for a
  date)
- Date: 2026-12-12
- Decided by: the builder, on a task Queen filed after one such wait was missed.
  The operator's standing words are "we are still seeing friction at the
  transition points for tasks, so we need to make sure that works more
  smoothly."
- Amends:
  - ADR 0076, which work may name another task it waits for;
  - ADR 0180 and ADR 0246, when merged work is chased and is Queen's;
  - ADR 0205, what the operator's card says;
  - ADR 0248, which rows name what they wait on;
  - ADR 0262 and ADR 0263, what lends its standing to a Ready task.

## Context

Queen parks merged work in Awaiting release. Often it ships only after another
task, such as a production swap that waits for another repository's write. She
wrote that in the park note, and nothing could act on it.

- **The needed task was ranked as if little waited.** Thirteen merged tasks of
  one repository stood behind one task in another. It was 14th in its queue, and
  its reason said that 1 task waited on it.
- **The wait was chased anyway.** Swarm raised the merged work to Queen,
  reminded whoever releases it, and later asked the operator. Nobody in that
  chain could move it.
- **Nobody was told when it was over.** The needed task finished, and the
  release waited until somebody read the note again.

Measured on one Hive on 2026-12-12:

- Of 837 parks in 14 days, 85 had a note that names another unfinished task
  that is not the work's own Check.
- In 30 days there were 1,263 stays in Awaiting release. A prerequisite was
  recorded during 2 of them.

A prerequisite is the wrong record for this. It stops the task that has it: that
task could not complete when its release shipped, nor go back to Active. Two
tasks of one release could stop each other for good.

## Decision

1. **A release hold is its own fact.** It names the parked task, the unfinished
   task its release waits for, and what it needs from it. It says whether only
   that task waits, or everything merged in its repository. It stops no move of
   the parked task.
2. **Queen records it as she parks the work.** She names the task with
   `prerequisite_id` on the same move, with the same "Needs from it:" line a
   block needs, and adds `whole_release` when everything waits. On work already
   parked, `swarm_set_task_prerequisite` records it or takes it back. The
   operator can do the same. Nobody else can.
3. **A note that names unfinished work is asked about, never refused.** The
   answer to the park names each such task that no hold covers, and says how to
   record it. Many of those notes name work that holds nothing up, and only
   Queen knows which.
4. **The needed task is ranked by all that its release carries.** Every merged
   task behind the hold lends it its priority, its date and whom it affects. Its
   place says so in a count of its own: "holds up the release of 7 tasks". What
   waits on one of those merged tasks counts too.
5. **Nobody is chased while it holds.** The merged work raises no row, sends no
   reminder and is not Queen's to explain. The needed task has limits of its
   own, and they are what moves. Work production already runs is still hers at
   once (ADR 0266), whatever holds the rest.
6. **It ends by itself.** It no longer holds once the needed task completes, is
   abandoned or removed, or waits for the same release, because then both go
   out together. When nothing else holds that release, Swarm tells whoever
   releases it, once, what became of the task. The message authorises nothing
   (ADR 0180). If the work never came, it sends them to Queen.
7. **The wait for a release starts again then,** as it does after the operator's
   answer (ADR 0181). Until that moment nobody could have shipped it.
8. **Waits that form a loop are refused,** through links and holds together.

The operator's card after a missed limit is not changed. They chose it as the
floor under all merged work (ADR 0205). On held work it now says what the
release waits for, and that Release it sends the work out without it. Whether
such a card should come at all was theirs to say. They chose that it should not
(ADR 0281).

## Alternatives not chosen

- **Let an ordinary prerequisite on parked work lend its standing.** Every gate
  that reads prerequisites would have needed an exception for parked work, and
  each missed one would have stopped a finished task.
- **Read the wait from the note.** A note says "after", "with" and "see" about
  the same task. Swarm asks instead.
- **Refuse a park whose note names unfinished work.** Most of those notes are
  right as they are.

## Consequences

- Schema 267 adds one table. A hold is dropped 30 days after its work shipped.
- Holds that exist only in notes on the day this ships are not guessed. They are
  listed for Queen, who records the ones that are real.
- A task of one repository can now stand high because of merged work in another.
  Its reason says so.

## Evidence

- `a_task_a_release_waits_for_is_ranked_with_all_the_release_carries` and
  `work_a_release_waits_for_is_ranked_by_all_the_release_carries`: the rank and
  its words, as a rule and from the database.
- `a_held_release_is_chased_by_nobody_until_the_wait_is_over`: no row and no
  reminder while it holds, one message at the end, and the wait starting there.
- `abandoned_work_ends_the_hold_and_sends_the_releaser_to_queen`,
  `work_that_joins_the_same_release_holds_it_no_longer` and
  `waits_that_would_close_a_loop_are_refused`.
- `a_restart_keeps_the_hold_and_the_ending_is_told_once`.
- `queen_records_what_a_release_waits_for_as_she_parks_it` and
  `a_wait_only_in_a_park_note_is_asked_about_and_recorded_later`: the two tools,
  what they refuse, and the question about a note.
- **Not proven:** no live Hive has recorded a hold yet.
