# 0240 — Blocked is a wait on another task

- Status: Accepted
- Date: 2026-12-09
- Decided by: the operator, in an interview on 2026-12-09
  (`docs/specs/blocked-scheduled-and-checks.md`, decisions 16 to 22). They
  said a task that waits on another task is Blocked, as in any task
  management system, and that other waits have their own status.
- Amends: ADR 0219 (replaces its lane rule and the chain walk), ADR 0210 (the
  lanes), ADR 0211 (the tabs).

## Context

ADR 0219 let a wait on other tasks take the lane its chain ended in. A task
whose prerequisite waited on a date was filed under Scheduled, with a row
reading "Back after <task> (Dec 15)". The operator asked why something
waiting on another task was Scheduled. The same rule put waits on Queen, the
operator and a decision in Blocked, beside waits on tasks, while Waiting on
others held only parties off the board.

Two smaller gaps came out of the same interview. A task whose prerequisite
was abandoned never came back: Ready needs every prerequisite complete, and an
abandoned one never completes. And the block guard accepted any link, so a
block could name only a task finished long ago, record no wait, and sit in a
tab that could not say what it waited on.

## Decision

1. **The lane is read from what holds the task.** `BlockedLane::read`:
   - **Blocked**: any prerequisite that can still finish, wherever that task's
     own wait ends. Its own wait does not take it out of Blocked. The row
     reads "Blocked by <task>", with that task's own date when it has one,
     and names the person too when it also waits on one.
   - **Waiting on**: a decision, an operator action, Queen, or a party off
     the board. The row names who.
   - **Scheduled**: its own date, or a date hold from before typed waits.
   - A Check task before its deployment is recorded is **Blocked** by the
     task it checks, and **Scheduled** from its deployment until it is due.

   No chain is walked. A reading looks up the one task its row names, so it
   costs one read however long the chain behind it. The rule stays a pure
   domain function; the store only feeds it.
2. **The tab reads "Waiting on".** So do the status label, the worker summary
   and the Steward pulse. The wire value stays `waiting_on_others`, so a
   Keeper and its members still read each other's counts. The pulse now
   counts Queen, operator and decision waits as Waiting on.
3. **A blocker that will never finish goes to Queen.** When every
   prerequisite that can still finish has completed, the task comes back
   Ready by itself, as before. When the rest were abandoned or removed, its
   links to them are removed, each with a history line, and its wait becomes
   a wait on Queen. Her answer to its worker brings it back Ready by the path
   every answered wait takes; abandoning it is the other answer. A block
   entered from Draft is left to her, as ADR 0152 has it. Removed counts with
   abandoned because neither will finish.
4. **A block names something current.** The guard asks for a prerequisite
   that can still finish, a decision still pending, or a wait named in the
   note: a task, a person or a date. A finished task or an answered decision
   no longer satisfies it, and the refusal says so.

## Alternatives considered

- **Keep ADR 0219's walk and rename the lanes.** The operator rejected it. The
  board should say what holds a task, not where the chain behind it ends.
- **Count an abandoned prerequisite as finished.** Ready would tell its worker
  the work it needed was done, and the store refuses Ready while any
  prerequisite is not complete, so it would have been refused on every pass.
- **A new wire value, `waiting_on`.** Members on older releases would need a
  compatibility path for a word the operator never sees.

## Consequences

- Tasks that waited on dated or outside work move from Scheduled and Waiting
  on others to Blocked. Tasks waiting on Queen, the operator or a decision
  move from Blocked to Waiting on. Who owes the next move does not change,
  so Needs you and Queen's queue are as they were.
- A member on an older release still counts Queen, operator and decision waits
  as Blocked in its pulse, until it takes this release.
- `LaneWalker` and its 256-step limit are gone with the walk.

## Amended 2026-12-13: the worker card counts every wait as one

The board's tabs keep the three lanes. A worker's card in the worker list does
not. It used to read "1 active · 1 review · 8 blocked · 8 scheduled · 7 waiting
on · 1 ready" over "63 shared ready · 7 waiting, no worker". The operator found
that "not clear, duplicate information". Three lane words side by side read as
three kinds of work. "Waiting on" beside the repository's "waiting" read as a
fourth. A worker's own "ready" read as a copy of the shared one.

- The card counts every Blocked task as one "N waiting". Its hover gives the
  lanes in words: "8 on another task · 8 on a date · 7 on a person". The
  summary's other states are unchanged.
- The repository's line starts "Shared:" and uses the same words: "Shared: 63
  ready · 7 waiting". Its waiting hover is built the same way, and adds work
  Queen has not routed. "No worker" goes from the card.
- Where a worker shares its repository, the hover on its own Ready work says
  why that work stays with it: it was started and set aside, the operator gave
  it to that worker, or a Check needs what only that worker has.

The operator chose a line on each card over a header above a repository's
workers. They also chose one waiting count with its details on hover. The
pulse and the board's counts are unchanged, and so is section 2's wording
there.
