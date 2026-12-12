# 0244 — A shared queue past its limit is Queen's

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, 2026-12-11 (UTC). Shown that Swarm named Queen as
  the next mover on 4 of 361 open tasks, they approved this: every task's
  next move names someone who will act, with a time limit; anything past its
  limit is Queen's; start with shared Ready and Awaiting release. Their
  words: "platform is idle and has been, that is why tasks are not moving",
  and "If you cannot see the issue she never will see it."
- Amends: ADR 0198 (who moves shared work).
- Amended by: ADR 0262. The head is the first task in the ranking, and the two
  hours count from the longest wait in its queue (decision 1). ADR 0273. A
  sleeping spare worker whose wake Swarm would refuse does not make the queue
  Queen's (decision 1).

## Context

Shared work (ADR 0198) is a repository's queue. Swarm hands each task to the
first of the repository's workers to rest. While any of those workers is
live, the task is Swarm's to hand over and its next move says "worker". When
none is live, it is Queen's: she decides who wakes.

Measured on this Hive at about 12:30Z on 2026-12-11:

- 96 shared Ready tasks, 88 of them in one repository. The oldest had waited
  20 hours and the median 9.
- That repository has three workers. Two had no session since the night of
  2026-12-09. The operator had asked for them to sleep that one night to save
  usage, and Queen's note that kept them asleep outlived it.
- The third was live. It went through its tasks one at a time, and each one
  stopped at a command card.

Because one worker was live, every one of the 88 read as Swarm's to hand
over, labelled "worker". None reached Queen's list. Nothing named anyone who
would wake another worker, and a sleeping worker cannot ask.

## Decision

1. **A queue past its limit is Queen's, by its head.** Shared Ready work is
   Queen's when its repository has no live worker, as before. It is also
   Queen's when all of the following hold:
   - it heads its repository's queue: it has waited Ready longest, ties
     broken by id;
   - it has waited Ready two hours, counted from its last move to Ready;
   - a worker of that repository has no live session.

   Only the head counts, so a queue of 88 puts one task on her list.
2. **One definition, two readers.** `shared_work_for_queen!` in
   `shared_tasks.rs` is read by Queen's wake (`ACTIONABLE_TASKS`) and by the
   task projection, which gives the next move to Queen when it holds. Her
   list, her run's coverage and the board cannot disagree about it.
3. **What she does with it is hers.** She wakes a sleeping worker of that
   repository, and Swarm hands that worker the head. Or she records why the
   worker stays asleep, for example an operator deferral. Her existing bound
   on unchanged review passes (ADR 0102) keeps a deferral from being
   re-checked every run.

When she wakes one, Swarm hands the head over. The next task becomes the
head, and if it is past its limit and another worker still sleeps, it is hers
too. When every worker of the repository is live, nobody is left to wake and
the queue is Swarm's again, however long it is.

## Consequences

- A deep queue with a sleeping worker reaches Queen within two hours, with
  its age on the task, instead of never.
- A queue every worker is already draining does not wake her. Its length is
  then a capacity question for the operator, not a move Queen can make.
- A worker the operator wants asleep still puts the head on her list once it
  passes its limit. She answers with an operator deferral, which covers the
  task until something about it changes.
- Two hours is a starting value, not a measurement. On this Hive's numbers
  it is well under the median wait of 9 hours, and well over the seconds a
  resting worker takes to be handed work.

## Not addressed here

The rest of the operator's design comes in later changes:

- Awaiting release past its limit when git cannot see the merge (a squash, or
  work with no recorded commits): ADR 0180's reminder never fires for those
  stays.
- A returned review whose answer waits on another task, written in the
  hand-back's text instead of a prerequisite link.

## Evidence

- `a_queue_waiting_past_its_limit_while_a_worker_sleeps_is_queens`. Two
  shared tasks, one worker live and one asleep:
  - under the limit, neither is Queen's;
  - past it, only the head is, in her wake count and in its next move;
  - with both workers live, neither is;
  - once the head is taken, the next one is hers.
- Ablations, each run and each failing that test:
  - every overdue task counted, not just the head;
  - no sleeping worker required;
  - the projection reading the old column.
- `shared_work_nobody_live_can_take_is_queens` now also reads the next move:
  Queen's while no worker is live, a worker's once one is. It asserted the
  macro this change folds in, which is deleted.
