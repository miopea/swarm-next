# 0210 — Blocked and Scheduled, read from what a task waits on

- Status: Accepted; amended by ADR 0211 (the lanes are tabs, not sections)
  and ADR 0219 (outside parties are their own lane, Waiting on others, and a
  wait on other tasks takes the lane its chain ends in)
- Date: 2026-12-07
- Decided by: the operator, in an interview on 2026-12-06. They agreed to
  keep one Blocked state and split the board by the typed wait, with a
  Scheduled lane for dates and outside parties, every wait on them in Needs
  you, the relayed form refused, and Blocked counts meaning the lane only.
- Amends: ADR 0119 (typed waits), ADR 0166 (a wait on Queen is hers).

## Context

The operator reads Blocked as "waiting on another task". The state means
more than that. On the day of the interview, of 77 Blocked tasks, 35 waited
on a date and 7 on an outside party. Those come back by themselves, at their
date or their Recheck, and nobody on the board can move them sooner. In one
list with the tasks that do wait on someone here, they hide the ones that
need attention and inflate the count the operator uses to judge it.

ADR 0119 already types every wait. The board did not read the type: every
Blocked task looked the same.

One form also hid the operator's own move. A worker who needed something
from a person only the operator can reach wrote "Waiting on: <person>,
through the operator". That is an outside party with a Recheck, so it never
reached Needs you. Nobody asked the operator; the task came back at its
Recheck and was parked again. ADR 0166 caught the operator's move in the
Needs line, not in the party.

## Decision

1. **One Blocked state, two lanes.** No state is added and no task moves.
   The server reads each Blocked task's lane from its current wait and sends
   it with the task:
   - **Scheduled**: the wait is a date or an outside party, or there is no
     typed wait but the task has a date it comes back on.
   - **Blocked**: everything else. Another task, a decision, Queen, the
     operator, or nothing named.

   The rule is one domain function. The web reads the lane it is sent, and a
   task from a server that sends none is in Blocked, where it was before.
2. **The board shows the lanes as sections.** The Tasks board is a list, not
   columns, so the lanes are sections under the open work: Blocked, then
   Scheduled. Scheduled is sorted by when each task comes back, soonest
   first, and each card says what it waits on and when it is back. A lane
   with no tasks is not drawn. Dragging reorders open work only, and keeps
   the lanes' places in the queue order the server stores. Queues counts a
   scheduled task as Scheduled until its time passes.
3. **A wait on the operator is in Needs you, and the board says so.** That
   was already true for `operator_action` waits (ADR 0119). On the board a
   card whose next move is the operator's shows a "Waiting on you" chip,
   which opens Needs you.
4. **The relayed form is refused.** A `Waiting on:` that the operator leads
   ("operator: …", "the operator's …") or carries ("… through the
   operator", "via the operator", "relayed by the operator") is refused at
   block time. The refusal says to write "Waiting on: operator" with a
   "Needs:" line, which goes to Needs you, or to ask with
   `swarm_request_decision` for a choice. The check is narrow on purpose, as
   ADR 0166's is: "via the operator's ticket" and "operators of the partner
   site" pass. Against 485 outside parties written before this decision it
   refused 22, each one the operator's move.
5. **The relayed waits already parked are converted.** Schema 244 rewrites
   each such wait on an open Blocked task as an operator action with its
   words unchanged, and notes on the task why it moved. Each is in Needs you
   until the operator presses Done or answers, and no longer comes back at
   its Recheck.
6. **Blocked counts mean the Blocked lane.** The board's badges, the Hive's
   worker summary and the Steward pulse count Blocked and Scheduled apart.
   The pulse gains `scheduled_swarm_task_count`. A member on an older release
   ignores the field, and a member reading an older Keeper reads it as 0, so
   the protocol versions do not move.

## Alternatives considered

- **A Scheduled state.** It would have meant a state migration, new moves in
  the lifecycle, and every reader of `blocked` to revisit. The wait already
  says which lane a task is in, so a second record of it could only
  disagree.
- **A filter instead of a lane.** The operator asked for Blocked to mean what
  they read it as, by default. A filter leaves the mixed list as the default.
- **Keep the relayed form and route it to Needs you.** It would keep a party
  that is not the one who acts. "Waiting on: operator" with the person named
  in the Needs line says the same thing in the form Swarm already reads.

## Consequences

- Schema 244 converts the relayed waits. Its undo plants one in the old form,
  and its probe checks none is left.
- A worker that writes the relayed form is refused once and learns the form
  that works, as with ADR 0166.
- A wait on Queen stays in Blocked. She is on the board, and ADR 0166 puts it
  in her queue.
- A scheduled task whose time has passed stays in Scheduled until Swarm
  returns it, which is the next pass.
- A phone shows the two lanes as two more sections; nothing scrolls sideways
  at 320 pixels.
