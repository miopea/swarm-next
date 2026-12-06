# 0191 — Swarm hands its skills to the sessions it starts

- Status: Accepted
- Date: 2026-11-28
- Decided by: the operator, in an interview on 2026-11-28. Asked how Swarm's
  own guidance should reach its sessions, they said "this could easily be
  rolled into mcp server in the future if it makes sense, but it cleans it up
  out of the claude config which becomes more about claude code cli in general
  not swarm specific", and chose each recommended answer below.
- Amends: ADR 0129, whose grant mod was the only plugin folder a worker
  session loaded. A session now loads two. Builds on ADR 0132: turning a
  skill off is a setting a worker reads only when it starts.
- Amended by: ADR 0194. The `swarm` plugin also holds the brief, so it is
  written even when a worker is offered no skills. And by ADR 0199: each
  skill keeps to 60 lines, with a `README.md` beside it.

## Context

Two skills that only make sense inside Swarm live in the operator's shared
Claude configuration, which every session on every machine loads:

- `task` files work the operator raises mid-task to the board as a draft.
- `swarm-checkpoint` validates, commits, and reports through the task
  lifecycle.

Both name Swarm's tools under two server prefixes, because the configuration
cannot know which name a session's server will have. Both reach sessions that
have no Swarm at all. And both change only when someone edits the shared
configuration, not when Swarm changes the tools they call.

MCP now has a way for a server to serve skills: the Skills extension,
`io.modelcontextprotocol/skills`, through `skills/list`, `skills/get` and
`resources/read`. Measured on Claude Code 2.1.332 on 2026-11-28, it does not
fit yet:

- It is a beta, behind a flag that is off on the operator's machine. Team and
  Enterprise plans have it off until an administrator turns it on, and
  `claude -p` never has it.
- Claude Code ignores `allowed-tools`, hooks and `context: fork` in a skill a
  server serves.
- Outside auto mode, loading one asks for approval, and asks again each time
  the server changes it.
- Codex does not consume it.

Swarm already gives each Claude worker session a plugin folder of its own, the
grant mod (ADR 0129), passed with `--plugin-dir`. A plugin can carry skills,
and they keep everything a local skill has. Probed on 2026-11-28
(`claude -p --plugin-dir`), a skill in a plugin named `swarm` answers both
`/probehello` and `/swarm:probehello`, so a short name keeps working.

## Decision

**Swarm writes a plugin named `swarm` for each Claude worker it starts, holding
the skills that worker is offered, and the session loads it beside the grant
mod.**

### What moves

Swarm's own skills only: `task` and `swarm-checkpoint`, rewritten for Swarm
alone. They keep their names, so `/task` and `/swarm-checkpoint` still work and
`/swarm:task` names the same skill. Skills about the operator's organisation
stay in their configuration. This decision does not move them.

### Who gets them

Only sessions Swarm starts. A session someone opens in a repository directly,
outside Swarm, can still reach the board through that repository's MCP
configuration and still receives the server's brief, which tells it to file
work with `swarm_create_task`. It gets no skills.

### Which skills a session gets

Each skill declares the roles it serves:

| Skill | Queen | Worker |
| --- | --- | --- |
| `task` | yes | yes |
| `swarm-checkpoint` | no | yes |

Queen does not commit work, so the checkpoint is not hers.

A rule can also depend on how the Hive is set up, such as a skill that needs a
connected Jira. No skill here needs one yet, so none is built until one does.

The operator can turn any skill off for the whole Hive in Settings. Off, it is
left out of every session's folder. A new skill is on until the operator turns
it off. There is no per-worker choice.

### When a change takes effect

At each worker's next start, the same as every other Hive choice. Claude reads
a plugin folder once, when the session starts. A running session keeps the
skills it started with.

So each launch records which of its role's skills were off, and the left
panel lists the running workers whose record differs from the choice now, as
ADR 0132 does for every such setting. Turning off a skill Queen is never
offered asks nothing of her. A launch recorded by an earlier release carries
no such record. It is judged by when a skill last changed, not as a value
Swarm failed to write, so a release that brings this does not ask for every
running worker to restart.

### Where the text lives

In `crates/swarm-api/skills/`, compiled into the API. The API writes the
folder beside the worker's MCP config, as `<worker>.skills/`, the same way it
writes `<worker>.settings.json`. The terminal host derives that path and passes
it as a second `--plugin-dir` when the folder exists.

That keeps every skill edit out of the worker engine build. The engine changes
once, to pass the second folder, and that change rides an engine update.

A folder the API cannot write does not stop the worker. The API removes what
it had written, so the worker starts with no skills, which is where every
session was before this, and the failure is logged. Left half rewritten, the
folder could still hold a skill the operator had turned off. When a worker is offered no skills, the folder is removed, so a stale
one never outlives the choice that made it.

## Alternatives considered

- **Serve the skills over MCP now.** Rejected for the reasons measured above.
  The skill text and the rules for who gets what do not depend on how the
  skills are delivered. Serving them over MCP later means adding the extension
  to the existing server, not rewriting the skills.
- **Put the skills inside the grant mod's folder.** It needs no engine change,
  but the terminal host rewrites that folder at every start, so two writers
  would share it. The skills would also be named after a plugin that grants
  commands. Rejected.
- **Keep them in the shared configuration.** That is the state this decision
  removes: the guidance lives apart from the tools it calls, in every session
  whether or not Swarm runs.

## Consequences

- The shared configuration can drop `task` and `swarm-checkpoint` once every
  Hive runs a release that carries them. Until then, a Swarm session has both
  copies. Probed on 2026-11-28 with both present, `/swarm:task` loaded Swarm's
  and a bare `/task` loaded the shared configuration's. With no other copy, a
  bare name loads the plugin's.
- Each skill names Swarm's tools under the server name its worker's MCP config
  uses, read when the folder is written, so neither skill lists the same tools
  under two prefixes any more.
- A schema migration adds the table of skills the operator turned off.
- The first release carrying this needs a worker engine update before sessions
  load the second folder. Until the engine swaps, the folder is written and
  nothing loads it.
- Codex workers get no skills, as before.

## Not covered

- Splitting the server's brief, which reaches sessions cut off, and turning the
  operator's routing standard into Swarm skills. Those are separate work, and
  rules that must hold in every session stay in the brief.
- Moving the Swarm tool permissions and auto-mode facts out of the shared
  configuration's settings.

## Revisit when

- Claude Code's MCP skills leave beta and work without approval prompts on the
  plans this Hive's operators use, or
- a client Swarm does not start, such as a session opened directly in a
  repository, needs Swarm's skills.
