# 0246 — A release past its limit is Queen's, whatever git can see

- Status: Accepted
- Date: 2026-12-11
- Amended by: ADR 0266. Work that production already runs is hers at once, and
  no hold covers it.
- Amended by: ADR 0278. Work Swarm raises to her as merged and waiting is hers
  at once, not after a day.
- Amended by: ADR 0280. Work whose release waits for a task she named is not
  hers while it waits.
- Amended by: ADR 0300. When whoever releases it has no Active task, the
  limit is four hours, not a day.
- Decided by: the operator, 2026-12-11 (UTC), in the same approval as ADR
  0244: every task's next move names someone who will act, with a time limit;
  anything past its limit is Queen's; start with shared Ready and Awaiting
  release. Their words: "Several other workers have tasks awaiting release.
  This should NOT be happening."
- Amends:
  - ADR 0180, who is told when merged work waits;
  - ADR 0244, what covers a queue head;
  - ADR 0135 and ADR 0154, the states a hold covers.

## Context

A task in Awaiting release names no person. Its next move belongs to "the
release", which is an event. ADR 0180 raises a row for Queen, and reminds the
releaser, when merged work has waited past its repository's slow tail. ADR
0241 recorded that row's limit: it needs git to show the merge, and a squash
merge carries none of a task's recorded commits.

Measured on this Hive on 2026-12-11:

- 92 tasks were in Awaiting release, the longest for 95 hours.
- Git showed the merge for 10 of them. The other 82 could never raise the
  row.
- One repository held 57. It merges by squash, and git showed the merge for
  5 of them.

So nobody was told about most of the pile, and the board labelled every task
"release".

The same day showed a gap in ADR 0244. It says Queen answers a shared queue
head with an operator deferral when the operator keeps its workers asleep.
But a hold covered only Draft and Blocked, and recording one on a Ready task
was refused. So a head she must not wake could never be covered, and every
run would finish Incomplete over it. The operator had just said not to wake
spare workers "until we know our system is actually functioning".

## Decision

1. **The longest stay in a workspace is Queen's once it has waited a day.**
   - The day counts from the park, or from a later answer to a card on the
     task.
   - An answer counts as `card_answered_during_stay` reads one (ADR 0181,
     ADR 0230): the operator's answer or a withdrawal starts the clock again,
     and Queen's grant does not.
   - Git plays no part. The day is `UNMEASURED_TAIL_SECONDS`, the slow tail
     measured across the whole Hive.
2. **A card that waits on the operator holds it.** This is the hold ADR 0181
   already defines (`operator_holds_release!`), so the merged-work row and
   this rule agree. While the card is pending, the next-longest stay heads
   the workspace.
3. **One definition, two readers.**
   - `awaiting_release_for_queen!` is read by Queen's wake
     (`ACTIONABLE_TASKS`) and by the task projection.
   - `NextMoveOwner::after_release_limit` turns "release" into Queen for the
     head.

   So her list, her run's coverage and the board agree.
4. **A hold covers a head she cannot move.** An external condition or an
   operator deferral now covers a task that names Queen in Ready or Awaiting
   release, as either already covered Blocked.
   - Review stays refused: ADR 0135 and ADR 0154 stand.
   - Only a task that names her is covered, so a hold never hides work a
     worker or the release owns.
   - An operator deferral still needs the operator's own words on the task.
   - The bound on unchanged passes (ADR 0102) applies.
   - So does the refusal of any hold on work that has stood still three days
     with nobody asked: she asks the operator then.
   - **A hold covers only the state it was recorded in.** Past that bound,
     coverage accepted the current revision "until the task moves", but the
     count only resets at her next record. So a hold settled on Blocked went
     on covering the task after Queen moved it on herself. Now that a hold
     covers Ready, that would hide Ready work she must route. Coverage and
     her list of settled holds both drop a hold once its task has changed
     state.

Her move on a release head is the one her release instruction already gives
her (ADR 0131):

- tell the releaser to ship the work;
- file the card a production step needs;
- or record what the release waits for.

On a shared head she wakes a worker or records why it stays asleep. When a
head moves on, the next one becomes the head, and if it is past its limit it
is hers too.

ADR 0180's row and reminder are unchanged. Where git shows the merge, they
still fire on the repository's own slow tail, and on the 30-minute rule when
other work waits on the task.

## Consequences

- Each workspace with a release waiting more than a day has one task on
  Queen's list, labelled hers. Read on this Hive's database on 2026-12-11,
  that is 8 tasks out of 93.
- Counting from the park can name work that has not merged yet. Queen
  parks work only once she has accepted it as finished, so a day in Awaiting
  release unmerged is itself the thing to look at.
- A release held on purpose, for example until a launch date, reaches her
  once a day has passed. She records the hold, and it covers the task until
  the task moves.
- She can now also hold an ordinary unassigned Ready task instead of
  routing it. Such a hold shows on the board as a hold, with its condition.
  Once the task has stood still three days with nobody asked, she cannot
  record a new hold on it.

## Evidence

- `the_longest_release_wait_past_a_day_is_queens_without_git` (store). Two
  stays, with no merge recorded:
  - under a day, neither is Queen's;
  - past it, only the longest is, both in her wake count and in its next move;
  - an operator card on it holds it, and the next one heads the workspace;
  - Queen's grant of that card does not restart its clock;
  - the operator's answer does.
- `a_release_past_its_limit_is_covered_by_her_hold` (store): her external
  condition on the head is accepted, and her run is Covered.
- `a_settled_wait_does_not_follow_the_task_queen_moves` (store): a hold
  settled on Blocked is neither settled nor covering once Queen moves the
  task to Ready.
- `a_hold_covers_a_queue_head_but_never_review` (domain).
- `a_release_past_its_limit_is_queens_and_nothing_else_moves` (domain).
- Ablations. Each one failed its test:
  - every stay past a day counted, not just the head;
  - the operator's answer not restarting the clock;
  - Awaiting release taken out of the states an external condition covers,
    where the hold was refused as "not Queen-owned waiting work".
  - the settled list ignoring a move;
  - coverage ignoring a move.
- On the live database, read-only: 8 of 93 tasks matched. The check took
  126 ms over every Awaiting release task, and 36 ms over the whole task
  table.
