# 0219 — Waiting on others, and a chained wait takes the lane its chain ends in

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in an interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decisions 5 and 6). They
  agreed to give waits on someone off the board their own tab, and to let a
  wait on other tasks take the lane its chain ends in.
- Amends: ADR 0210 (the lanes), ADR 0211 (the tabs).

## Context

ADR 0210 put waits on a date and waits on a party off the board in one
Scheduled lane. The operator reads Scheduled as "a date is assigned to this
task". Of 60 Scheduled tasks on the day of the interview, about 15 waited on
an outside party. Those are not dated. They come back at a Recheck the worker
chose, and the operator may want to chase the party. In one list with real
dates, "chase them" and "nothing until Dec 16" looked the same.

A wait on another task was always Blocked. When that task only waits on a
date, nobody on the board can move either of them. The first one sat in
Blocked anyway, counted as work that needs someone.

## Decision

1. **Three lanes from one Blocked state.** No state is added and nothing is
   stored. `BlockedLane::of` reads a task's own wait:
   - **Scheduled**: a date wait, or no typed wait and a date it comes back on.
   - **Waiting on others**: an outside party.
   - **Blocked**: another task, a decision, Queen, the operator, or nothing
     named.
2. **A wait on other tasks follows them.** `BlockedLane::read` walks the
   prerequisites that can still finish. That covers a task wait, and an
   untyped block that names prerequisites without a date:
   - any prerequisite that is not Blocked, or whose chain ends in Blocked,
     makes it **Blocked**. That covers Ready, Active, Review and Awaiting
     release, and a prerequisite waiting on Queen or the operator;
   - otherwise any chain that ends off the board makes it **Waiting on
     others**, back at the soonest Recheck;
   - otherwise every chain ends at a date, and it is **Scheduled**, back at
     the latest date.

   A loop, a prerequisite that cannot be read, a wait on tasks that have all
   finished, or a walk past 256 distinct tasks reads as Blocked: somebody has
   to look. Each task is walked once per reading, however many chains reach
   it. The rule is a pure domain function; the store only feeds it.
3. **The store follows chains on every task read.** Each listing and single
   read sets `lane`, and `lane_through` when the lane came from a chain. The
   walk uses the tasks the listing already holds, and reads a prerequisite
   outside it once. `lane_through` names the direct prerequisite the chain
   goes through and when the chain comes back, so a row can say "Back after
   <task> (Dec 10)".
4. **A Waiting on others tab.** The board has a tab for it after Scheduled,
   sorted soonest Recheck first. Each row says who it waits on and when it is
   rechecked. The status label and card say "Waiting on others". Queues keeps
   both lanes that come back by themselves in its Scheduled group, as before.
5. **The counts keep the three apart.** The worker summary reads "2 scheduled
   · 1 waiting on others", and the board's badges count each tab. The Steward
   pulse gains `waiting_on_others_swarm_task_count`. A member on an older
   release ignores it, and a member reading an older Keeper reads it as 0, so
   the protocol versions do not move. Shared work carries no prerequisites to
   follow, so the pulse reads each wait alone.

## Alternatives considered

- **Keep outside parties in Scheduled with a label.** The operator asked for
  Scheduled to mean dates, and for the parties to be seen as such.
- **Store the lane.** Every wait change, prerequisite change and state change
  upstream would have to rewrite it, across chains. Reading it costs one walk
  per blocked task, and cannot disagree with what the task waits on.
- **Follow chains in the web.** The web does not hold prerequisites of
  prerequisites, and agents read lanes through the same task reads.

## Consequences

- A task waiting on a dated task leaves Blocked for Scheduled. It goes back to
  Blocked as soon as its prerequisite needs someone on the board.
- Shared Apiary work keeps ADR 0210's reading of its own wait.
- A Steward reading an older Keeper sees outside parties in Scheduled and 0
  Waiting on others, until that Keeper takes this release.
- The other decisions in the spec are separate changes: date sources, Check
  tasks, the third unanswered Recheck, Queen's merge GO, umbrellas, the worker
  card's title line and the conversion pass.
