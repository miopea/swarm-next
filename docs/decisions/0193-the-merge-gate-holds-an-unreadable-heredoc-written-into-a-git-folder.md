# 0193 — The merge gate holds an unreadable heredoc written into a git folder

- Status: Proposed. It changes which commands the operator's merge gate
  (ADR 0179) refuses, so it takes effect only on the operator's own decision.
  It only adds refusals: nothing the gate refuses today passes after it.
- Date: 2026-11-30
- Amends: ADR 0188, "What this does not cover", the first two of the three
  cases of a file written from an unreadable body and then run.

## Context

ADR 0188 leaves a heredoc body the gate cannot read as data when nothing in
the command can run it. `cat`, `tee`, `cd` and git's own commands are among
the programs that run nothing they are given. `git push` and `git commit`
count, because they store and send what they are given.

They also run git's hooks. So this passes today and can merge:

```sh
cat > .git/hooks/pre-push <<'EOF'
it's gh pr merge 5
EOF
git push
```

The apostrophe leaves the body unreadable, so it is data. `cat` and
`git push` run nothing they are given. Then git runs the hook. A redirection
keeps a file's mode, so the hook runs only if it was already executable, as
a sample hook copied into place or one a tool installed would be.

ADR 0188 listed this, and a git config naming a program such as
`core.fsmonitor`, as cases it does not follow. A file that only git runs is
not named anywhere in the command, so the gate cannot follow it there.

## Decision

- **A heredoc the gate cannot read is not data where the command writes into
  a git folder.** The gate then refuses it, as it refused every unreadable
  heredoc before ADR 0188. A git folder is any path with a part that is
  `.git` or ends in `.git`, as a bare repository's folder does, in any case
  of its letters, since some file systems ignore case. The command writes
  into one when:
  - a redirection writes a file there: `>`, `>>`, `>|`, `&>`, `&>>`, `>&`,
    a descriptor such as `1>` or `3>`, or `<>`, which opens its file to
    write;
  - `tee` is given a file there;
  - `cd` is given a folder there, so a command after it writes into it;
  - the session's own folder is in one, so whatever the command writes may
    land there.
- **It does not matter whether git runs on the same line.** A hook written
  now runs at the next push or commit, which may be a later command the gate
  has no reason to hold.
- **The path is read as written.** A variable's name counts as text:
  `"$R/.git/hooks/pre-push"` names a git folder. What a variable holds, or a
  substitution prints, is not known to the gate.
- **Nothing else changes.** Reading a git folder (`cat < .git/HEAD`,
  `ls .git/hooks`, `grep -r x .git`) is as before. So are `.gitignore`,
  `.gitattributes`, `.github`, and `x.git.log`, whose parts only start with
  `.git` or contain it. A body the gate can read is still read as commands,
  wherever it is written.

## What this does not cover

- **A hooks folder that core.hooksPath names.** The gate cannot read it
  reliably from the command:
  - the value lives in git's config, not in the command: the repository's,
    the user's, the system's, files they include, environment variables such
    as `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_COUNT`, or `git -c`;
  - a relative value is read from the root of the working tree, while a
    redirection's path is read from the shell's folder after every `cd`;
  - `git -C` and `GIT_DIR` can make git use another repository;
  - the config can change between the gate's check and the command's run.

  Reading the value perfectly would still not be enough. husky 9 sets
  core.hooksPath to `.husky/_`. Each hook there runs `sh -e .husky/<hook>`
  when that file exists, from the folder above. That file needs no
  executable bit and need not exist beforehand. A repository on the
  development machine is set up this way, so in it:

  ```sh
  cat > .husky/pre-push <<'EOF'
  it's gh pr merge 5
  EOF
  git push
  ```

  still passes. A same-line `git config core.hooksPath ...` or
  `git -c core.hooksPath=... push` is already refused, as neither is one of
  git's commands that run nothing they are given.

  Two ways to close it, for the operator to choose between:
  - hold an unreadable heredoc in a command that also runs a git command
    that runs hooks, as `commit`, `push`, `checkout` and `switch` do. That
    covers any hooks folder on the same line, but not a later command;
  - hold one written into a folder named for a hook manager, such as
    `.husky`. That covers a later command, but only the managers named.
- **A path the command computes.** A variable, `${GIT_DIR:-.git}`, or
  `"$(git rev-parse --git-path hooks)/pre-push"` passes. The last one also
  follows core.hooksPath, so holding every write whose path a substitution
  computes would close more of the gap. It would also refuse writes such as
  `"$(git rev-parse --show-toplevel)/body.md"`, so it is not done here.
- **The user's or the system's git config**, such as `~/.gitconfig`, which
  is not in a git folder.
- **A file written anywhere else and run by a later, separate command**,
  the third case ADR 0188 lists, is unchanged.
- **Paths a link makes into a git folder**, such as a symbolic link to
  `.git/hooks` with another name.

## Evidence

- `an_unreadable_heredoc_written_into_a_git_folder_is_held` holds each
  redirection form, `.GIT`, a quoted path, a path through a variable, a
  subshell, a bare repository, `tee` (in a pipe, with `-a`, and as
  `/usr/bin/tee`), `cd` and `cd -P`, a config with `git status`, the write
  with no git on the line, and the same command run from three folders that
  are git folders.
- The same test keeps as data ordinary files, `"$D/body.md"`,
  `~/body.md`, `/dev/null`, `.gitignore`, `.gitattributes`, `.github/...`,
  `x.git.log`, reads of `.git`, `cd` into a repository, a `git commit -F -`
  body, and a session in a folder named `.github`. A readable body written
  over a hook is still the merge it spells.
- Before this change every one of the held commands passed, run against the
  gate on main.
- Ablations, each run against the test alone, with the source restored
  byte-identical after them:
  1. without the check for a write into a git folder, it fails on
     `cat > .git/hooks/pre-push`;
  2. without the `tee` and `cd` check, it fails on the `tee` case;
  3. without the session folder check, it fails on `/srv/r/.git/hooks`;
  4. with `<>` read as a read, it fails on `cat <> .git/hooks/pre-push`;
  5. with case kept, it fails on `.GIT`.
- Every other test of the gate passes unchanged.

## Consequences

- Workers cannot write an unreadable heredoc into a git folder, in a
  command that mentions a merge, without the operator's grant. Writing a
  hook from a heredoc that mentions a merge is rare; the gate refused it
  before ADR 0188 too.
- This changes `swarm-terminal-host`, so the worker engine build id moves.
  Workers get the change only after the worker engine update.
