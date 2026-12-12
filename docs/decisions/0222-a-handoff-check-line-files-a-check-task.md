# 0222 — A handoff's Check line files a Check task

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in an interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decisions 1 and 2). They
  ruled that finished work closes, and the watching becomes its own Check
  task that Swarm files from the handoff.
- Amended by: ADR 0225. A check holds its task only until its time, and a
  wait on someone set on top of it decides its lane.
- Amended by: ADR 0232. A check counts from when the change went live, the
  earliest among the deployments that start it, not from when it was
  recorded.
- Amended by: ADR 0233. A Check whose bar is a count may say "at once",
  and is due when its deployment is recorded.
- Amended by: ADR 0235. A fail is handed in once the Check has started, and
  a pass before its time cites the operator's answer on a card on the Check.
- Amended by: ADR 0261. A Check whose task closes with no deployment that
  starts it counts from the closing, or closes with an abandoned task.
- Amended by: ADR 0282. Where workers share the repository, a due Check and
  the follow-up of a failed one go to whoever is free. A fourth line, "Stays
  with me:", keeps the Check with the worker that did the work.

## Context

Work whose last done-when line was "watch it run for a day" had nowhere to
go. A worker held it in Review or blocked it on a date. Either way finished
work sat open, a date with nothing behind it hid among real waits, and when
the day came nobody had written down what result would count. A miss could
then be read as good enough.

The interview settled the shape:
- the work closes like any finished work;
- the measurement is a separate task, filed by Swarm from the handoff, so it
  cannot be forgotten;
- its clock starts at the deployment, not the handoff;
- the bar is written before any numbers exist.

## Decision

1. **A move to Review or Awaiting release may carry a Check line.** It has
   three parts:

   ```
   Check: <what to read>
   After: <n hours, days or weeks> from the <development|production> deployment
   Pass when: <the result that counts as the fix working>
   ```

   - It is recognised when "Pass when:" appears, or "Check:" and "After:"
     appear together. A lone "Check:" line, which past handoffs used for CI
     results, is left alone.
   - A line missing a part, an After Swarm cannot read, or one outside one
     hour to 30 days refuses the whole move, with the form. Nothing is
     written.

2. **Swarm files one Check task in the same move.**
   - Its title is "Check: <the original's title>". Its description carries
     the three lines and how to close it.
   - It is assigned to the worker who did the work. A task Queen holds files
     its check unassigned, for her to route.
   - It is linked to the original, and the original's history notes it.
   - Handing the same work off again with the same Check line files nothing
     new while the first check is open.

3. **It waits for its deployment, then for its time.**
   - It is filed Blocked with no date. It sits in Scheduled, reading "Starts
     after the production deployment", and nobody owes a move: not its
     worker, not Queen, not the blocked-work alarms.
   - **Production** starts at a deployment recorded on the original that
     names production, or at the one that completes it. That is how the
     release tag sweep records a release.
   - **Development** starts at any deployment recorded on the original
     except staging.
   - **Staging** starts neither (ADR 0213).
   - A deployment recorded before the handoff starts the clock at filing.
   - Starting the clock records a date wait at the deployment time plus
     After. The task comes back Ready to its worker then, as any dated task
     does (ADR 0119).

4. **A Check task closes on its own handoff, quoting its bar.** Its worker
   moves it to Review with:

   ```
   Read: <what you read, with its numbers>
   Pass when: <the bar exactly as filed>
   Result: pass or fail
   ```

   - A Read line with no number, a reworded bar, or no result is refused.
     The refusal gives the bar as filed.
   - A result handed in before the check is due is refused, and so is one
     before its deployment. The refusal says how long is left.
   - Moving an open Check task to Awaiting release is refused: it closes on
     its result.
   - Swarm records the result and an empty commit report. The sweep that
     settles reviewed work which built nothing then completes it.
   - A pass notes the original.
   - A fail also files one follow-up task, Ready and assigned to the same
     worker. It is linked to the original and carries what the check read.
     The original keeps its history, and Completed stays final.

5. **Storage.** Schema 249 adds `task_checks`, one row per Check task:
   - what it checks, its three lines, and when it was filed;
   - when its clock started and when it is due, both set or neither;
   - its result, and its follow-up, which only a fail can have.

   The task projection carries it as `check` on the task. The board reads
   its lane from it.

## Consequences

- A Check line written in a handoff is never lost, and its bar cannot move
  after the numbers are in.
- The operator can still return a Scheduled Check task early by moving it to
  Ready. Its worker cannot hand in a result before it is due, and blocks it
  again until then. The refusal says when. Open question: should an early
  return by the operator lift that? See `docs/09-open-questions.md`.
- Nothing yet records a development deployment when this Hive reloads from
  its checkout. Until something does, a development check starts when a
  worker records that reload as a deployment on the original. Starting it
  at the reload is the next slice.
- Shared work never carries a check, so the Apiary pulse counts it as
  before.

## Removal condition

None. This is the Check task.
