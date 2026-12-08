# 0232 — A Check counts from when the change went live

- Status: Accepted
- Date: 2026-12-08
- Asked for by: the operator. Seven Check tasks were in Scheduled, and they
  said these were tasks that could be done now. Most could.
- Amends: ADR 0222, decision 3. A Check still waits for its deployment and
  then its time. The time now counts from when the change went live, not
  from when someone wrote down that it had.
- Amended by: ADR 0233. A Check whose bar is a count is due at its
  deployment, with no time after it.

## Context

A Check task's clock starts at a deployment recorded on the task it checks,
and it is due After from that deployment's time (ADR 0222). The store kept
two times for a deployment, when it went live and when it was recorded. The
operator's route could give the first. The worker tool could not: it stamped
every record with the moment it was called.

On 2026-12-08 five deployments were recorded on request, 14 to 40 hours after
their changes went live on this Hive. Each record said in its own words when
the change had gone live. Every Check still counted from the recording:

- one whose 24-hour window had already closed was due a day later;
- three whose windows closed overnight were due the next afternoon;
- a week-long window that closes on the 13th was due on the 15th.

A Check refuses a result before it is due, so nobody could hand them in.
They sat in Scheduled while the work they waited for was already possible.

There was also no way to repair a clock. Recording the same deployment again
returns the first record, and a running clock never moved.

## Decision

1. **`swarm_record_deployment` takes `deployed_at`,** a UTC time such as
   `2026-12-06T23:00:31Z`.
   - Left out, it means now, as every record meant before.
   - A time still to come is refused, and so is one that is not a time.
     Nothing is recorded.
   - The tool tells a worker recording after the fact to give it, and why.
2. **A Check counts from the earliest go-live among the deployments that
   start it.**
   - A Check filed after its deployments starts at the earliest one it
     names, where it used to take the latest.
   - A deployment recorded later with an earlier go-live moves a running
     clock back to it. Its due time and the date it waits on move together,
     and the Check task notes the change. A window that has already closed
     is due at once.
   - A clock never moves later, and one with a result never moves.
   - Only the date wait the clock set moves. A wait the Check's worker set
     on someone keeps its own date.
3. **The five late clocks are repaired the same way.** Each is recorded
   again with the time its change went live. No data is rewritten by hand.

## Rejected

- **A one-off database correction for the five.** It fixes five rows and
  leaves the next late record with the same problem and no remedy.
- **Swarm working out the go-live itself.** That is right where Swarm has
  the evidence, and it does not keep it. No table records which revision
  this Hive ran when, and workers deploy to systems Swarm cannot see. The
  worker knows, and already writes it in the reference.
- **Refusing a go-live before the task was filed.** Work is sometimes filed
  after it shipped. Refusing a true time is worse than trusting a recorded
  claim that Queen reads beside its reference.

## Consequences

- A deployment recorded late, with its go-live, gives its Check the due time
  it would have had if recorded on time.
- A worker who forgets can repair it by recording again with the right time.
- The tool surface moves to revision 53, because the tool accepts a new
  argument.
- Nothing in the worker engine changes. The change is in the API and the
  store.

## Not proven

- The repair of the five live Checks is proven only after this reaches the
  Keeper and each is recorded again.
- Starting a development clock at the reload that carries the change is
  still not built (ADR 0222, Consequences). Until it is, a worker records it.
