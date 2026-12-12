# 0266 — Released work closes, and each step left is a task

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, 2026-12-12 (UTC), at a worker's prompt. Asked what
  happens to work that is in production with steps left, they chose "Done; left
  steps become tasks". Their reason: "The task status needs to be honest with
  what it is."
- Amends:
  - ADR 0226, merged Review work: a squash now counts;
  - ADR 0246, a release past its limit: work production already runs is
    Queen's at once, and no hold covers it;
  - ADR 0251, the queue's head is read past such work too.
- Builds on: ADR 0213 (what completes work), ADR 0216 (production already
  carries it), ADR 0227 (a split links its pieces), ADR 0201 (Ready work nobody
  holds is routed).

## Context

Awaiting release means accepted work that is merged and waits to ship. It had
come to hold something else as well: work already in production that still owed
a look by a person, a data load, or another repository's change. No release ends
that wait, so nothing did.

Read on one Hive on 2026-12-12:

| In Awaiting release | Tasks |
| --- | --- |
| All | 44 |
| With a production deployment recorded | 21 |
| Of those, git shows production carries the merge | 16 |

Queen had written a hold on parked work 117 times in the day before, mostly the
same reason on the same tasks. Over 14 days, 107 parked tasks with a partial
production record were completed later, half of them more than 8 hours after it
and a tenth more than 54 hours.

The partial record is what kept them there. It says "this shipped part of the
task", and it was right to exist: it stops a half-shipped task from closing. But
it was also the only way to say "the code is out and a person still has to look",
and it did not say who or what.

Merged work also stayed behind in Review. Swarm moved it on only when the
default branch held each recorded commit, and a squash never does that. Where
pull requests are squashed, Queen moved every one by hand.

## Decision

1. **A production record names what is left, and the task completes.**
   `swarm_record_deployment` takes `steps_left`, one text for each step, at most
   eight. Swarm files each as a task, links it from the released one, and
   completes the released one, in one transaction. If any of it is refused,
   none of it is written.
2. **A step is a task in the released task's repository.** It takes that task's
   priority and its confirmed due date, and not who the work affects: a look at
   a fix is not itself broken. It is Ready at once, since the work it comes from
   was accepted, and is routed as any Ready task.
3. **A step somebody else does waits on them.** Its text carries the same lines a
   block takes: `Waiting on:`, `Needs:` and `Recheck:`. It is filed Blocked on
   that wait, under the same refusals, so the operator's step reaches Needs you
   and an outside one comes back at its time. A wait on a date alone is refused,
   because it names nobody who will do the step.
4. **A step another task already carries is that task's id.** It is linked and
   not filed again.
5. **Nothing the task waited on is dropped in silence.** An open task it was
   linked to has to be one of the steps, or the record is refused and names it.
6. **Saying "not all of it" is not enough once work is accepted.** On a task in
   Awaiting release, a partial production record without steps is refused, with
   the way to name them. The exception is the one case where the task rightly
   goes on waiting: git shows that the build the record names does not hold the
   recorded merge.
7. **Work already parked closes the same way.** The same record sent again, with
   its steps, makes the earlier partial record whole.
8. **Parked work that production already runs is Queen's at once.** There is no
   day to wait out, and it does not head its repository's queue, so the stay
   behind it is hers too. No hold is recorded on it and one saved earlier covers
   it no more. Both answers tell her to name what is left. The operator's
   pending card still holds it, as before.
9. **A squash moves merged code out of Review.** It counts when the worker has
   recorded the squash commit, git shows that it carries each recorded commit,
   and it landed after the task's last handoff. What landed says what was built: a
   branch commit that only joined main reports no files, and would leave the whole
   report undecided.

## Why the squash must be newer than the handoff

A task can ship in parts. Its first two pull requests are merged and recorded,
and it is handed off again for Queen's GO on a third whose commits are not
recorded yet. Every commit it recorded has landed, and moving it on would take
the third out of her sight. What landed before the last handoff is not what that
handoff asked about.

Of 28 reviews with a landed commit on 2026-12-12, this rule let 25 go. It held
the one such task, and two that were handed off just after their merge, which
stay with Queen as they do today.

**Squashed documentation stays in Review.** ADR 0226 completes merged
documentation, as nothing is left to deploy. But 22 of those 25 reviews were
documentation that holds values another task still writes to production.
Completing them would have dropped that write, which is the opposite of this
decision.

## Rejected

- **Working out the steps from the handoff.** Handoffs have a "Still to do:"
  line, and of 168 in 14 days most said "Queen's GO, the merge". Swarm would
  have filed tasks for steps already taken. The one who records the deployment
  knows what is left.
- **A new state for "released, with steps left".** It would be one more place to
  look for work nobody is moving. A step that is a task has an owner, a place in
  the ranking and a limit already.
- **Completing parked work with no record of what it owed.** It would empty the
  list in a minute and lose the looks and loads for good.
- **Closing released work by itself after a time.** A clock does not know what is
  owed.

## Consequences

- Awaiting release holds only what waits for a release. A task with a production
  record stays there only while git shows that the build lacks its code, or while
  the check gate (ADR 0115) still holds its close.
- The board gains a task for each step. They are what was owed all along, and now
  each has someone to do it.
- A worker that records "production, not all of it" on parked work as it did
  before is refused once, and told how.
- A session keeps the tools it connected with, so a running worker cannot send
  `steps_left` until its session starts again. Queen or a newer session records
  it meanwhile.
- A task still in Review is not completed by its steps. They are filed and
  linked, and its acceptance decides as before.

## Not addressed here

- The tasks already parked. Their steps have to be named one by one from their
  own records. That is work on the board and not a migration.
- A rebase, and a squash nobody recorded, stay in Review.
- A release tag completes its tasks as before. Nobody is asked at that moment what
  is left, so a worker that knows of a step by then files it as a task itself. Of
  153 tasks a tag closed in 14 days, 3 had a "Still to do:" line.

## Tests

- `steps_left` in the domain: a step to file, a step another task carries, a step
  somebody else does, and what is refused.
- `steps_left` in persistence: the release closes and files its step; an earlier
  partial record is made whole, and once; a step waits on a person and comes back,
  also when it is shared; an open prerequisite is named or nothing is written; a
  step no task can carry; a staging record; work still in Review; a repository
  nobody works in.
- `work_production_already_carries_is_queens_at_once_and_heads_no_queue` and
  `work_production_already_carries_takes_no_hold`.
- `squashed_code_moves_on_and_squashed_documentation_stays_queens`, and against a
  real repository `a_squash_after_the_handoff_moves_review_work_on_and_one_before_it_does_not`
  and `a_build_lacks_recorded_work_only_when_git_shows_it`.
- `released_work_names_what_is_left_and_closes`, through the tool.
