---
name: task
description: Files work raised mid-task to the Swarm board as a draft, instead of dropping the ask, abandoning the task in progress, or silently starting the new work. Use when the user says file this, log a bug, make a task, add it to the board, queue this for later, note this down, or btw; when a new request arrives while you are mid-task on something else; when work surfaces that is outside the current task; and when a bug or piece of work is described with no instruction to act on it now.
user-invocable: true
allowed-tools:
  - mcp__{{SWARM_SERVER}}__swarm_create_task
  - mcp__{{SWARM_SERVER}}__swarm_list_tasks
---

# /task: work raised mid-task goes to the board

Nothing holds an ask raised in the middle of other work unless it is written
down. If you only remember it, it dies when the turn ends or the context is
compacted. The board is what holds it.

## Two failures, and both count

- **Dropping it.** You finish the current work and never come back to the ask.
- **Abandoning the current work.** You drop what you were doing to chase the
  new ask. Switching silently is not a safe default.

## Steps

1. **Classify it.** Is it steering the current task, or new work?
   - Steering is about the work in progress: "use the staging slot", "skip
     the migration", "not that repo". Apply it now. Do not file it.
   - New work would still make sense after the current task is finished.
     File it.
   - Unsure? File it. A filed task is cheap to close, and a dropped ask is
     invisible.
2. **File it before you continue**, not at the end of the turn. One
   `swarm_create_task` call, now, so the board holds it if the turn dies.
3. **Set `workspace` to the repository the work belongs to**, as an absolute
   path. That is what routing reads, and it is often not the repository you
   are in: the right one owns the code to change, whichever repository the
   ask keeps naming. The task lands as an unassigned draft. Queen assigns it, so do not
   report it as assigned.
4. **Say it in one line, then resume** exactly where you were:
   `Filed <id> (<what it is>). Back to <what you were doing>.` Do not
   summarise the interrupted work, re-plan it, or ask whether to continue.
5. **Filing authorizes nothing.** Work that touches production is filed, not
   done, however urgent it sounded. It still needs its own go-ahead.

## When to use it

- When the user types `/task <the work>`, or `/task` with a bug described.
- When the user says "file this", "add this to the board", "queue this for
  later", "make a task for", "note this down" or "btw", or simply describes a
  bug or a piece of work with no instruction to act on it now. This is the
  case that matters: nobody should have to remember a command for an idea to
  survive.

## If filing fails

Say so plainly and hand the item back to the user in one line. Do not answer as
though it were filed. A reply that reads like the work was handled is exactly
the failure this skill exists to prevent.
