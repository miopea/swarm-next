---
name: verify-premise
description: Checks a task's claims and acceptance lines against live state before building, so work already done, or resting on something no longer true, is found in minutes. Use when you pick up a task or one is delivered to you, and when one comes back to you after a wait.
user-invocable: true
allowed-tools:
  - mcp__{{SWARM_SERVER}}__swarm_list_tasks
  - mcp__{{SWARM_SERVER}}__swarm_read_task_history
---

# Check the premise before you build

A task describes the world on the day it was filed and cannot update itself.
Nothing announces that a requirement was met or a claim stopped being true,
so check every time, not only when something looks off.

Read the task in full. Then, before building:

1. **Measure the task's own claim,** and note when: "measured at 17:50Z" is a
   different claim from "the task says".
2. **Check each acceptance line against live state,** one at a time.
3. **Look for what moved the premise sideways:** a fix made elsewhere, a
   change made for another reason, a cleared value, a moved dependency.
4. **Record what you found, and how, before you build,** with
   `swarm_record_task_note`.

What you found decides the next step:

- **Every line already passes:** that is a result. Record an empty commit
  list with `swarm_record_task_commits` and move the task to Review with the
  evidence for each line. Reviewed work that built nothing closes on its
  recorded evidence.
- **Some lines pass:** say which, with the evidence, then build the rest.
- **The description states something untrue:** correct it with
  `swarm_amend_task_facts`.
- **What changed alters what the work should be:** do not redirect it
  yourself, since an amendment cannot change scope. Tell Queen with
  `swarm_message_queen`, or ask the operator with `swarm_request_decision`
  when the judgment is theirs.

The case behind this skill: README.md in this skill's folder.
