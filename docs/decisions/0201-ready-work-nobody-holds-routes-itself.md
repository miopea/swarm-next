# 0201 — Ready work nobody holds routes itself

- Status: Accepted on 2026-12-06. It extends ADR 0198 and ADR 0200 to work
  nobody has routed.
- Date: 2026-12-06
- Asked for by: the operator, on 2026-12-06, in chat. "I told the queen to
  move things and nothing moved." Offered a choice, they chose "Ready routes
  itself", and then: "she should know to do that going forward as part of our
  fix".
- Relates to: ADR 0198 (workers in one repository share its untouched work),
  ADR 0200 (untouched work stays shared among workers of one kind), ADR 0173
  (Queen's paced deliveries).

## Context

Swarm delivers two kinds of Ready work: work a worker holds, which it
briefs, and Shared work, which it hands to a resting worker of the
repository (ADR 0198). A Ready task with neither stays where it is until
something routes it, and only Queen did.

On 2026-12-06, asked by the operator to move work along, Queen moved 22
drafts to Ready in ten minutes. 21 had no holder and were not Shared, so none
of them moved. At that point 37 Ready tasks had nobody: 14 in repositories
two or more workers share, 21 in repositories with one worker, and 2 where
no worker works. Routing them waited on Queen's next turns, and her automation
runs were then waiting 25 to 84 minutes behind other deliveries.

Queen did not need to choose anything. The routing came straight from the
workspace each task names: the pool where there is one, or the one worker
where there is not.

## Decision

1. **A Ready task nobody holds, and that is not Shared, is routed by the
   repository its workspace is worked in.** The repository is that of a
   worker whose folder the workspace is: a current worker first, otherwise
   an archived one. A folder's path need not lie inside its repository's
   directory, so the path alone cannot say which repository it is.
   - Two or more counting workers there (ADR 0198, Decision 1): the task is
     Shared, as an assignment without a pin would make it, and stays in the
     folder it names.
   - Exactly one: it is assigned to that worker, who is briefed as on any
     assignment.
   - None: it stays unrouted, in Queen's queue as before.
2. **Started work in a shared repository stays Queen's.** Its branch is in
   one worker's folder, so handing it to whichever worker is free would be
   wrong. Queen assigns it to the worker whose folder holds it.
3. **It happens when Queen makes the task Ready, and on every delivery
   pass.** Queen's answer says what happened: `routing` is `shared`,
   `assigned` or `unrouted`, and `unrouted` comes with `what_to_do`. The pass
   catches work made Ready by any other route, such as the operator's board,
   a cleared wait or a finished prerequisite, and work that was already
   Ready. Routing on a pass happens before hand-overs, so work it shares can
   be handed over in that same pass.
4. **The history line says who routed it and why.** It is written by Swarm
   and names this decision.
5. **Queen can still route anything elsewhere.** Her assignment replaces
   Swarm's, as any re-assignment does. The tool description for moving work
   to Ready and her block-recovery procedure say that routing happens by
   itself, and that assigning is hers only when the answer says `unrouted`.

## Consequences

- Ready work in a repository with workers reaches one of them within a
  pass, with no turn of Queen's in between.
- A one-worker repository's Ready work is assigned even while that worker
  is stopped. It then shows in Queen's unreachable assignments, as her own
  assignment to a stopped worker would, and her answer tells her to start
  the worker.
- The pass reads only the work it can route. What stays Queen's is not read
  again on every pass. At most 64 tasks are routed per pass, each in its own
  transaction.
- No schema or domain change, so the worker engine build is unchanged. The
  tool's arguments are unchanged; its description and its answer are new.
