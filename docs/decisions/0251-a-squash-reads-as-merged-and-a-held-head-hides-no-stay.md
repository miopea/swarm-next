# 0251 — A squash reads as merged, and a held head hides no stay

- Status: Accepted
- Date: 2026-12-11
- Amended by: ADR 0266. The head is read past work that production already
  runs, and a hold no longer covers such work.
- Decided by: the operator, who said on 2026-12-11 that a lot of work is stuck
  in Awaiting Release and that they do not want to fix Queen by hand. Queen
  routed the work ahead of the rest of her scope.
- Builds on: ADR 0180 (merged work waiting for its release), ADR 0205 (the
  card to the operator), ADR 0216 (merged work production already carries),
  ADR 0246 (a release past its limit is Queen's), ADR 0102 and ADR 0241 (her
  review receipts).

## Context

Two defects kept Awaiting Release from moving by itself.

**A squash never read as merged.** The merge read (ADR 0180) counted a stay
merged only when every recorded commit was on the default branch. Workers
record their branch commits at handoff and the squash after the merge. A
squash leaves the branch commits off the default branch for good, so the stay
never read as merged. The merged-work row, the reminder to whoever releases
it, the release card to the operator (ADR 0205) and the production check
(ADR 0216) all start from that read, and none of them fired for a repository
that merges by squash. The release sweep already solved the same problem for
release tags (`carry_squashed_commits`), so the two sweeps disagreed about the
same commits.

**A held head hid its workspace's queue.** ADR 0246 gives Queen the stay that
has waited longest in each workspace, once it has waited a day, and skips one
whose card waits on the operator. When she judges that the head waits on
something she cannot do, she records a review receipt saying so: an external
condition or an operator deferral. That covers the head in her review, but
the head stays the head. Every stay behind it named "the release" as its next
move, and nobody was woken for it.

Measured on this Hive at 21:37Z on 2026-12-11, read-only:

- Awaiting Release held 74 tasks.
  - In one repository, 51 named the release, behind a head Queen held on an
    external condition.
  - In a second, 13 named the release, behind a head held on an operator
    deferral.
- Each of the 7 stays Queen owned was one she held.
- Of the first repository's 46 live stays with recorded commits, 3 read as
  merged. 43 did not, and 42 of those had recorded a commit that is on the
  default branch. In the second, 0 of 11 read as merged, and 7 had such a
  commit.

## Decision

1. **One squash rule serves both sweeps.** `squash_carriers` in
   `released_tasks.rs` takes a task's recorded commits and says which have
   landed. For each that has not, it names the recorded commit that has
   landed and carries it as a squash, by the rule the release sweep already
   used:
   - a recorded tip changed, from some base, exactly what the landed commit
     changed (`git patch-id --stable`, no context lines);
   - the commit is that tip or lies under it, and above the base.

   The release sweep counts a commit as landed when a release tag holds it.
   The merge read counts it as landed when it is on the workspace's remote
   default branch. Every git call is a diff or an ancestry check, so nothing
   is written to the workspace. More than 16 recorded commits is read by the
   every-commit rule alone, as before.

2. **A squash-merged stay reads as merged.** A stay has merged when every
   recorded commit is on the default branch, or is carried by a recorded
   commit that is. The merge is the latest merge among the commits on the
   branch, which includes the squash, so the stay is dated and named by its
   squash. A branch commit the squash did not carry, such as one pushed after
   it, still holds the stay back. So does a stay that recorded only its branch
   commits, because nothing on the branch was recorded to carry them. Git
   that cannot read a commit records nothing, and the next sweep asks again.
   Branch commits stay recorded as they were.

3. **A stay Queen holds stays hers, and the head is read past it.**
   - A stay is held when her review receipt on it is an external condition or
     an operator deferral, and the task has not changed state since she
     recorded it. These are the receipts that settle her review, read without
     their repeat count, because the first hold she records is already a hold.
   - A held stay past a day stays hers, so the hold is still hers to check.
   - The head of the workspace is read past every held stay, so the next
     stay past a day is hers too. Behind that head, stays still name the
     release: a workspace's queue is one task on her list, plus what she
     holds.
   - Moving the task ends its hold, so a stay parked again is not held by a
     receipt from before.

   The projection's next move and Queen's wake read one macro, so they cannot
   disagree.

## Alternatives considered

- **Count a stay merged when any recorded commit is on the default branch.**
  Rejected: a task that recorded two pull requests' commits, one merged and
  one not, would read as merged.
- **`git merge-tree` against the landed commit.** It would also see a squash.
  Rejected: git 2.43 writes the merged objects into the workspace, which is
  another worker's checkout, and the release sweep already had a rule that
  writes nothing.
- **Search the default branch for a squash nobody recorded.** Not built: the
  recorded commit is the evidence the worker gave. On 2026-12-11 it covers 45
  of the first repository's 46 live stays.
- **Hand Queen every stay behind a held head.** Rejected: it would put 51
  tasks on her list at once for one release line. She asked to have the next
  stay and to judge each on its own evidence.
- **Take a held stay off her list.** Rejected: nothing else would bring it
  back to her once its condition passed.

## Consequences

- After a reload, each squash-merged stay whose squash is recorded reads as
  merged at the next release sweep, within five minutes. Predicted from the
  same git reads at about 21:50Z: 45 of 46 in the first repository, and 5 of
  11 in the second.
- That turns on, for those lines, what ADR 0180, ADR 0205 and ADR 0216
  already decided:
  - one merged-work row per workspace for Queen;
  - a reminder to whoever releases it;
  - after one more hour, one release card per line to the operator, unless a
    production record already carries the merge.
- Queen's list gains the next stay of each workspace whose head she holds. On
  2026-12-11 that is one stay in each of three workspaces.
- No schema, tool surface, or worker engine change. The store and the API
  change, so a reload applies it.

## Not addressed here

- **Review work merged by squash still waits in Review** (ADR 0226). Its move
  to Awaiting release still needs every recorded commit on the branch, and the
  tool descriptions tell workers so. Changing it is a separate decision.
- **The merged-work row and the release card can hang off a stay Queen
  holds.** They name the whole line, so nothing behind it is hidden.
- **A stay that recorded only branch commits** still reads as not merged.
