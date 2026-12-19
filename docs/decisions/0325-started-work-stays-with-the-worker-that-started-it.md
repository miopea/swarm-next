# 0325 — Started work stays with the worker that started it

- Status: Accepted
- Date: 2026-12-19
- Asked for by: the operator. Asked whether Swarm may give pushed, partly done
  work to a free worker after 15 minutes, they chose "Stop handing over work
  that has commits".
- Replaces: ADR 0315 (started work waiting behind a busy worker goes to a free
  one) and ADR 0321 (without waiting for a free sibling).
- Restores: ADR 0282, decision 6, beside ADR 0316.

## Context

Since ADR 0315, Swarm returned started work to its repository's shared work
when it had waited 15 minutes behind a busy holder and its recorded commits
were pushed. Whoever was free then took it.

On one Hive it did that 6 times in the 30 hours from the first, for 5 tasks. One
task went through three workers that way. A worker that takes such work starts
from a half-done branch, without what the first worker had learned.

ADR 0324 sends the larger part of the wait to whoever is free: work nobody has
started, Ready or Blocked. The question was only about work somebody has begun.

## Decision

1. **Swarm gives no started work to another worker.** It waits for the worker
   that started it, however long that worker is busy on something else.
2. **Work nobody has started is shared,** as ADR 0282 and ADR 0324 have it.
3. **Queen can still return one task a worker holds** (ADR 0316). Its commits
   must be pushed, and the brief of the worker that takes it names the branch.

## Consequences

- Started work behind a busy worker waits longer again. Before ADR 0315 such a
  wait was 99 minutes on average, over 249 of them in seven days. A task that
  cannot wait is Queen's to move, one at a time.
- The pass that read git once a minute for these tasks is gone.
- A started task that Swarm had already returned stays in the shared work, and
  goes to whoever is free.
- The table from ADR 0315 stays. Queen's return writes the pushed branches to it.
- No schema change. No change to the worker engine build.

## Removal condition

None.

## Verification

- In the store: work with recorded commits, back from a block or set aside,
  stays with its busy worker for seven days while a sibling rests, and the
  sibling is given the work nobody started.
- That test covers the store, which never moved started work by itself. It would
  not catch the old pass coming back, because that ran in the API. Its code is
  deleted, and the API now starts as many background services as it may own, so
  one more stops it at boot.

## Check

On a development Hive, over one day: started tasks that Swarm moved from one
worker to another by itself. None may be.
