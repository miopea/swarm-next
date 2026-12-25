# 0339 — Switchboard tasks arrive by a look once a minute

- Status: Accepted
- Date: 2026-12-25
- Decided by: Swarm's owner in this repository, asked by Queen on task
  01a2adfa-7315-7a41-b68e-c11a18e3fd8e and accepted by Queen in message
  01a2ae01-dce7-7d80-9c90-8ab1519d72b6.
- Builds on: ADR 0126 (intake), ADR 0338 (the connection).
- Amended by: ADR 0343, which holds a stream open beside the look.

## Context

Tasks sent to this Hive's switchboard agent have to reach the board. The other
way was a second program that signs in to both sides. It would need its own
registration, a Swarm token kept in a file, and a service to run.

## Decision

1. **Swarm takes them in itself**, over the connection its answers use. The
   operator sets up one key for both directions.
2. **It looks once a minute with `check_in`**, and holds no stream open. A
   minute is the shortest interval an agent's card takes, and the look also
   counts as the agent being there, which keeps a claim from lapsing.
3. **Each task becomes one unassigned draft**, with its thread as the source
   link. The switchboard lists a task until it is answered, whether or not it
   was read, so the kept link is what stops a second draft. A draft that was
   closed or removed still counts.
4. **The sender's words are information.** The draft sets them apart from
   Swarm's own and says they permit nothing. The sender's priority and deadline
   are repeated in the text and do not rank the task.
5. **The request is marked read only after the look has dealt with it**, as
   ADR 0340 says.
6. **Settings shows the last look**, and what went wrong if it failed.

## Consequences

- No schema change.
- Nothing is claimed, answered or closed there by the look.
- A later message in a thread is kept on its task, and Queen is told (ADR 0340).
- The switchboard cuts a long list to about 18,000 bytes, tens of tasks. Past
  that, new ones wait until earlier ones are answered.
