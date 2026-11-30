---
name: verify-premise
description: Checks a task's claims and acceptance lines against live state before any building, so work that is already done, or that rests on something no longer true, is found in minutes instead of built over hours. Use when you pick up a task or one is delivered to you, and when a task comes back to you after a wait, before you work it as written.
user-invocable: true
allowed-tools:
  - mcp__{{SWARM_SERVER}}__swarm_list_tasks
  - mcp__{{SWARM_SERVER}}__swarm_read_task_history
---

# Check the premise before you build

A task describes the world on the day it was filed. By the time you pick it
up, part of it is often no longer true, and a task cannot update itself.

The drift is silent. Nothing announces that a requirement has been met or
that a claim has stopped being true, so this check is a step you take every
time, not something attentiveness catches. One task asked for a second test
account. An unrelated change had already created one, and the task sat open
for weeks because nobody re-read it against the accounts.

Checking costs minutes. Building what already exists costs hours, and can
mean a production change nobody needed.

## Steps

Read the task in full first. Then, before you build anything:

1. **Measure the task's own claim.** If it says a count is zero, read the
   count. Write down when you read it: "measured at 17:50Z" is a different
   claim from "the task says".
2. **Check each acceptance line against live state, one at a time.** Some
   will already pass.
3. **Look for what changed the premise sideways** since the task was filed:
   a fix made somewhere else, a change made for another reason, a value
   cleared, a dependency that moved.
4. **Put what you found on the record before you build**, with how you
   measured it. `swarm_record_task_note` is for exactly this: a measurement
   taken before a change.

## What you found decides the next step

- **Every line already passes.** That is a result, not an absence of work.
  Record an empty commit list with `swarm_record_task_commits` and move the
  task to Review. Reviewed work that built nothing can close on its recorded
  evidence alone, so your handoff is the record of why: give the evidence for
  each line.
- **Some lines pass.** Say which, with the evidence, then build the rest. Do
  not silently work around a line that already passes.
- **The description states something untrue.** Correct it with
  `swarm_amend_task_facts`.
- **What changed alters what the work should be.** Do not redirect it
  yourself: an amendment cannot change scope. Tell Queen on the task with
  `swarm_message_queen`, or ask the operator with `swarm_request_decision`
  when the judgment is theirs.

A task that closes on evidence is a better outcome than one that closes on
effort, and only whoever checks first can get it.
