# 0337 — A worker cannot stop the session manager, and the engine timer survives it

- Status: Accepted
- Date: 2026-12-24
- Asked for by: the operator: "the morning outage? fix that before we cut a
  release".
- Builds on: ADR 0129 (the mod in each Claude worker's session) and ADR 0179.

## Context

On 2026-12-24 at 11:26Z a worker stopped a test server with
`kill $P $(ps -o ppid= -p $P | awk '$1>1')`. The shell that started the server
had gone, so its parent was the operator's systemd user manager. That stopped
Swarm, the workers and every other user service. Linux does not start the user
manager again by itself, so all of it stayed down until the operator logged in
56 minutes later.

`swarm-host-reconcile.timer` then had no next run. It used `OnBootSec` with
`Persistent=true`. In a new manager, systemd reads the kept time of the last run
and takes a boot trigger that has passed as used, and `OnUnitActiveSec` has no
run to count from. Four throwaway timers showed it: only the two together stop.

## Decision

1. **The timer counts from its own start.** `OnActiveSec` replaces `OnBootSec`,
   and `Persistent`, which is for calendar timers, goes. An update restarts the
   timer, because `enable --now` leaves a stuck one as it is.
2. **A command that would stop the manager is refused.** The mod refuses a Bash
   command that kills a looked-up parent process (directly, through `xargs`, or
   kept in a variable), signals every process of the user, or ends the manager
   or the login by name. The worker reads why, and what to do instead. No rule,
   mode or grant allows it.
3. **It catches a mistake, not an attacker.** It reads a few plain shapes and
   does not follow quoting tricks, script files or other languages. ADR 0190
   shows what following bash fully costs, and nobody here is hiding a kill.
4. **Restarting the manager is the operator's.** It needs root, so the install
   guide gives the commands and Swarm runs none of them.

## Not covered

- Codex workers, which have no mod.
- A manager killed by its plain process id, or from a script file.
- Stopping `swarm.target` or a Swarm service by name.
