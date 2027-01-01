---
name: swarm-checkpoint
description: Runs the project's validation and, on green, commits only the files you changed; on red it commits nothing and says what failed. Use when the user asks to checkpoint, save progress, or commit safely mid-task.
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

## 1. Validate

Run `/verify` if the project has it. Otherwise run the format and lint
commands its `CLAUDE.md`, `AGENTS.md` or manifest names, with zero warnings,
and the tests for the files you changed. Leave the whole suite to GitHub
where its checks run it. If the project names no command, stop and report
`no project validation defined`: a checkpoint that validated nothing reads
as verified.

## 2a. Green

1. Read `git status --short` and `git diff --stat`.
2. Stage only the files you changed, by name. Never `git add -A` or `.`.
3. Commit in the project's conventions: its `CLAUDE.md`, else its git log.
4. Do not push.
5. Report `Checkpoint committed: <short-sha> "<subject>".`

Write nothing to the board: the task is still Active and the commit is the
record. Only a milestone someone is waiting on, on a Jira-linked task, goes
to `swarm_comment_jira_task`, with `staff_only` true unless the person who
raised the ticket should read it.

## 2b. Red

1. Commit nothing, not even the part that passed.
2. Report `Checkpoint blocked: <what failed, how many>. Nothing committed.`
3. Stay on the task: file no fix-up task, and fix nothing unless asked.

A failure you can fix is not Blocked. Blocked means someone else must act
first: a credential, another task's output, an operator's ruling. Then use
`swarm_transition_task` with `state="blocked"`, the reason and the failing
output in about 600 characters, or `swarm_request_decision` for a ruling.

## Without a task

Validate and commit as above, and say that nothing went to the board.

Why each limit is there: README.md in this skill's folder.
