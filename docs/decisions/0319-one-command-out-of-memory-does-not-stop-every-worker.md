# 0319 — One command out of memory does not stop every worker

- Status: Accepted
- Date: 2026-12-18
- Asked for by: the operator, after the worker engine went down several
  times in one afternoon and a reboot did not stop it.

## Context

Every worker's session, and every command a worker runs, lives inside the
terminal host's systemd unit. The unit did not set `OOMPolicy`, so it had
systemd's default, `stop`: when the kernel's out-of-memory killer kills any
process in the unit, systemd stops the whole unit. With
`KillMode=control-group`, that ends every worker's session.

On 2026-12-18 the kernel killed one worker's video encode test three times,
at 20:28Z, 20:34Z and 21:07Z. It held 51 to 63 GB on a 62 GB machine. The
worker started it again after each restart, once after a reboot. Each kill
stopped the engine and every worker with it. The unit's own log says only
`oom-kill`, so it read as the engine crashing.

## Decision

The terminal host unit sets `OOMPolicy=continue`. A process the kernel kills
for memory ends alone. The engine and the other workers' sessions go on, and
the worker whose command died sees it fail in its own shell.

The package test refuses a template without it.

## Consequences

- One runaway command costs its own worker one command, not every worker
  its session.
- If the kernel picks the terminal host's own process, the unit still fails
  and restarts as before. It picks the largest process, and the host is
  small.
- The setting reaches a Hive with the next install or reload, which renders
  the units and reloads systemd. The engine does not need to restart for it.
- Measured on this machine's systemd with two throwaway units, each capped at
  64 MB with a child allocating 256 MB. With `stop`, the unit ended
  `failed`, `Result=oom-kill`. With `continue`, it stayed `active (running)`.

## What it was weighed against

- **A memory cap on the unit.** It would set a limit on the operator's
  machine that Swarm cannot size, and a command hitting it would still stop
  every worker under `stop`.
- **A cgroup per worker session.** It would contain one worker's memory, but
  it changes how the engine starts sessions, and the stop policy would still
  apply to whichever unit held the command.

## Removal condition

None.
