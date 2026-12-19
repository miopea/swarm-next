# 0315 — Started work waiting behind a busy worker goes to a free one

- Status: Superseded by ADR 0325. The record of pushed branches stays, for
  Queen's return (ADR 0316).
- Date: 2026-12-18
- Asked for by: the operator, on 2026-12-17, in chat: "Is there any reason a
  task should stay with a worker when it is moves to waiting or should always
  move back to the shared pool?", and "same with ready, trying to see why a
  ready task would ever sit with a worker instead of the shared pool". On the
  measurement below they chose "Build, after 15 min": the task moves only once
  it has waited 15 minutes behind a busy holder and its work is pushed. Asked
  how to tell that it is pushed, they chose "Recorded commits only".
- Amends: ADR 0282, decision 6 ("Started work never returns").
- Relates to: ADR 0198 (shared work), ADR 0270 (started work set aside stays
  with its worker), ADR 0287 (a hand-over starts as its brief lands), ADR 0298
  and ADR 0302 (work blocked while Active comes back to its worker), ADR 0304
  (a hand-back moves its task out of Review).

## Context

In a shared repository, Ready work nobody has started belongs to all of the
repository's workers (ADR 0282). Started work stays with the worker that
started it, because its branch is in that worker's folder. That holds while the
worker is free. When the work comes back Ready from a block and its worker is
Active on another task, it waits until that task is done. A sibling that is
free meanwhile does not take it, because the work is not Shared.

These figures come from seven days of this Hive's shared repositories, read
from the store:

- 535 started tasks came back Ready from a block entered while Active. In 249
  of them the holder was busy, and those waited 99 minutes on average before
  the holder started them again. Work whose holder was free waited 27 minutes.
- Read minute by minute, a sibling was free at some point during the wait in
  66 of the 311 returns behind a busy holder. Those 66 are an upper bound,
  because a free sibling takes the ranked queue first.
- In 31 of them a sibling was free after the work had waited 15 minutes and
  while its holder was still busy. Most of those were held by something that
  binds them to the holder:
  - 22 had no commit recorded on the task;
  - 4 had a command grant still to run;
  - 2 had a hand-back still owed;
  - 2 had a card still pending;
  - 1 had a GO still to run.
- 4 had none of those. They would have moved, and waited 141 minutes each
  for their holder.

Swarm can show that work is pushed only from the commits recorded on the
task. Without a recorded commit, the work may be in the holder's folder,
uncommitted or on a branch nobody named. A sibling would then redo it.

## Decision

1. **Started work can return to its repository's shared work.** It returns
   when all of these hold:
   - it is Ready and its last move, back from a block or set aside, was at
     least 15 minutes ago;
   - its holder is Active on another task;
   - another worker of the repository is resting, free, and would take it
     before its own work, as a hand-over reads it (ADR 0265);
   - every recorded commit is pushed: each local branch in the holder's folder
     that holds one has its tip on a remote branch, and a commit on no local
     branch is on a remote branch.

2. **What binds work to its holder keeps it there.** Each of these keeps the
   task with its holder:
   - the operator chose the holder;
   - a pin, including a Check's "Stays with me";
   - a hand-back the holder still owes;
   - a command grant or GO still to run in the holder's session;
   - a card still pending on the task;
   - a prerequisite still open;
   - no recorded commit.

   Nothing that belongs to a worker or its session is moved to another.

3. **The worker that takes it is told where the work is.** The history line
   names the earlier holder and the pushed branches. The brief to the worker
   that takes it says the task started with another worker. It names the
   branches to fetch, and says to read the history for where the work
   stopped. The branches are kept beside that history line, so the brief does
   not parse prose.

4. **Swarm reads git once a minute, never fetching.** A pass reads the
   candidates from the store, asks git in each holder's folder about the
   recorded commits, and returns the ones that pass. The delivery pass that
   follows hands them over as any shared work. The store checks every
   condition again when it moves the task, so a task that started meanwhile
   stays. Shutdown waits for a pass, so a pass is bounded: at most ten tasks,
   each git call capped at five seconds, and no task started after a minute.

## Consequences

- Short waits keep the worker that has the context. A long wait goes to a free
  sibling only when nothing the holder has is lost.
- Recording commits before blocking makes started work movable. A worker that
  records none keeps the work, as before.
- The brief to the worker that takes it tells it that the task started
  elsewhere. A set-aside brief's line about the branch being as it was left is
  not said to a worker that never had the branch.
- Schema 275 adds `task_handed_on_work`, one row for each return, keyed by the
  history line. No change to the worker engine build.

## What it was weighed against

- **Returning at once, as unstarted work does.** It would move work whose
  holder frees up a minute later, and lose the context for nothing. The
  operator chose 15 minutes.
- **Counting a holder's folder with no unpushed side branch as pushed.** Up to
  23 moves a week instead of 4. Edits never committed, and commits on the
  branch the holder works on now, would stay behind, and 8 of those 19 tasks
  later recorded code. The operator chose recorded commits only.
- **Moving a hand-back or a grant with the task.** A grant runs in one
  session, and a hand-back's answer goes to the worker it was asked of.
  Moving either needs new rules about authority, for 9 tasks a week. They
  keep the task instead.
- **Fetching in the holder's folder.** That would write to another worker's
  checkout while it works. A push updates the remote branch there anyway.

## Removal condition

None.

## Check

Over seven days of a development Hive: started work handed on to a sibling,
and the wait of started work behind a busy holder, against 99 minutes over 249
returns before.
