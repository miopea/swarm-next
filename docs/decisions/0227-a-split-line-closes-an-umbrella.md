# 0227 — A Split line closes an umbrella with links to its pieces

- Status: Accepted
- Date: 2026-12-08
- Amended by: ADR 0266. The same links also join a released task to the steps it
  left, where the released task recorded commits of its own.
- Decided by: the operator, in an interview on 2026-12-08. The spec records
  it as decision 8 (`docs/specs/blocked-scheduled-and-checks.md`): "When a
  task's work is split into its own tasks, the umbrella closes with links to
  them. Each piece carries its own Check."

## Context

A task whose work turns out to be several pieces gets its pieces filed as
tasks. The umbrella then had nowhere to go:

- A worker cannot complete a task.
- Blocking it behind its own pieces parked finished work as a wait. The
  worker card then showed the blocked umbrella as the worker's current task.
- Queen closed umbrellas by hand, as Completed, with notes such as "the
  rest is split into …".

Nothing in the data says which tasks are an umbrella's pieces. On the live
board on 2026-12-08, four blocked tasks waited on two or more tasks filed
after them. Most of those waits were on dates and outside parties, and the
prerequisites were plain sequencing. So detecting umbrellas from their
links would close the wrong work. The worker who split the work knows; the
board does not.

## Decision

1. **A Review handoff may carry a Split line:**
   `Split into: <full task id>, <full task id>`, naming up to 16 tasks.
2. **It is checked before anything is written.** A line written wrongly
   refuses the whole move with `invalid_split`, saying why with the form.
   Each named task must be:
   - on this board, in this Hive, and not removed;
   - not closed;
   - not the task itself.

   The handoff must also carry no Check line, since each piece carries its
   own. The task must be no Check task, and must have recorded no commits:
   work a task built goes through its own release.
3. **A split is recorded as links,** in schema 250 `task_splits`, with an
   empty commit report: a split task built nothing itself.
4. **The sweep that settles work which built nothing closes it.** It keeps
   that sweep's guards: no open prerequisite, no review answer owed, no
   unread message, no crossing waiting for Queen. The close note names the
   pieces: "this task's work was split into 2 tasks, which carry it on: …".
5. **The board links them.** The task carries `split_into`, each piece's
   id, title and state, and its card lists them as links.
6. The transition tool's description says to split rather than block an
   umbrella behind its pieces.

## Consequences

- An umbrella its worker split closes within a settle pass, with links,
  instead of waiting in Blocked or for Queen.
- A task that built code of its own and also filed follow-ups is handed off
  as usual. It closes through its release, and its follow-ups are ordinary
  tasks.
- Umbrellas already blocked behind their pieces cannot reach Review, since
  Active needs their prerequisites met. They are the conversion pass's to
  close (decision 10).

## Removal condition

None.
