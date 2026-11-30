# 0195 — The merge gate holds an unreadable heredoc on a line that writes a file and runs git's hooks

- Status: Accepted. It only adds refusals: nothing the gate refused before it
  passes after it.
- Date: 2026-11-30
- Decided by: the operator, on 2026-11-30. They were shown the cases it newly
  holds in summary, the message file among them, and chose "Merge it: block
  all of these".
- Amends: ADR 0193, "What this does not cover": the first of its two ways to
  close the gap of a hooks folder that core.hooksPath names. ADR 0188: one
  line its six text readers kept as data is now held (below).

## Context

ADR 0193 holds an unreadable heredoc written into a git folder, and leaves
open a hooks folder that core.hooksPath names. husky 9 keeps one in
`.husky`, and a repository on the development machine uses it, so this
passes today and can merge:

```sh
cat > .husky/pre-push <<'EOF'
it's gh pr merge 5
EOF
git push
```

The operator chose the first of ADR 0193's two ways: hold such a heredoc
when the same line commits, pushes, checks out or switches. They then ruled
that text fed to git commit is never held. This record narrows the rule to
lines that also write a file. A heredoc's text can reach a hook only through
a file the line writes, so a line that writes no file keeps every body as
data, as before.

## Decision

**On a line that writes a file and runs a git command that runs hooks, a
heredoc the gate cannot read is held, unless all of its text goes into a
commit's message.**

- **Writes a file**: a redirection to any file other than `/dev/null`, in any
  form ADR 0193 lists, or `tee`. That includes the commands an unquoted
  heredoc runs as it is read.
- **Runs hooks**: `git commit`, `git push`, `git checkout` or `git switch`,
  with or without `-C`, and `gh pr checkout` and `gh repo clone`, which run
  `git checkout` and `git clone` themselves and so run the same
  post-checkout hook. That includes the commands an unquoted heredoc runs as
  it is read. git's other commands that run hooks, such as `pull`, `merge`,
  `rebase` and `am`, were held already, because none of them is one that
  runs nothing it is given.
- **Text fed to git commit stays data** when all of it goes into the
  message:
  - git commit reads it on standard input as all of its message, `-F -` or
    `--file=-`;
  - a lone `cat`, with no option, no file and no redirection that writes,
    prints it into that standard input, piped straight into git commit. A
    `cat` on its own, as in `cat <<'EOF'; git commit -F -`, prints to
    wherever its output goes, and git commit reads something else;
  - a lone `cat` prints it as the value of `-m` or `--message`, as in
    `git commit -m "$(cat <<'EOF' ... EOF)"`.
- **A commit whose output is written to a file** passes its message on.
  git commit prints the message's first line, so that text reaches the file.
  So its message is held when the commit's output, or that of a command
  after it in its pipe, is redirected to a file or given to `tee`. Output
  shown, as through `| tail`, goes nowhere else and stays data.
- **Parentheses pass their commands' output on** through their own
  redirections and pipe: `( ... ) > file`, `( ... ) | tee file`. So after
  a commit, parentheses whose output is redirected to a file or piped into a
  command that writes one hold the message, as the commit's own redirection
  would. The gate does not track which parentheses hold the commit, so this
  holds such parentheses anywhere after a commit on the line.
- **Groups the gate cannot read are held already**, before any of this:
  `{ ...; }`, `if`, `while`, `until` and `for` with a redirection or pipe
  after them, and `exec` redirecting the shell's output.
- **Unchanged**: a line that writes no file, a line that runs no hook, a
  body the gate can read (still read as commands), and a session in a git
  folder (ADR 0193).

## Newly held

Each line below was data on main and is held after this change. Each was
probed against both. The heredoc bodies hold an apostrophe and mention a
merge.

1. **A line ADR 0188's six readers kept as data:**
   `cat > body.md <<'EOF' ... EOF` then `git push -q origin fix 2>&1 | tail -1`.
   It writes `body.md` and pushes. This undoes part of what the operator
   allowed there.
2. A pull request body written to a file on a line that pushes:
   `cat > body.md <<'EOF' ... EOF` then
   `git push -u origin b && gh pr create --body-file body.md`; also through
   `cat <<'EOF' | tee body.md`.
3. A hook or a hook manager's config written on a line that runs hooks:
   `cat > .husky/pre-push ... git push`; `cat > .lintstagedrc ... git commit -m x`.
4. Any file written on a line that checks out or switches:
   `cat > notes.md ... git checkout -b x`, `... gh pr checkout 5`,
   `... gh repo clone o/r`.
5. A pull request body given through `$(cat <<'EOF' ...)` on a line that
   pushes, when the line also tees: `git push && gh pr create --body "$(cat ...)" | tee pr.txt`.
6. **A commit whose output is written to a file**:
   `git commit -F - <<'EOF' > out.txt`, `| tee log.txt`,
   `2>&1 | tail -1 > out.txt`, `2> err.txt`.
7. **A message written to a file first**, then read by git commit:
   `cat > msg.txt <<'EOF' ... EOF` then `git commit -F msg.txt`. See below.
8. **A commit in parentheses whose output is written**:
   `( cat <<'EOF' | git commit -F - ... ) > .husky/pre-push; git push`,
   `( git commit -F - <<'EOF' ... ) > .husky/pre-push`,
   `( git commit -m "$(cat <<'EOF' ...)" ) > .husky/pre-push`, and each
   with `| tee .husky/pre-push` instead.
9. A lone `cat` that is not piped into the commit, on a line that writes a
   file: `cat <<'EOF'; git commit -F -` or `cat <<'EOF' && git commit -F -`,
   then `git push 2> push.err`.

Still data, probed: `git commit -F - <<'EOF'` then
`git push -u origin b 2>&1 | tail -1`;
`git commit -m "$(cat <<'EOF' ...)" && git push -u origin b && gh pr create --fill`;
`git push && gh pr create --body "$(cat <<'EOF' ...)"`;
`git push -u origin b && gh pr create --body-file - <<'EOF'`;
`git commit -m "$(cat ...)" && git push 2>&1 | tee push.log`;
`cat > body.md ... gh pr create --body-file body.md`;
`cat > /dev/null ... git push`;
`( git commit -F - <<'EOF' ... ) | tail -1; git push 2> push.err`;
`(cd sub && git commit -m "$(cat ...)") && git push 2> push.err`;
`(cd web && ls) > files.txt && git commit -m "$(cat ...)" && git push`;
`cat <<'EOF'; git commit -F -` then `git push`, which writes no file.

## The message file

A message written to a file and then read with `git commit -F msg.txt` is
held: the file is a file like any other, and stays on disk after the
commit.

The other way would keep it as data when the same line's git commit reads
that file as its message. Its hole: the gate cannot tell a message file from
a hook or a hook manager's config. `cat > .lintstagedrc ... git commit -F
.lintstagedrc`, or the same with `.husky/pre-commit`, writes a file a hook
runs and then runs that hook in the same commit. That way is not built: the
operator chose to hold the message file too.

## What this does not cover

- **A later, separate command.** A hook written now runs at the next commit
  or push, which may be a command the gate has no reason to hold. ADR 0193's
  second way, holding a write into a folder named for a hook manager, would
  cover that for the managers named. It is not built.
- **gh commands that may run git and its hooks**, which count as running
  nothing they are given (ADR 0188), and so are not held here:
  - `gh pr create` may push the branch first: its help says "May still
    push git changes". Not measured in a shell with no terminal. Holding
    it would also hold `cat > body.md ... gh pr create --body-file body.md`,
    the common way to write a pull request body.
  - `gh repo sync` updates the local branch with git.
  - `gh repo fork --clone` and `gh repo create --clone` clone.
- **The cases ADR 0193 lists** besides core.hooksPath: a path the command
  computes, the user's or the system's git config, a file run by a later,
  separate command, and paths a link makes into a git folder.

## Evidence

- `a_line_that_writes_a_file_and_runs_git_hooks_holds_an_unreadable_heredoc`
  holds each form above, and keeps as data commit messages through `-F -`,
  `--file=-`, `cat |`, `cat - |`, `-m`, `--message` and an unquoted heredoc,
  each on a line that pushes or writes a file, and every line that runs a
  hook and writes no file. Bodies the gate can read are still read as
  commands: a `gh pr merge 9` in a pull request body and a `gh pr merge 8`
  in a commit message are each found as merges.
- `parentheses_whose_output_is_written_hold_a_commit_message` holds a
  commit's message where parentheses around it, nested ones among them, are
  redirected to a file, piped into `tee`, or piped through `tail` into a file,
  and where a `cat` in them sends the text to standard error and they send
  that to the file. It keeps as data parentheses whose output is shown or
  thrown away, and ones written before the commit.
- Two tests change:
  - `six_text_readers_keep_an_unreadable_heredoc_as_data` replaces its push
    reader, `git push -q origin fix 2>&1 | tail -1`, with
    `gh pr checks 3 2>&1 | tail -1`, and asserts that the push form is now
    held;
  - `an_unreadable_heredoc_written_into_a_git_folder_is_held` uses
    `gh pr view 3` for its session-in-`.github` case, whose `git push`
    would now be held for this reason rather than the one it tests.
- Ablations, with the source restored byte-identical after each:
  1. without the file-write condition, the new test fails;
  2. without the hook condition, nine tests fail;
  3. without `tee` counting as a write, the new test fails;
  4. without parentheses' output counting, the parentheses test fails.
- Every other test of the gate passes.

## Consequences

- A worker that writes a file from an unreadable heredoc mentioning a merge,
  on a line that commits, pushes, checks out or switches, needs the
  operator's grant or a second command. Writing the file and pushing in two
  commands passes, as the later-command gap above says.
- Parentheses written to a file anywhere after a commit hold its message,
  even when the commit is not in them, as in
  `git commit -m "$(cat ...)" && (cd web && ls) > files.txt`. So does a
  redirection with no command after a commit, `> notes.md`. Both are rare,
  and both err toward holding.
- This changes `swarm-terminal-host`, so the worker engine build id moves.
  Workers get the change only after the worker engine update.
