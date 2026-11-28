---
name: swarm-checkpoint
description: Runs the project's validation and, on green, stages and commits the files you changed using the project's commit conventions; on red it commits nothing and says what failed. Use when the user asks to checkpoint, save progress, or commit safely mid-task.
user-invocable: true
allowed-tools:
  - Bash
  - Read
  - Glob
  - Grep
  - mcp__{{SWARM_SERVER}}__swarm_transition_task
  - mcp__{{SWARM_SERVER}}__swarm_comment_jira_task
---

# /swarm-checkpoint: validate, then commit or stop

## Step 1: validate

Run the project's validation: `/check` if the project has it, otherwise the
format, lint and test commands its `CLAUDE.md`, `AGENTS.md` or manifest names.
Everything passes, with zero warnings.

If the project names no validation at all, stop and report
`no project validation defined`. **Do not commit blind.** A checkpoint that
validated nothing reads as verified, which is worse than no checkpoint.

## Step 2a: on green

1. Run `git status --short` and `git diff --stat` to see exactly what changed.
2. **Stage only the files you changed, by name.** Never `git add -A` or
   `git add .`: that is how secrets, build output and another worker's files
   get committed.
3. Commit with the project's conventions: its `/commit` if it has one,
   otherwise a Conventional Commits message.
4. **Do not push.** This skill never pushes.
5. Report one line: `Checkpoint committed: <short-sha> "<subject>".`

**Do not write to the board for a green checkpoint.** You are still Active.
Nothing about the task's state changed, and a state write that means "still
working" teaches everyone to ignore state writes. The commit is the record.

One exception: if the task is linked to Jira and this checkpoint is a milestone
someone is waiting on, `swarm_comment_jira_task` is where a progress note
belongs. A routine save is not that.

## Step 2b: on red

1. **Commit nothing.** Not the passing part, and not "just the docs".
2. Report one line naming what failed and how many:
   `Checkpoint blocked: lint 3 errors, tests 2 failing in test_foo.py. Nothing committed.`
3. **Stay on the task.** Do not file a fix-up task, and do not start a fix
   unless asked.

**Do not move the task to Blocked for a failure you can fix yourself.** Blocked
means someone else must act first: a missing credential, another task's output,
an operator's ruling. A lint error you will fix on the next prompt is not
blocked, and marking it so puts work in front of Queen that nobody needs to
see.

When the failure really is not yours to resolve, use `swarm_transition_task`
with `state="blocked"` and a note giving the reason and the failing output, cut
to about 600 characters. That note is what Queen reads. If what you need is a
ruling rather than someone else's work, ask for it with
`swarm_request_decision`.

## Without a task

A session with no assigned task has no board write to make. Validate and commit
exactly as above, and say in your one-line report that nothing went to the
board. Never describe a board update that did not happen.

## Limits

- The commit holds only what you changed for this work.
- No co-author lines unless the project's `/commit` adds them.
