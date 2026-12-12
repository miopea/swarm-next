---
name: task
description: Files work raised mid-task to the Swarm board as a draft, so the ask survives and the current work carries on. Use when the user says file this, log a bug, make a task, add it to the board, queue this for later, note this down, or btw; when a new request or out-of-scope work turns up mid-task; and when work is described with no instruction to act on it now.
user-invocable: true
allowed-tools:
  - mcp__{{SWARM_SERVER}}__swarm_create_task
  - mcp__{{SWARM_SERVER}}__swarm_list_tasks
---

# /task: work raised mid-task goes to the board

An ask you only remember dies when the turn ends or the context is compacted.
Dropping it fails, and so does abandoning the current work to chase it.

1. **Steering or new work?** Steering is about the work in progress ("use the
   staging slot", "not that repo"): apply it now, and do not file it. New work
   would still make sense once this task is done: file it. Unsure: file it.
2. **File it before you continue,** with one `swarm_create_task` call now,
   not at the end of the turn.
3. **Set `workspace` to the absolute path of the repository that owns the
   code to change.** Routing reads it, and it is often neither the one you are
   in nor the one the ask keeps naming. The task lands as an unassigned draft
   and Queen assigns it, so never report it as assigned.
4. **Give `importance` when the source says** a date it is needed by, or that
   it is broken for people now or a security risk, with where it says so. It is
   a proposal, and Queen confirms it. Never guess a date.
5. **Say it in one line, then resume** where you were:
   `Filed <id> (<what it is>). Back to <what you were doing>.` Do not
   summarise, re-plan, or ask whether to continue.
6. **Filing authorizes nothing.** Production work is filed, not done, however
   urgent it sounded.

If filing fails, say so and hand the item back in one line. Never answer as
though it were filed.

Why each step is there: README.md in this skill's folder.
