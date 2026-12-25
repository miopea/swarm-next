# 0343 — The switchboard says when something waits

- Status: Accepted
- Date: 2026-12-25
- Decided by: The operator asked for it on task
  01a2af6b-cb0d-7080-9026-620c1212c43f ("this could easily be a push/hook for
  both sides"). Swarm's owner in this repository chose how.
- Amends: ADR 0339, point 2.

## Context

Swarm looked at the switchboard once a minute, so a task waited up to a minute
to become a draft. What Swarm sends already leaves at once. The switchboard
cannot call in: nothing on this host accepts a connection from the internet.

## Decision

1. **Swarm holds one stream open to the switchboard**, over the connection it
   signs in with. The switchboard says on it that something waits, and nothing
   more: no task, no sender, no words.
2. **An event only starts the look sooner.** One service does all the looking,
   so two looks never run at once and there is one way a draft is made.
3. **Every new stream starts with a look**, for whatever arrived while there
   was none. So no position in the stream is kept.
4. **The look once a minute stays**, for when the stream is down or not allowed.
5. **The stream is opened again when it ends.** The switchboard ends each after
   ten minutes. The wait starts at a second, doubles up to a minute, and starts
   over after a stream that lasted a minute.
6. **A stream quiet for 90 seconds is given up.** The switchboard says something
   at least every 30.

## Consequences

- The agent's owner has to choose MCP Events as how it is reached. Until then
  the switchboard refuses the stream, Swarm asks again each minute, and tasks
  arrive on the minute as before.
- No schema change and no change to Settings. The log says when the stream
  starts to work and why it stopped.
- The service is not bounded in time, unlike the others. It ends on the stop
  signal, and writes nothing that ending could lose.
