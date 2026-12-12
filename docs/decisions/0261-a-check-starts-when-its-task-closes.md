# 0261 — A Check starts when its task closes

- Status: Accepted
- Date: 2026-12-12
- Asked for by: the operator's report of a growing pile of blocked tasks, which
  turned out to be Checks that nothing could start.
- Amends: ADR 0222, decision 3, and ADR 0232, decision 2. A Check still counts
  from its deployment. One whose task closes without that deployment now counts
  from the closing.

## Context

A Check waits until the deployment it names is recorded on the task it checks
(ADR 0222). Some finished work never gets such a record. The common case is a
write to production data: it has no commits, so the sweep closes its task as
"nothing to deploy", and no deployment is recorded. The Check then waits on a
closed task, with no date, no open prerequisite and nobody told.

Measured on one Hive on 2026-12-12: 26 Checks had waited that way, the oldest
for over 14 hours, until a worker recorded the 26 deployments by hand. Of those
26:

- each was a real production write, and its task closed 13 to 228 seconds after
  it;
- the worker reported "no commits" 0 to 14 seconds **after** handing the task
  off;
- 23 passed as soon as they could be read, and 3 were still counting their
  time.

## Decision

1. **Completed: the Check starts.** When a task is completed, each of its Checks
   that no deployment has started counts from the closing. This holds whoever
   closes it: the sweep, Queen, the operator, or a release, where the Check
   counts from the release's go-live. A note on the Check says so.
2. **Abandoned: the Check closes.** A Check still waiting when its task is
   abandoned is abandoned with it, because nothing shipped. One already counting
   from a real deployment runs on.
3. **A recorded deployment still counts.** Recorded after the closing with an
   earlier go-live, it moves the clock back, as ADR 0232 does.

Both happen in the transaction that closes the task, so no Check can be left
waiting on a closed task.

## Rejected

- **Refusing the handoff until the write is recorded as a deployment.** At the
  handoff Swarm cannot tell a data write from code that ships later, because the
  report of no commits comes after it. Refusing every handoff without a
  deployment would refuse ordinary code.
- **Keeping the task in Review until somebody records the deployment.** It is
  one more step for work that is finished, and the Check already reads whether
  the write is live.
- **A list of stuck Checks for Queen.** With this rule there are none to list.
- **A step at the upgrade for Checks already stuck.** The Hive measured had one
  left at its upgrade. Recording the deployment on the closed task starts its
  Check, as it did for the 26.

## Consequences

- A clock started at a closing is later than the go-live by the time the handoff
  took, so a window never closes early.
- If a task is completed though nothing changed, its Check comes due and its
  worker reads that the bar fails. That is what a Check is for.
- A Check on development, on a task released to production with no development
  deployment recorded, starts at the release. It used to wait for good.
- No table, tool argument or worker engine change.

## Tests

`task_checks.rs`:

- a data write handed off with a Check, reported as no commits and closed by the
  sweep: its Check is due, returns to its worker and is handed in as a pass;
- a deployment recorded after the closing moves the clock back;
- a production release starts the development Check it never reached;
- an abandoned task takes its waiting Check with it, and leaves a running one.
