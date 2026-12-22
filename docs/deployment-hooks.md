# Deployment hooks

A deployment hook is a program Swarm runs when work ships. Set one when
something outside Swarm should hear that a task reached production, such as a
tracker that still says the work is being built. The decisions are ADR 0317,
and ADR 0322 for what people check.

## When a hook runs

Once for each deployment recorded on a task that:

- delivers the whole task, not part of it, and
- names production in its environment, the way ADR 0216 reads it.

Staging, a development build and a release tag run nothing. The hook whose
folder holds the task's folder runs. When no hook's folder does, nothing runs
and nothing is said.

## The file

`deployment-hooks.json`, beside `swarm.env`. To keep it elsewhere, set
`SWARM_DEPLOYMENT_HOOKS_FILE` in `swarm.env` to its path. Swarm reads it again
on every pass, so a change takes effect within 30 seconds, with no restart.

```json
{
  "hooks": [
    {
      "name": "tracker",
      "workspaces_under": "/home/you/projects/team",
      "program": "/home/you/.config/swarm/hooks/tracker.py",
      "sha256": "…64 hexadecimal digits…"
    }
  ]
}
```

- `name`: 1 to 60 characters. It is what the task's history calls the hook.
- `workspaces_under`: an absolute folder. The hook runs for tasks whose
  folder is this folder or under it. The first hook that matches runs.
- `program`: an absolute path to an executable file.
- `sha256`: the program's SHA-256, from `sha256sum <program>`. A program
  that does not match does not run, and the task's history says so. Change it
  whenever you change the program.
- `proof_entries`: optional: `true`, `false`, or a list of folder names. See
  "What people check" below.

A file that cannot be used, such as one that is malformed or names a hook
without its digest, holds every run until it is fixed, and the API's log says
why. A missing file means no hooks.

## What the program gets

It runs in the task's folder with a cleared environment, then:

| Variable | Is |
| --- | --- |
| `PATH`, `HOME` | The API's own |
| `SWARM_DATABASE_PATH` | Swarm's database. Open it read-only |
| `SWARM_TASK_ID` | The task |
| `SWARM_TASK_WORKSPACE` | The task's folder |
| `SWARM_DEPLOYMENT_ID` | The deployment record |
| `SWARM_DEPLOYMENT_ENVIRONMENT`, `SWARM_DEPLOYMENT_REFERENCE` | What its recorder wrote |
| `SWARM_DEPLOYED_AT` | When it went live, in Unix seconds |
| `SWARM_HOOK_ATTEMPT` | 1, 2 or 3 |
| `SWARM_PROOF_ENTRY` | What a person checks, as JSON. Only with `proof_entries`, and only when the task has one |

None of Swarm's tokens reach it. A program that needs a key fetches it itself.

## What Swarm does with the result

- **Exit 0, something printed:** what it printed, up to 1,500 characters, goes
  on the task's history as one line from Swarm. Say what you did: "Moved item
  w-12 to ready to check."
- **Exit 0, nothing printed:** nothing is written. Use this when there was
  nothing to do.
- **Any other exit, or a run past one minute:** tried again a minute later,
  then five minutes after that. The third failure goes on the task with the
  last line the program wrote to stderr, and Swarm stops.

**Make each write only when it is still needed.** A run can happen twice: a
run that failed after it wrote, or one the API stopped during, runs again.
Read the state first and leave it as it is when it is already done.

## What people check

Set `"proof_entries": true` on a hook when your program keeps a board of
finished work for people to check. Swarm then does three things in that
folder:

- **It asks for an entry.** A worker's handoff has to say what a person
  checks, or that nobody has anything to:

  ```text
  Proof entry: The recipe page keeps your place
  Page: https://kitchen.example/recipes/soup
  Do: Scroll halfway down, tap a step, then press Back.
  Right when: The page opens where you left it.
  Sign in: no one
  Design: https://design.example/soup
  ```

  `Design` is optional. The other form is one line: "Proof entry: none,
  because only a log line changed".

- **It gives your program the entry**, in `SWARM_PROOF_ENTRY`:

  ```json
  {
    "title": "The recipe page keeps your place",
    "page": "https://kitchen.example/recipes/soup",
    "steps": "Scroll halfway down, tap a step, then press Back.",
    "right_when": "The page opens where you left it.",
    "sign_in": "no one",
    "design": "https://design.example/soup"
  }
  ```

  Add it to your board, or link the task to an entry that already covers it.
  Then print the entry's key on a line of its own:

  ```text
  proof-entry: soup-1
  ```

  A key is 1 to 100 letters, digits, dots, hyphens or underscores. Print it on
  every run that was given an entry, also when an earlier run added it. A run
  that prints none counts as failed. The line itself is not shown. After three
  failures it is tried every hour for a day, until you name the entry.

- **It keeps no task open for a look.** A block, a Check line or a step left
  after a release that waits for people to check is refused, with the form above.

**A board for some repositories only.** Give `proof_entries` a list of the
folders it takes, by their names directly under `workspaces_under`:

```json
"proof_entries": ["kitchen-web", "kitchen-admin"]
```

A numbered checkout, such as `kitchen-web-2`, counts as its repository. The
hook still runs for work in the other folders, without an entry. There, a
handoff is not asked for one, a proof entry in it is refused with the reason,
and a task may wait on a person's check. So a new repository is on no board
until you name it.

**A deployment's run can repeat.** When the entry comes after your program has
run, such as on a task handed back and in again, it runs again with the entry.

**One more kind of run.** Finished work that built nothing has no deployment,
so your program runs before the task closes, with the four
`SWARM_DEPLOYMENT_…` and `SWARM_DEPLOYED_AT` variables absent. Swarm closes
the task once your program names the entry.

Add the field, or give it a list, after installing a build that knows it. An older one cannot read
the file, and holds every run until the field is gone.
