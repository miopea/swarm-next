# 0216 — Merged work production already carries waits for no release

- Status: Accepted
- Date: 2026-12-07
- Amended by: ADR 0266. Such work is closed by naming what is left, and it is
  Queen's until then.
- Amends:
  - ADR 0180. Merged work counts as waiting for its release only while no
    production deployment is known to carry its merge.
  - ADR 0205, point 5. Swarm also takes its card down when production is
    found carrying the merge of the work the card hangs off.

## Context

A task can ship in pieces. Each piece's deployment is recorded as partial, so
the task is not closed, and it waits in Awaiting release until its remaining
pieces or checks are done.

ADR 0180 and ADR 0205 count merged work as waiting for its release from when
it merged. They never look at deployments. So once a task's merge has reached
production, it still raises Queen's row, the releaser's reminder and, an hour
later, the operator's card.

On 2026-12-07 one task on this Hive raised the card eight times in one day.
Its merge reached production in deploys on 12-06 and 12-07, and three partial
production records say so. The operator pressed Release it each time. Each
answer restarted the wait, and the card came back about two hours later. Four
other tasks in the same repository were carded the same way.

The records do not name the merge commit. They name the commit each deploy
served, and that commit contains the merge. Only git can tell.

## Decision

1. **The release sweep asks git.** For each live stay whose work has merged,
   the sweep takes the task's newest deployment records that name production,
   eight at most. It asks git whether any of them names a commit at or after
   the merge. The first one that does is stored on the stay as `served_by`.
   - A commit name is a word of 7 to 40 hex digits in the record's reference,
     four per record at most.
   - A name git cannot place, such as a run number or another repository's
     commit, counts for nothing.
   - Each sweep reads the stay again, and what git says then is what holds.
2. **Production means a record naming production.** Of the words
   `production`, `prod` and `staging`, production must come first. This is
   stricter than ADR 0213's "does not name staging". A development build
   reloaded from a checkout, or a bare word such as `release`, has not reached
   the people a release is for.
3. **A served stay waits for nothing.**
   - It raises no row and no reminder.
   - A row raised before it was found serving clears.
   - It is not named on a card, and no card hangs off it.
   - A pending card that hangs off it is withdrawn by Swarm with a reason
     saying production already carries that work. Other merged work in the
     repository that still waits raises its own card.
4. **Work production does not carry still raises all three**, as before.

## What this does not do

- It does not complete the task. A partial record still says the task owes
  something, and the task stays in Awaiting release until a whole-task record
  or a release tag closes it.
- It does not trust a record's words. A record naming production without a
  commit git can place at or after the merge serves nothing.
- It does not see squash or rebase merges, as before.
- It does not change the slow-tail measurement. A served stay that stays
  parked for days still counts toward its repository's 90th percentile.

## Consequences

- Schema 246: `release_waits.served_by`, NULL on every stay already read. The
  next sweep reads each live stay again.
- `swarm_domain::deployment_names_production`, beside
  `deployment_names_staging`. This is a worker engine change, because the
  engine is built from `swarm-domain`.
- `RELEASE_CARD_SERVED_WITHDRAWAL` is the reason given when Swarm takes a
  card down for this.

## Evidence

- A real-git test:
  - a record naming a later main commit serves the merge, in full or
    abbreviated, and so does a record naming the merge itself;
  - a commit before the merge, the pull request's own head, a commit beside
    it, a name git cannot place, and words alone do not.
- Persistence tests on a real SQLite store:
  - only records naming production are offered to git;
  - a served stay raises nothing, and a row raised before clears;
  - the same stay read again without a serving record raises its row;
  - a pending card is withdrawn with the served reason, and nothing is due
    for that work again.
- Each guard removed in turn fails a test: the waiting filter, the
  keep-live rule, the card withdrawal, the production filter, and the
  direction of the ancestry check.

## Not proven

- No Hive has read a served stay yet. The first live check is the next sweep
  after a reload, on the task that was carded eight times.
