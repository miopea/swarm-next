# Deployment hooks

A deployment hook is a program Swarm runs when work ships. Set one when
something outside Swarm should hear that a task reached production, such as a
tracker that still says the work is being built. The decision is ADR 0317.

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
