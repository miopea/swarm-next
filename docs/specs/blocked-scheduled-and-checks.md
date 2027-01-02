# Blocked, Scheduled, Waiting on others, and Check tasks

Status: Agreed in the operator interviews of 2026-12-08 and 2026-12-09.
Partly built. Amends ADR 0210 (lanes) and ADR 0211 (tabs) when built; each
numbered decision below needs its ADR then. The fourth interview, on
2026-12-09, replaces decisions 5 and 6 and amends ADR 0219.

**Changed on 2026-12-19 by ADR 0324:** a Check files no task. It is kept with
the finished task it reads, Swarm gives it to a free worker when it is due, and
only one that fails makes a task. Where a decision below says "Check task",
read "check": its line, its clock, its bar and its early answers are as decided
here. What was decided about where a Check task sits on the board (parts of
decisions 2, 5 and 13, and the edge case of a deployment that never comes) no
longer applies, because a check is not on it.

## What the states mean, in the operator's words

- **Ready** is work queued up.
- **Active** is the current task.
- **A date** is there only because a date is assigned to the task, such as
  "Check after Dec 20".

Everything below follows from those three.

## What prompted it

A snapshot of the live board at about 02:00Z on 2026-12-08 had 60 tasks in
Scheduled out of 177 open:

| Kind | About | Examples |
| --- | --- | --- |
| A date someone assigned | 37 | launch holds, an operator pause until a date, a season hold, a vendor's patch day, monthly rechecks |
| Someone off the board | 15 | a stakeholder's answers, a store review, a first real transaction, a scheduled live event |
| A fix already live, held for a day of traffic | 8 | delivery timings, prompt counts, token logs |

The board misled in four ways:

- **A worker parked build work behind a date** because it chose to do
  something else first. Nothing outside held the work. The worker took it
  back only when the operator asked why it was waiting.
- **Measurement windows sat in Scheduled.** These were fixes already merged
  and running, held open for a day of traffic. They read as waiting when the
  work was done.
- **The card showed a blocked task as the worker's current one.** A worker
  with nothing Active or Ready showed a blocked umbrella task under its name.
  Another worker was Buzzing with only a scheduled task, and its card showed
  that task's title, so nothing said what it was really doing.
- **Short waits made Blocked flicker.** A wait on another task whose own
  wait is a date showed as Blocked. So did each wait on Queen's merge GO,
  which usually clears in minutes.

## Decisions

### 1. Finished work closes; the measurement is its own Check task

Work whose remaining done-when is only "watch it run for a while" is
finished. It moves on as finished work does: Review, then Awaiting release
or Completed. The watching becomes a separate **Check task**.

### 2. Swarm files the Check task from the handoff

The worker's move to Review or Awaiting release may carry a Check line with
three parts:

```
Check: <what to read>
After: <how long> from the <development|production> deployment
Pass when: <the result that counts as the fix working>
```

- **Swarm files the task.** It files one Check task linked to the original,
  assigned to the same worker. It is one move, so the check cannot be
  forgotten.
- **Any worker of the repository may read it.** Where two or more workers
  share the repository, a Check that comes due goes to whoever is free
  (ADR 0282). A fourth line, `Stays with me: <what only you have>`, keeps it
  with the worker that did the work.
- **Pass when is required.** It is written before any numbers exist. The
  Check task closes by quoting it next to the numbers it read, so a miss
  cannot be reworded as a pass.
- **The clock starts at the deployment, not the handoff.** Swarm starts it
  when the named deployment is recorded: a development reload on the
  Keeper, production for an app. A fix that ships late is not checked before
  it is live.
  - Until then the Check task sits in Scheduled, reading "starts after the
    production deployment".
  - Nobody acts on the Check task itself. The release is tracked on the
    original, in Awaiting release.
- **When the time comes,** the Check task becomes Ready, like any dated task.
- **A failed check** closes with its numbers and files a follow-up task
  linked to the original, assigned to the same worker. The original keeps
  its history. Completed stays final.

### 3. A wait on Queen's merge GO is Review

Finished work that waits on Queen's GO goes to Review with its Check line,
not to Blocked. Her GO, then the merge, moves it on: to Awaiting release
when unreleased, or to Completed when a whole-task deployment is recorded.

To settle when building: merged Review work has to reach Awaiting release
without a Queen move. Workers cannot make that move today.

### 4. A date must cite who assigned it

A wait of the form "Blocked until: <time>" is refused unless it cites one of
these sources:

- a resolved operator decision, by id;
- a Queen message on that task, by id;
- the task's own text naming the date, such as "not before Dec 16".

Swarm checks that the cited record exists and says what the wait claims. A
refusal says how to fix it: leave the work Ready, or hand it off with a
Check line.

- **Check tasks** carry their own source, the Check line.
- **A Recheck time** on a wait for someone off the board is a cadence, not a
  date hold. It needs no source.
- **A worker cannot assign itself a date.** What it would have dated stays
  Ready, or becomes a Check task.

### 5. Three tabs where there were two

> Replaced by decisions 16 to 22. What each tab holds changed: Blocked is
> only a wait on another task, and Waiting on holds every person.

- **Blocked** means someone on the board has to act: another task, a
  decision, Queen, the operator, or nothing named.
- **Scheduled** holds assigned dates and Check tasks only. It is sorted
  soonest back first.
- **Waiting on others** holds waits on someone off the board. Each row says
  who it waits on and when it is rechecked. The operator can tell "chase
  them" from "nothing until Dec 16".

The worker card's counts, the board's badges and the Steward pulse count the
three apart. The pulse gains a field for Waiting on others. As in ADR 0210, an
older reader ignores the field and an older Keeper reads as 0.

### 6. A chained wait takes the lane its chain ends in

> Replaced by decision 16. A wait on another task is Blocked, wherever that
> task's own wait ends.

A task that waits on other tasks follows them to where they end:

- **Every chain ends at a date or a Check:** Scheduled. The row reads "back
  after <task> (<date>)", using the latest of those dates.
- **The chains end off the board, and none needs action on it:** Waiting on
  others.
- **Any prerequisite needs someone on the board to act:** Blocked. That
  includes a prerequisite that is Ready, Blocked, in Review or Awaiting
  release, and one that is Active. A cycle is Blocked too.

The walk is bounded. Each prerequisite is read once.

### 7. A long silence off the board comes to the operator

The third Recheck that finds no answer raises one Needs you item: who it
waits on, what for, and how long it has waited.

- **What counts:** a Recheck is unanswered when the worker re-blocks on the
  same party and the same need.
- **When it clears:** when the task leaves that wait, or when the operator
  presses Done or answers.

### 8. Umbrella tasks close once their pieces are filed

When a task's work is split into its own tasks, the umbrella closes with
links to them. Each piece carries its own Check.

### 9. The line under a worker's name says what it is doing

The counts line keeps every task type, now with Waiting on others. The title
line shows:

| The worker | Shows |
| --- | --- |
| Has an Active task | that task's title |
| Is Buzzing with no Active task | "Working with no task Active", flagged: that is work the board cannot see |
| Waits on the operator | "Asking you: …", naming the question or the permission prompt's tool |
| Is Resting | "Resting · next back <time>: <title>" for its soonest dated or rechecked task, or "Resting · nothing waiting" |

### 10. One pass converts what is already parked

When this ships:

- Measurement waits become finished work plus a Check task.
- Date holds with no cited source go to Queen once, as one list. She cites a
  source for each, or returns it to Ready.
- Umbrellas close with links.

The counts are right the day it ships.

## Settled in the second interview, 2026-12-08

The operator asked why six Swarm tasks sat in Scheduled when they looked
like work to queue up and do one at a time. Each was a Check waiting for a
span of traffic that had not run yet.

### 11. A Check counts from when the change went live

Built as ADR 0232. Recording a deployment late no longer delays its Check:
the record carries the time the change went live, and a later record with an
earlier go-live moves a running clock back.

### 12. A Check whose bar is a count is due at once

- **A count is Ready at once.** A bar read at one moment, such as "0 such
  tasks", can be read as soon as the change is live. Its Check line says so,
  and the Check is due when the deployment is recorded.
- **A span keeps its clock.** A bar over a day or a week of traffic waits for
  it, because its numbers do not exist until the span has run.
- **The open Check on answered waits** has a count for its bar. It is handed
  in on that count, and the spec's build task closes with it.

Built by ADR 0233. A Check line says "After: at once from the
<development|production> deployment". An open Check filed with a time is
handed in early by restating its After that way in its result.

### 13. Check tasks stay in the dated lane, marked

A Check's row says it is a Check and when its window closes, so it is not
mistaken for held build work. There is no separate tab.

## Settled in the third interview, 2026-12-08

The operator asked why one worker's five Scheduled tasks were not being
addressed. Each was waiting out its window. One had already failed, and two
had read enough to judge.

### 14. A broken bar fails at once

A bar like "none in the window" cannot pass once one case breaks it. Such a
Check is handed in as a fail as soon as it breaks, without waiting out its
window. The operator chose "Yes, fail it at once".

Built by ADR 0235. "Result: fail" is accepted once the Check's deployment is
recorded, and the Check task notes it closed inside its window.

### 15. An early pass is the operator's call

A pass before the window closes is not decided by a count of cases. The
operator's words: "I should be asked for my judgement". They chose a card
Swarm checks over the worker quoting them.

Built by ADR 0235. The worker asks on a card on the Check, and hands it in
with "Early: decision <id>". Swarm refuses the hand-in unless the operator
resolved that card, and the note quotes their answer.

## Edge cases settled

- **A Check whose deployment never comes** stays Blocked by its original
  (decision 19). Its original in Awaiting release is where the release is
  chased.
- **A Check line without a Pass when** is refused at handoff, with the form.
- **A task with prerequisites in several lanes** is Blocked (decision 16).
- **The operator returns a Scheduled task early** by moving it to Ready, as
  today. Nothing in this spec changes that.

## Not decided

- What a Check task's title says. A start: "Check: <original title>".
- Whether the worker card counts Check tasks apart from other Scheduled work.
- The exact refusal texts.

## Settled in the fourth interview, 2026-12-09

The operator asked why a task waiting on another task was listed under
Scheduled. Decision 6 had put it there: its chain ended at the Dec 15
go-live date. The operator's words: "A task that waits on another task is
blocked. Standard task management system." They asked to be interviewed on
the statuses as a whole.

At 16:16Z on 2026-12-09, 83 open tasks were in the Blocked state, in three
tabs: Scheduled 60, Waiting on others 17 and Blocked 6. Under the decisions
below they become Blocked 23, Waiting on 19 and Scheduled 41.

### 16. Blocked means another task has to finish first

In the operator's words: "Blocked means another TASK needs to be done to
have this task finished."

- **A wait on another task is Blocked,** wherever that task's own wait ends.
  The row names the task, and its date when it has one.
- **Nothing else is Blocked.** A decision, Queen, the operator and parties
  off the board are Waiting on (decision 17).
- **A Blocked task is not chased itself.** The task it waits on is.

### 17. Waiting on holds every wait on a person or party

- **The tab is renamed "Waiting on".** It holds waits on the operator (a
  decision card or a Needs you item), on Queen, and on anyone off the board.
  Each row says who.
- **Nothing else changes for those waits.** The operator's still show in
  Needs you and Queen's in her queue. Rechecks and decision 7 still apply to
  parties off the board.

### 18. Scheduled holds only dates

- **What it holds:** a date assigned to the task itself, which cites its
  source (decision 4), and a Check task whose deployment is recorded.
- **The name stays Scheduled.** It was left open on 2026-12-08 because the
  tab also held chains and outside waits. Now everything in it has a date.
- **On its date** a task returns to Ready, as before.

### 19. A Check is Blocked by its original until it ships

A Check task cannot start until its original task's deployment is recorded.
Until then it is Blocked by that task. Once the deployment is recorded, it
moves to Scheduled with its due date. Scheduled never shows a row without a
date.

### 20. A wait on a task and a person is Blocked

A task that waits on another task and on a person is Blocked, and its row
names both. Chasing the person starts once the task clears.

### 21. A finished blocker returns the task to Ready

- **Every task it waits on Completed:** it moves to Ready by itself.
- **Any of them Abandoned:** it moves to Waiting on Queen, since what it
  needed never came.

### 22. A block must name what it waits on

Blocking is refused unless it names another task, someone to wait on, or an
assigned date. The refusal says which to give, so every waiting task lands
in exactly one tab. No open task was blocked with nothing named on
2026-12-09, so nothing needs converting.

### Unchanged

Draft, Ready, Active, Review, Awaiting release, Completed and Abandoned stay
as they are. The operator: "All three make sense", of Draft, Review and
Awaiting release.
