# 0285 — A check is judged by its newest run, and a cancelled run by what replaced it

- Status: Accepted
- Date: 2026-12-12
- Decided by: the builder, on a task Scout filed and Queen routed. The task
  left one question to the builder: whether checks a repository does not
  require can hold a task.
- Amends: ADR 0115, section 2 (what counts) and section 3 (which commit).
- Amended: 2026-12-12, after Queen's review. A check is a name from one
  workflow, not a name alone (section 1).

## Context

The check gate is off on this Hive, so it holds nothing today. Scout measured
what "Require passing CI" would have done. Of 335 tasks closed with commits in
the three days to 2026-12-12, it would have held 71, and never released them:

- **64 were held only by a cancelled run.** Our repositories cancel a run when a
  newer push to the branch replaces it, and nobody runs the old one again. The
  gate counted `cancelled` as failed, and a commit's result never changes, so
  those tasks could never close. Swarm itself called two tasks failed this way
  while the gate was briefly on. Both of their cancelled runs passed on the
  next push.
- **Some were held by an old run.** GitHub's filter for the newest run does not
  merge runs from separate check suites. One commit carried 32 runs named
  "check": 31 passed and the oldest failed. The gate read all of them and held
  the task over the one failure.
- **4 were held only by checks the repository does not require**, one of them
  named "UI strings drift (not required)".

## Decision

1. **A check is judged by its newest run on a commit.** A later run has the
   larger GitHub id. A check is a name from one workflow:
   - GitHub names an Actions check run after its job alone. Two workflows with
     a job of one name give two runs of that name on a commit. By name alone,
     one's pass hides the other's failure: one repository's commit had its
     iOS build fail and its Android build pass two minutes later.
   - So a run is read with the workflow file whose run made its check suite,
     one more read per commit. Two workflows' jobs of one name are judged
     apart, and named with the file, such as "build (ios.yml)".
   - One workflow run again on the commit is still one check, decided by its
     newest run. A suite is not the key: each run of a workflow makes a suite
     of its own.
   - A run from another app has no workflow, and its name alone keys it.
   - If the workflows cannot be read, the commit's CI is unreadable, as when
     its runs cannot be: the task is not held, and its history says why (ADR
     0115). Judged by name alone instead, a pass could hide a failure without
     a word. A repository with no workflows answers with an empty list, so it
     reads normally. Not checked: a repository with Actions turned off.
   - A required check is still matched by name, as GitHub matches it. Where
     two workflows' jobs share a required name, both count.
   - A cancelled run is answered only by the same workflow's check on a later
     commit (section 2).
2. **A cancelled run is judged by the same check on the commits after it** on
   its branch, oldest first:
   - the first later run of that check that was not cancelled decides it;
   - if that run is still going, the check waits;
   - if a later run was cancelled too, the commit after it is asked.
   The adapter reads the later commits only while a cancelled run is still
   unanswered, and no further than the 20 commits section 3 already allows.
3. **A cancelled run that no later commit answered still holds.** No newer push
   ran that check, so the run was not replaced: somebody stopped it, and that
   is the failure ADR 0115 meant to catch.
4. **Where the branch requires checks, only those count, if any of them ran.**
   The requirement is read from the branch's rule set and its branch
   protection. If it requires none, if none of them ran on this commit, or if
   the requirement cannot be read, every check counts. Branch protection
   answers only an administrator, and answers "none" and "not yours to see" the
   same way. So when it cannot be read, the gate counts more checks, never
   fewer. It never passes on nothing.

## Consequences

- With the gate on, the two tasks Swarm called failed would pass. Their
  cancelled runs are answered by the next push, where the same check passed.
- A check that only reports, and fails on the default branch, no longer holds
  work in a repository that names its required checks. In a repository that
  names none it still does: that repository's own setting is what tells the
  two kinds of check apart.
- One pass may read a few more commits and two branch settings per line of
  work. That is still bounded by the ten tasks and the 60 seconds a pass may
  take.
- Not proven: no Hive has run this with the gate on. Scout's count of 71 was
  made outside Swarm. The rules were checked against the commits it names, not
  against all 71.
