# 0220 — The line under a worker's name says what it is doing

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in an interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decision 9). They asked for
  the line to show what the worker does, and to keep every task type in the
  counts line.

## Context

The line under a worker's name showed the task `workerWork` picked as
current: the Active task, else the first Ready, Review or Blocked one. That
answers "what does it hold", not "what is it doing". On the day of the
interview, a worker's line showed a blocked umbrella as its current task. A
Buzzing worker's line showed only the title of a Scheduled task. Neither said
what the worker was doing.

Work the board cannot see showed least of all. A worker busy with no Active
task read like any other.

## Decision

1. **The title line is read from the worker, its tasks and what it asks.**
   One web function, `workerTitleLine`, in this order:
   - its **Active task's title**;
   - **"Asking you: …"**, naming the permission prompt's tool, or its oldest
     pending question to the operator, or "a question in its terminal";
   - **"Working with no task Active"**, flagged in the warning colour, when
     it is busy without an Active task. That covers Buzzing, Resting with
     something still running, and a pending decision while its terminal
     works;
   - **"Back <time>: <title>"** for its soonest task that comes back by
     itself (Scheduled or Waiting on others, ADR 0219), or **"Nothing
     waiting"**, when it rests.
2. **The rest keep the line they had.** A sleeping worker, Queen, a worker
   the operator is with, and a blocked worker are not described by these
   rows. They keep the task title or the line they showed before.
3. **The spec's "Resting · " prefix is dropped.** The state word beside the
   name already says Resting. The rail is narrow, and the prefix cut the
   title off. "Next back" became "Back" for the same reason.
4. **Every worker surface uses it.** That means the desktop roster, the
   phone's worker picker and the collapsed picker's second line. The roster
   and the picker flag untracked work alike.
5. **The counts line is unchanged.** It already keeps every task type, and
   ADR 0219 added Waiting on others to it.

## Alternatives considered

- **Pick the current task differently.** No task answers "busy with nothing
  Active", or "asking you". The line had to read the worker as well as its
  tasks.
- **Compute it on the server.** Every input is already on the page: workers,
  tasks and decisions. A server field would only repeat them, and could
  disagree with the pill beside it, which the page computes.

## Consequences

- A Buzzing worker with no Active task is visible at a glance. That breaks
  the "go Active on pickup" rule, and the flag is the board's view of it.
- The line can name a permission prompt's tool only when the engine read one
  (ADR 0206). Otherwise it says "a permission prompt".
