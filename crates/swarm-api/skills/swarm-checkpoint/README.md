# /swarm-checkpoint: why each limit is there

## Validate

Everything passes, with zero warnings. Do not commit blind: a checkpoint that
validated nothing reads as verified, which is worse than no checkpoint.

## Green

- **Stage by name.** `git add -A` and `git add .` are how secrets, build
  output and another worker's files get committed. The commit holds only what
  you changed for this work.
- **Never push.** This skill only commits.
- **No board write.** Nothing about the task's state changed, and a state
  write that means "still working" teaches everyone to ignore state writes.
  A routine save is not a Jira milestone.

## Red

- Commit nothing: not the passing part, and not "just the docs".
- A report names what failed and how many, for example
  `Checkpoint blocked: lint 3 errors, tests 2 failing in test_foo.py. Nothing committed.`
- A lint error you will fix on the next prompt is not blocked, and marking it
  so puts work in front of Queen that nobody needs to see. When the task does
  go to Blocked, that note is what Queen reads.

## Without a task

Never describe a board update that did not happen.

## Changed in December 2026

`/check` and `/commit` were retired across the fleet, so validation is
`/verify` and the commit follows the project's own conventions. The line "no
co-author lines unless the project's /commit adds them" was dropped on the
operator's word: checkpoint commits follow Claude Code's attribution rule like
any other commit.
