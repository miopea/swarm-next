# 0352 — Work of a worker the operator put to sleep is not Queen's

- Status: Accepted
- Date: 2026-12-30
- Asked for by: Queen, who could not finish a review run.
- Amends: ADR 0241 (what a run must cover) and ADR 0295 (what a sleep holds).

## Context

Ready work assigned to a worker with no live session wakes Queen, and her run
must cover it (ADR 0241). The rule was written for a wake that got lost: the
work sat with a stopped worker and nothing noticed.

On 2026-12-30 six such tasks belonged to workers the operator had put to sleep.
A worker had assigned them, and only Queen's own assignment ends a sleep. The
next move was the worker's, so Swarm refused every hold on them, while the
finish text told her to record one. Every run finished incomplete.

## Decision

1. **Ready work whose worker the operator put to sleep is not on Queen's
   list.** It neither wakes her nor holds her run open. The operator chose the
   sleep, so there is nothing for her to notice.
2. **Everything else still counts.** A worker that merely has no session is the
   lost wake the rule exists for. A sleep Queen recorded is hers to end. A sleep
   on a worker with autostart on counts for nothing, as in ADR 0295.
3. **It comes back by itself.** When the sleep ends and the worker has no
   session, the task counts again.
4. **The finish text names only moves that work.** For assigned work it says to
   wake the worker or assign the task to another, and that no hold covers it.

## Alternative considered

- **Accept a hold on such work.** Rejected: ADR 0246 covers only a task that
  names Queen, so that a hold never hides work a worker owns. It would also ask
  her to record again what the operator's sleep already says.

## Consequences

- Queen is not told of new work a worker assigns to one the operator put to
  sleep. The board still shows it, as "Assigned worker is not running".
- Shared work is unchanged: with none of its workers live it is Queen's, and a
  hold covers it.

## Evidence

- `work_of_a_worker_the_operator_put_to_sleep_holds_no_run_open` (store): the
  run finishes completed, and the task counts again once the sleep ends. It
  fails with the rule removed.
- `work_of_a_stopped_worker_or_one_queen_put_to_sleep_still_counts` (store).
