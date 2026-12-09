# 0237 — A subagent's dialog outlives the main session's turn

- Status: Accepted
- Date: 2026-12-09
- Amends: ADR 0236, decision 1 and its rejected reading of a subagent's batch

## Context

ADR 0236 names the tool of a dialog a subagent opens, from its
`PermissionRequest`, on the main session's turn. The engine still cleared that
name, and the wait, whenever the main session's turn ended or moved on: its
`Stop`, a new prompt, a failed turn, or one of its batches resolving.

A background subagent runs on after the main session's turn ends, so that
order is ordinary. The first prompt after the engine update that carried
ADR 0236 was one: a subagent's dialog the operator denied, recorded with no
tool. Probes on Claude Code 2.1.340, with logging hooks and the dialog answered:

| Seconds | Hook | From |
| --- | --- | --- |
| 1.7 | `PermissionRequest`, naming Bash | the subagent |
| 4.1 | `Stop`, listing one running subagent | the main session |
| 7.8 | `Notification`, `permission_prompt` | the main session |

With two background subagents, the other subagent's batch, a new main-session
turn and a second `Stop` all came between the dialog and its notification.
Then:

- The dialog's own subagent sent a `PostToolBatch` with the same `agent_id`
  once the operator answered: allowed (with a `PostToolUse` first) or denied.
- The `Stop` that followed listed no subagent.
- A main-session `Stop` lists every subagent still running, as `subagent`.

## Decision

1. **A subagent's open dialog is not the main session's.** The engine keeps
   which subagent asked, by its `agent_id`, bounded to 64 characters, on the
   host only. While a subagent's dialog is open, the main session's `Stop`,
   new prompt, failed turn and resolved batches leave the dialog's tool and
   Claude's wait on it as they are. They still end the main session's own
   waits. A question the main session asks still takes the one wait, as
   before.
2. **That subagent's batch answers it.** The engine reads a subagent's
   `PostToolBatch` for its `agent_id` alone. When it is the subagent whose
   dialog is open, the dialog has been answered, allowed or denied: its tool
   and the wait end. Another subagent's batch ends nothing. The batch still
   goes on to native interview capture, as it did when it was dropped.
3. **A `Stop` that lists no subagent ends it.** Claude lists each running
   subagent among a `Stop`'s background tasks, which the engine counts as
   "others". A `Stop` with no others and no workflows proves no subagent's
   dialog is open, which bounds one whose batch never came. A `Stop` that
   could not list its tasks proves nothing and ends nothing.
4. **The compact form carries the asker.** The hook helper forwards a
   subagent's `PermissionRequest` with its `agent_id`, so the host can match
   the batch. Nothing else of the hook is added.
5. **Nothing answers a dialog,** as in ADR 0236.

## Rejected

- **ADR 0236's reason for not reading a subagent's batch.** It held that the
  batch "would also clear a wait the main session is still in". Matched to
  the subagent that asked, it ends only that subagent's dialog.
- **Keeping only the tool's name across the main session's turn.** When
  Claude's notification comes before the main session's `Stop`, the `Stop`
  would still end the wait, and the Needs you card would go while the dialog
  is open.
- **Ending a subagent's dialog on `SubagentStop`.** A subagent's dialog
  resolves its batch before the subagent can stop, and a stopped one is
  bounded by the next `Stop`. Nothing measured needs it.

## Consequences

- A background subagent's dialog is named in Needs you and in the prompt
  history, whatever the main session does while it waits.
- One dialog is tracked at a time. If a second dialog opens while the first
  waits, the second is named. When a main-session question takes the wait and
  is answered, the subagent's dialog keeps its name but not its wait, because
  Claude does not notify again.
- This is engine code. It takes effect after the worker engine update.

## Not proven

- On a live worker: that no prompt opened after the engine update that
  carries this has a NULL tool.
- Why one worker's `Artifact (list)` dialog asked. Listing the operator's own
  and shared artifacts did not ask in auto mode, measured. Reading an artifact
  created outside the operator's organization asks on its own each time, by
  Claude Code's own rule. A dialog that holds a worker until the operator
  answers it is that rule working. Swarm does not shorten it by answering for
  the operator.
