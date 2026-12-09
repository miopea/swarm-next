# 0236 — A subagent's permission dialog is named, with the tool's action

- Status: Accepted
- Date: 2026-12-08
- Amends: ADR 0206, decision 1; ADR 0218
- Amended by: ADR 0237. A subagent's dialog keeps its tool and its wait
  through the main session's turn, until that subagent's own batch answers it
  or a Stop lists no subagent running.

## Context

ADR 0206 names the tool a worker's permission dialog is for, from Claude's
`PermissionRequest` hook. ADR 0218 keeps each closed prompt so prompts can be
counted. Its first day of rows, from 01:45Z on 2026-12-08, had two gaps.

**Five of 43 prompts named no tool.** The engine read every hook that carries
an `agent_id` as a subagent's, and dropped it. A probe on Claude Code 2.1.339
showed what a subagent's dialog sends:

| Hook | `agent_id` | Session id |
| --- | --- | --- |
| `PermissionRequest`, naming the tool | present | the main session's |
| `Notification`, `permission_prompt`, 6 s later | absent | the main session's |

So Swarm recorded the wait from the notification, and had dropped the hook
that named its tool. The notification's own message is only "Claude needs
your permission", so it cannot name the tool either.

**Two Artifact prompts could not be told apart.** The Artifact tool reads,
lists, publishes and deletes through one name and an `action` field. The
history kept only `Artifact`, so it could not say whether either prompt was a
read. That was the operator's report: workers stop for approval "to read
artifacts".

The same probe, in auto mode, listed and read one of the operator's own
artifacts with no prompt. ADR 0206 already notes that reading another
organization's artifact is a safety check with no "don't ask again".

## Decision

1. **A subagent's dialog names the main session's wait.** The engine reads a
   `PermissionRequest` whether or not it carries an `agent_id`. Its tool is
   kept on the main session's turn, as a main session's dialog is. Every other
   hook a subagent sends is still dropped: its Stop, its question, its batch
   and its refusal say nothing about the main session's turn.
2. **The dialog names the tool's action when its input gives one as a word.**
   From the tool's input the engine reads one field, `action`. It keeps it
   only when it is a single word: 1 to 24 lowercase letters, digits and
   underscores, starting with a letter. The dialog is then named
   `Artifact (read)` or `Artifact (publish)`, still bounded to 64 characters.
   A URL, a path or a sentence fails that test and is left off, so no text a
   person wrote comes through. Every other field is skipped unread. An input
   of any other shape leaves the hook read as before.
3. **Only the dialog reads it.** A refusal (`PermissionDenied`) still names
   the tool alone.
4. **Nothing answers a dialog.** The hook still prints nothing. Swarm adds no
   allow rule for Artifact reads: an own artifact's read did not prompt, and
   another organization's is a safety check an agent must not answer for the
   operator. Such a prompt stays in Needs you (ADR 0206).

## Rejected

- **Naming the dialog from the notification's message.** It reads "Claude
  needs your permission", with no tool.
- **Reading a subagent's batch to clear the tool.** A subagent's batch
  resolving would also clear a wait the main session is still in.
- **An allow rule or a hook that approves Artifact reads.** Nothing measured
  shows an own read prompting. Approving another organization's read would
  answer a safety check on the operator's behalf.

## Consequences

- The Needs you card says, for example, "It asks to use Artifact (read)."
- The history counts reads and publishes separately.
- This is engine code. It takes effect after the worker engine update, for
  sessions started on the new engine. A worker still on the old engine
  records as before.
- A subagent's tool stays on the turn until the main session's own call
  resolves. If a different dialog with no `PermissionRequest` opened before
  then, it would carry that tool. No such dialog has been observed.

## Not proven

- That all five unnamed prompts were subagents'. The probe proves the
  mechanism, not each row; workers' transcripts are not read for it. A day of
  rows after the engine update will say whether any prompt still has no tool.
- That an Artifact read ever prompts on a worker. The next day of rows will
  name any that does.
