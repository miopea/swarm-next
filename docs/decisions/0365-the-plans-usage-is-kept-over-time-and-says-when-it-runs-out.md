# 0365 — The plan's usage is kept over time, and says when it runs out

- Status: Accepted
- Date: 2027-01-02
- Amends: ADR 0238, decision 5 ("It is never written down")

## Context

With 14% of the week left, the operator asked whether it would last the night
and how much each of the last five hours had used. Nobody could say. Swarm read
the percentage every few seconds and kept only the newest, so the best answer
was an estimate from token counts. They asked for the percentage to be tracked
over time, "so we can get a rough idea of when it would be used up".

Measured on this Hive while building this: readings from different sessions
went 89, 88, 89 within fifteen seconds. One session lags another by a response,
so a rise is not always use.

## Decision

1. **Each new high is kept.** `plan_usage_marks` holds one row for each new high
   of each window, account and reset time, with when it was first and last read.
   An unchanged reading moves the last-read time at most every five minutes, so
   a week is at most about a hundred rows. A lower reading in the same window is
   a lagging session and is not kept. Rows go 35 days after their window resets.

2. **Two accounts, or two weeks, are never one line.** A period is one account's
   window up to one reset. Reset times within half an hour of each other are the
   same one. The period shown is the one read last. The account is kept as a
   digest, because it only has to tell two accounts apart.

3. **A silence is spread, and marked.** Readings come only while a Claude worker
   is working. What was used between two readings is shared out evenly over the
   time between them, and when that is more than 15 minutes the hours say so. An
   hour before the first reading is absent, not zero. A window starts with
   nothing used, which counts as a reading when the first real one came within a
   day of it.

4. **The estimate uses the recent pace.** The weekly limit is judged by its last
   five hours, and the five-hour one by its last hour. The pace changes between
   day and night, so a week's average would be wrong at both. There is no
   estimate when the readings cover less than an hour (20 minutes for the
   five-hour limit), when less than a whole point was used and one more would
   change the answer, or when the newest reading is over an hour old. The page
   always calls it an estimate.

5. **Where it shows.** The header's details and the phone's System panel say
   whether each limit lasts. Settings, Workers, Plan usage shows the last twelve
   hours and each day of the week.

6. **Workers and Queen can read it** with `swarm_read_plan_usage`: the last 24
   hours and the estimate. It names no account and no plan.

## Rejected

- **Averaging the whole week.** See decision 4.
- **Keeping every reading.** A reading comes every few seconds, and says nothing
  new until the percentage moves.
- **A warning when it will run out before the reset.** It was not asked for. The
  operator decides whether they want one.
- **Naming the projects that used the most in each hour.** Token counts are kept
  by day, so it needs its own record. Provider usage shows them by day.

## Consequences

- History starts when a Hive first runs this. The first week is broken down from
  that moment only, and the page says so.
- Schema 292 adds the table. The worker engine does not change.
- If Claude gives back allowance without moving the reset time, the percentage
  falls and no new high is seen until it passes the old one. Until then the
  header is right, and the estimate stops after an hour.
- Whole percents make a short or quiet stretch coarse: one point either way.

## Not proven

- The five-hour limit has not been seen for real. This Hive's plan has none.
- Straight after an account switch a running session may still report the old
  account's numbers under the new name (ADR 0238). Its reset time usually
  differs, and then it is kept as a separate line.
