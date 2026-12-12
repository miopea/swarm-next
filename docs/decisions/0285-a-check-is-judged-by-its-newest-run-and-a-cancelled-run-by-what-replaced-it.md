# 0285 — A check is judged by its newest run, and a cancelled run by what replaced it

- Status: Accepted
- Date: 2026-12-12
- Decided by: the builder, on a task Scout filed and Queen routed. The task
  left one question to the builder: whether checks a repository does not
  require can hold a task.
- Amends: ADR 0115, section 2 (what counts) and section 3 (which commit).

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

1. **A check is judged by its newest run on a commit,** matched by name, as
   GitHub matches a required check. A later run has the larger GitHub id.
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
