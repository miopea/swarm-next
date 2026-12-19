# 0324 — A check stays with its work, and only a fail makes a task

- Status: Accepted
- Date: 2026-12-19
- Asked for by: the operator, who found follow-up checks on the board beside
  the work people could pick up: "follow-up checks, waiting on people stuff
  should be on the proof board not saved as tasks. Where are the ready tasks, I
  don't see them." And: "Ready tasks should be in the shared pool so they are
  picked up properly", "same with waiting tasks".
- Replaces: the Check task of ADR 0222, with its hold (ADR 0225) and its hand-in
  by a move to Review. The Check line, its clock and its rules stay (ADR 0232,
  0233, 0235, 0261).
- Amends: ADR 0282, for Blocked work nobody has started.

## Context

A handoff's Check line filed a task of its own. Measured on one Hive on
2026-12-19, over the eleven days since ADR 0222:

- 452 Check tasks were filed. 333 passed, 29 failed, 60 were given up and 25
  were open.
- The median one took 20 seconds from Active to handed in, and nine in ten took
  under four minutes. The longest took 68.
- About 1 in 11 took more than a read: 39 were blocked again after starting.
- One task in the Hive's history waited on a Check, and no release hold did.

So a read of under a minute went through the states, the briefing, the review
and the count of open work that a day's work does. 25 of 185 open tasks were
checks, and they read as work nobody was doing.

Work a worker had blocked before starting it also kept that worker's name until
it was Ready again, so waiting work in a shared repository looked like one
worker's.

## Decision

1. **A Check line files no task.** The check is kept with the finished task,
   with its date and its bar, and shows there.
2. **Swarm gives a due check to a free worker** of the repository, as a message
   on the finished task. First the worker that did the work, when it is free. It
   goes out after work somebody placed first or that is urgent, and before the
   rest. Overdue work comes after it too, unlike in ADR 0291, because a check
   takes a minute. A worker has one at a time, and is handed and briefed on
   nothing else until it answers.
3. **`swarm_record_check_result` answers it.** A pass is a line on the finished
   task and nothing else happens. A fail files one Ready task, with what was
   read, for the repository's workers. The bar is still quoted as written beside
   the numbers read, so a miss cannot be reworded as a pass.
4. **Two more answers, for the 1 in 11.** "Later" brings it back at a time, an
   hour to 30 days away. "Needs work" turns it into one task that says what it
   takes. Queen may drop one with nothing left to read.
5. **An unanswered check never disappears.** One whose message did not arrive in
   30 minutes goes to somebody else, and counts against nobody. One a worker
   rested on for 10 minutes, or had for two hours, is given out again. After
   three workers left it or did not wake for it, it becomes a task. So does one
   in a repository nobody works in.
6. **With nobody of the repository running, its main worker is woken,** or the
   one worker the check names. No other spare worker is woken for a check, the
   operator's limits still decide about a named one (ADR 0250), and one put to
   sleep on purpose sleeps on (ADR 0295).
7. **The open total counts no check.** The board shows them as a number of their
   own that opens the list, and `swarm_list_tasks` counts them apart.
   `swarm_list_checks` lists them.
8. **Blocked work nobody has started returns to shared work at once,** with its
   wait, and comes back Ready for whoever is free. Started work keeps its
   worker's name, and so does work the operator gave to one worker (the
   operator's word, through Queen). So does what only its holder can settle, as
   when Queen returns a task herself (ADR 0316): a wait on her answer, which she
   sends to the worker that asked, and a command card, grant or GO, which runs
   in that worker's session.

## What happens to the Checks already open

The step that adds the tables moves every old Check to the task it reads, under
its old id, with its clock, result and words. An open one's task is closed as
given up, with a note saying where the check went. One that cannot be moved
whole stays an ordinary task: it has a question waiting for the operator, other
work waits on it, or it is already in Review. The old table stays as the record
of which tasks were Checks.

Run on a copy of that Hive's database: 452 moved, 25 tasks closed, and no other
task changed its state, holder or date.

## Waits on people

Nothing new is built. A person's look at a website is an entry on the proof
board (ADR 0322). What the operator must do stays in Needs you, and a wait on
somebody outside stays Blocked with its recheck. Queen ruled this for the other
repositories.

## Limits

- A worker reads production for a check as it did for a Check task assigned to
  it, where the operator has that on. The paragraph that says so now names a
  check too. The auto-mode rule behind it (ADR 0146) still names only the task
  a worker is assigned, and is not changed: a wider permission is the
  operator's to give. In throwaway sessions on Claude Code 2.1.353, the check's
  message with a fictional production read in it ran 4 of 4 with that rule, and
  also 2 of 2 without it, so nothing refused the read, and this does not show
  that the rule covers it. A read that is refused goes to a command card, as
  for a task.
- A folder that is not a git repository has no shared work, so its due checks
  become tasks, as every check was before.
- A check is read by whichever worker is free, who may not have done the work.
  "Stays with me:" keeps it for the one who did.

## Verification

- In the store: one test for each decision above, with the clocks, the early
  answers and the step that moves the old ones.
- Through the agent tools: a handoff with a Check line files nothing; the check
  comes due, is given out and answered; a pass leaves one task and a fail two.
