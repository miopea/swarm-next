# 0213 — Only release tags and production records complete work

- Status: Accepted
- Date: 2026-12-07
- Decided by: the operator, 2026-12-07, on two cards. On the first they chose
  "Only v + digits" for which pushed tags complete a task, "On a production
  record" for how web work that ships by a slot swap completes, and "Leave them
  completed" for tasks a package tag had already completed. On the second they
  chose "Every repository" for where a staging record stops completing work.

## Context

Awaiting release completes itself when a pushed tag carries every commit a
task recorded. Any tag counted. A package publish tag carried a web app's
commits and completed ten of its tasks, none of which had reached production.

A whole-task deployment record also completes a task, whatever its
environment. 164 tasks completed on a staging record alone, across nine
repositories. Every one of those repositories also records production
regularly.

## Decision

1. **Only a release tag completes a task.** A release tag is `v` followed by a
   version made of digits and dots (`v6.2.740`, `v1.29.4`). Package tags, stash
   and archive tags, an upstream project's bare versions, and pre-releases
   such as `v2.0.0-rc.1` complete nothing.
2. **A staging record never completes a task.** It is stored as partial,
   whatever scope its recorder gave it, and the tool reply says why. An
   environment names staging when, of the words `production`, `prod` and
   `staging` in it, `staging` comes first.
3. **Completed tasks stay completed.** Nothing is reopened, and no record is
   rewritten.

## Consequences

- Completed means in production, or in a release, in every repository.
- Work that reached only staging waits in Awaiting release until its worker
  reads production and records it.
- A record of something that is not a deployment but mentions staging first
  (for example "six remotes on main, one on staging") reads as staging. Its
  recorder can reword it.
- The rule lives in `swarm-domain`, so it is part of the worker engine build.
