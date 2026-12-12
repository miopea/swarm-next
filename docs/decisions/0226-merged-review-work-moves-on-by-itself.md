# 0226 — Merged Review work moves on by itself

- Status: Accepted
- Date: 2026-12-08
- Amended by: ADR 0266. A recorded squash that landed after the last handoff
  moves built code on too; squashed documentation stays with Queen.
- Decided by: the operator, in an interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decision 3). They left the
  mechanism to the build: "merged Review work has to reach Awaiting release
  without a Queen move."
- Amends: the restraint in `crates/swarm-api/src/released_tasks.rs` that a
  sweep reaching into Review "would be asserting acceptance nobody gave".
  That restraint stands for tags. A merge that lands after the handoff is
  the acceptance.

## Context

Finished work waits in Review for Queen's GO, and the merge follows it
(ADR 0224). Workers cannot move Review work to Awaiting release, so Queen
then moved every merged task by hand. In the 30 days to 2026-12-08 she
moved 1,026 tasks from Review to Awaiting release. 368 of them had commits
off the default branch when they were reported: work that merged after its
handoff.

## Decision

1. **The release sweep, every five minutes, reads Review tasks handed off
   before their merge.** These are tasks with at least one recorded commit
   that the default branch did not hold at report time. Up to 64 are read
   per pass, newest handoff first.
2. **A task moves on once the remote default branch holds every recorded
   commit.** The sweep reads this workspace's own refs and never fetches.
   - Built code moves to Awaiting release, with Swarm as the actor and a
     note naming the branch. There its release completes it as before.
   - Documentation only is marked as merged, and the settle sweep completes
     it as nothing to deploy. That is how documentation already on the
     default branch at its report closes (ADR 0189).
3. **What stays where it is:**
   - Work pushed onto the default branch before review. It merged before
     anyone accepted it, so moving it stays Queen's.
   - A squash or rebase merge. The recorded commits never reach the
     branch, so the work waits in Review for Queen. That is the safe
     direction.
   - A task with a commit Swarm could not find or place.
   - Work that owes a review answer or has an unread message to its worker.
     The move would cancel either, so the next pass looks again (ADR 0150).
   - A merge only on this machine. The remote default branch decides.
4. The transition tool's description says so, and tells workers to record
   their commits before the merge.

## Consequences

- Queen no longer moves merged work by hand. Her review queue holds work
  waiting for her GO, not work already merged.
- A merge made without Queen's GO still moves the work on. In this fleet a
  merge needs her GO or the operator's, so the board shows what happened.
  Reviewing a merge that skipped that rule is not this sweep's job.
- `on_default_branch` on a recorded commit can now change after its report,
  but only for documentation in Review whose merge Swarm saw land.

## Removal condition

None.
