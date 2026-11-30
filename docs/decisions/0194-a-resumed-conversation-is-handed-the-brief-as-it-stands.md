# 0194 — A resumed conversation is handed the brief as it stands

- Status: Proposed. It changes what every Claude session Swarm resumes is
  shown, so it takes effect when it merges after review.
- Date: 2026-11-30
- Amends: ADR 0192, "Consequences": a worker sees the whole brief at its next
  start only when that start begins a new conversation. ADR 0191, which removes
  the plugin folder when a worker is offered no skills: the folder now stays,
  holding the brief.

## Context

ADR 0192 made every role's brief fit the 4,096 characters Claude Code keeps of
a server's instructions, and expected each session to see it whole at its next
start. Proving that live on 2026-11-30, on Claude Code 2.1.332, showed that it
does not happen when that start resumes a conversation. Swarm starts almost
every worker that way.

What one worker's own transcript showed:

- Claude Code records a server's instructions as an `mcp_instructions_delta`
  attachment: the server names added, the names removed, and the blocks added.
- This Hive reloaded onto the new brief. The worker engine update then
  restarted every session with `--resume`.
- The resumed session was sent no new block for Swarm's server. A later delta
  in the same session removed another server and added nothing.
- At the session's next automatic compaction, sixteen minutes later, every
  block was sent again. Swarm's was the new brief, whole: 3,868 characters,
  with no "[truncated]".

Queen's resumed session also had no new block after its restart.

The cause is inferred, not read from Claude Code's source. A conversation that
already holds a server's block is not sent that server's changed text until it
is compacted. So after a reload changes the brief, every resumed session keeps
the old one, its limits included, until it next compacts. An idle worker may
not compact for hours.

A plugin's SessionStart hook fills the gap. Probed with `claude -p` on 2.1.332:

- A hook with matcher `resume` runs for both `--resume` and `--continue`.
- What its command prints reaches the model. It is recorded as a
  `hook_success` attachment and sent as "SessionStart:resume hook success: …".
- 5,016 characters arrived whole.

## Decision

**Each start writes the role's standing brief, as it stands at that moment,
into the `swarm` plugin, with a SessionStart hook that prints it when the
conversation is resumed.**

- **The same text as the server's.** The brief is built as the server builds
  it for a connecting session: the same function, with the operator's choices
  read by the same reader, so the two cannot differ. A test compares the file
  with what `initialize` serves, before and after a choice changes.
- **It says what it replaces.** The text opens as the brief at this start, and
  says that where it differs from earlier instructions from Swarm's server, it
  holds. It names the server as this worker's config names it.
- **Resumed conversations only.** The hook matches `resume`. A new
  conversation receives the brief from the server when it connects, and Claude
  Code sends a compacted one the brief again.
- **Always written.** The plugin is written even when the operator has turned
  every skill off. The brief is not a skill and cannot be turned off.
- **No engine update.** The API writes it before each start, beside the skills
  (ADR 0191).

## Alternatives considered

- **Only when the brief changed.** Swarm cannot see what a conversation holds.
  It would have to record the brief each session last connected with, and
  guess whether a compaction had replaced it since. Handing it over at every
  resume costs about a thousand tokens per restart, and the same text twice is
  harmless.
- **Start a new conversation after a reload.** The server would then deliver
  the brief, but every worker would lose its context, which is what resuming
  exists to keep.
- **Wait for compaction.** This was the state before this change: correct in
  the end, after an interval nobody chose.
- **The terminal host's grant mod.** It is also a plugin each session loads,
  but it is part of the worker engine. Changing it waits on an engine update,
  which stops every session.

## Consequences

- A resumed conversation holds two copies of Swarm's brief until its next
  compaction: the one it was first given, and this one, which says it holds.
- A resumed worker reads the brief as it was written at its start. A choice the
  operator changes after that reaches the worker as it does today, at its next
  start (ADR 0132).
- Tests and the probe above prove it. The live proof needs a reload that
  changes the brief, then a resumed worker. Its transcript should show the new
  brief in a `hook_success` attachment before its next compaction.

## Not covered

- **Codex workers.** They load no Claude plugin. How Codex treats a server's
  changed instructions on resume has not been measured.
- **Sessions opened outside Swarm.** Swarm does not start them, so they get no
  plugin.
- **A running conversation between starts.** Swarm's server cannot send it a
  changed brief (ADR 0053). It gets the new brief at its next start or
  compaction.

## Revisit when

- Claude Code itself sends a server's changed instructions to a resumed
  conversation. Then the hook only repeats what the model already has, and can
  go.
