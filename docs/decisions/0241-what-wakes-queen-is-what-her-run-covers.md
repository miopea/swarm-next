# 0241 — What wakes Queen is what her run covers

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, 2026-12-11 (UTC). They saw Review and Awaiting release
  filling while Queen did nothing, said the Queen's defined work was not being
  done, and asked for Queen to be fixed rather than the tasks cleared by hand.
- Amends: ADR 0135 (holds now reach the attention rows), ADR 0119 (the
  blocked-work alarm reads every gate, not only typed waits).
- Amended by: ADR 0284. The row on finished work never closed waits, like its
  sibling row, while its worker owes Queen an answer.

## Context

Three readings decide what is Queen's, and they had drifted apart:

- **The wake count** (`actionable_count`): actionable tasks, live coordinator
  attention, and message delivery exceptions.
- **The next-move owner** each task carries (`NextMoveOwner`), which the board
  shows and her run-finish reply reads.
- **The coverage check** when she finishes a run (`review_coverage`), which
  looked only at tasks whose next move names her.

Measured at about 00:20Z on 2026-12-11, the wake counted 63 records: 8 tasks,
52 attention rows and 3 delivery exceptions. No open task's next move named
Queen. Of the 52 attention rows, 43 sat on Review or Blocked work behind an
unfinished prerequisite, which ADR 0135 already keeps off her list. Six more
were reviews she had handed back, whose worker owed the answer. The wake count
also took in those handed-back reviews themselves.

So she was woken for work that every other reading said was not hers. She
read her list, found nothing, and finished "no action". The coverage check
found nothing to require, so it accepted that. On 2026-12-10 she ran 795 times
and finished 508 runs that way. A worker's note on any of those tasks changed the
fingerprint and woke her again within a minute or two.

## Decision

1. **One set of holds.** Four SQL definitions in `task_waits.rs` replace the
   copies written out in each query:
   - `unfinished_prerequisite_holds`: a prerequisite that can still finish;
   - `pending_decision_holds`: a decision that is still pending;
   - `returned_review_owed`: a review Queen handed back that its worker has
     not answered;
   - `typed_wait_holds`: as before.

   The task projection, the wake count and the live attention source read
   these same definitions.
2. **Attention honours the holds.** Live attention excludes held tasks as
   follows:
   - "Reviewed work without evidence" excludes reviews held by any of the
     three new holds.
   - "Evidenced work not closed" excludes reviews held by an unfinished
     prerequisite or a pending decision.
   - "Blocked work unattended" excludes Blocked work held by an unfinished
     prerequisite, a pending decision or a date that has not come, as well as
     the typed waits it already excluded.

   The detectors still raise their rows, and a row counts again the moment
   its hold lifts while the task stands still.
3. **The wake count leaves out handed-back reviews.** That debt is the
   worker's, and the stalled-work alarm already follows the worker's silence.
4. **What woke her is what her run covers.** `queen_wake_task_ids` lists the
   tasks behind a wake: the actionable tasks, and every task carrying live
   attention except two kinds that are checked elsewhere:
   - the three worker-recovery kinds, which the recovery check covers;
   - a passed decision deadline, which only the operator's answer clears.

   The coverage check counts these tasks alongside the ones whose next move
   names her. A run that leaves one untouched, with no receipt that covers
   it, finishes Incomplete, and its `uncovered` list names the task.

## Consequences

- Work behind another task no longer wakes Queen. It wakes her when that task
  finishes, and that was already the rule for her wake count.
- "No action" stops being a way to finish a run over work Swarm counted as
  hers. A run over such work reads Incomplete and names what is left.
- The wake count falls to the work she can act on. That leaves fewer and
  shorter runs, and fewer of her tokens spent on them.
- Queen can do nothing about Review or Blocked work behind a busy
  repository's queue. That queue moves as fast as its workers take work. The
  remaining fix is how fast a queue drains, not who is woken.
- Not addressed here: Awaiting release work whose squash merge the release
  waits cannot see (`merge_reads.rs` documents the limit). Such work never
  raises "merged work waiting", so it never reaches Queen.

## Amendment: her review list agrees with her coverage (2026-12-11)

Watching her first runs on this change, two unassigned Blocked tasks were
re-checked in every run, 37 times each in 48 minutes. Each pass wrote the same
"checked external wait" receipt. The repetition began before this change and
is a fourth reading drifting from the others:

- Past `MAX_UNCHANGED_REVIEW_PASSES` (ADR 0102), run coverage accepts a wait
  or deferral receipt at the task's current revision, and the review queue
  stops offering it.
- Her review focus started from every task whose next move names her, and it
  read the missing judgment as "never reviewed". So the tasks the bound
  retired headed her focus in every run.

Her review focus now leaves out a wait or deferral the bound has settled, as
coverage does, and only in a state its kind covers. Anything someone other
than Queen writes on the task after her last receipt unsettles it, and so does
a worker's message about it. The task is then offered again. The task stays on
her board list, because its next move still names her.

That alone did not stop it. Three texts in her prompt still said to re-check
every external condition every run:

- her review-coverage guidance;
- the `swarm_read_review_evidence` description;
- the `swarm_record_review_disposition` description.

All three were written on 2026-09-06 and 07. On 2026-09-18 the operator ruled
that an unchanged checked wait is a hold, and coverage changed the next day.
These texts did not. Now they say to re-check a wait when her CURRENT REVIEW
FOCUS lists it or an incomplete finish names it. The status
`fresh_external_check_required` is unchanged, as is the Review queue in the
web app that reads it. (ADR 0267 finished this: a checked wait now leaves her
focus at its first record, and the web app shows it as a hold.)

## Amendment: a message that came back is hers to reconcile (2026-12-11)

Her wake count and fingerprint have always included message exceptions: her
own message handed back because its task closed (ADR 0184), and deliveries
whose outcome is uncertain. Her prompt says they are hers to reconcile. No
finish asked for it, and on 2026-12-11 five of them sat on closed tasks for up
to four hours while she finished "no action" over them.

The operator chose to count them. Her run's review coverage now names the
task of every message exception still open, whether the task is open or
closed. A run finishes Incomplete until she reconciles them with
`swarm_reconcile_task_message`. The finish reply says that a Completed or
Abandoned task in `uncovered` is there for such a message.
