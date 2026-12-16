# 0206 — A worker stopped at a permission prompt is in Needs you

- Status: Accepted
- Date: 2026-12-06
- Amended by: ADR 0218. A prompt a look sees end is kept, bounded, so
  prompts can be counted afterwards.
- Amended by: ADR 0236. A subagent's dialog names its tool, and a tool's
  action is named with it when its input gives one as a single word.
- Amended by: ADR 0272. Queen reads it as well, wherever she reads about that
  worker or the work behind it.
- Amended by: ADR 0275. Swarm answers no to a prompt nobody has answered in 30
  minutes, and the item says when. It still answers nothing yes.
- Amended by: ADR 0307. A dialog that is the question of one of the worker's
  own pending cards is not shown: the card is already there.
- Decided by: the operator, on 2026-12-06, on a card "When a worker stops on
  a permission prompt, should Swarm put it in Needs you, naming the tool?":
  they chose "Yes, at once".

## Context

A worker that reaches a permission dialog stops until somebody answers it in
its terminal. Some dialogs cannot be allowed ahead of time: reading another
organization's artifact is a safety check with no "don't ask again".

Swarm already knows the wait. Claude's permission notification arrives about
six seconds after the dialog opens, and the roster shows the worker as
Awaiting you. Nothing else does:

- Swarm records that a dialog is open, not which tool it is for.
- Needs you shows a stopped worker only when a delivery is held behind it,
  and only after 15 minutes (the held-delivery card).

So the operator learns of the stop when they next read the roster, or a
quarter of an hour later if something was waiting to be delivered.

## Decision

1. **The engine reads the tool's name, and only that.** Each worker's
   settings register Claude's `PermissionRequest` hook beside the turn hooks.
   Swarm reads `tool_name` from it, bounded to 64 characters. The tool's
   input, its URL, its command and every other field are skipped unread, as
   for every turn hook. The name is kept on the turn until the wait resolves,
   the turn ends, or the next prompt starts. The hook prints nothing, so it
   never answers the dialog.
2. **The wait still starts at Claude's notification.** A dialog answered in
   the terminal within about six seconds raises nothing, as today.
3. **Each look at the live sessions records it.** The supervisor's pass and
   the roster's read both come through one function, which writes one row
   for each worker waiting at a permission prompt: the tool, and when Swarm
   first saw the wait. Only Claude's own report counts, never the screen's
   guess, and only while the worker reads as waiting on it.
   - The row goes when a look sees that worker not waiting, or finds it with
     no live session.
   - A worker whose session a look could not read keeps its row, so a failed
     read never turns one dialog into two pushes.
   - Another tool is a new dialog and a new row.
   - Archived workers are left out, as the roster leaves them out.
4. **Needs you shows one card per worker,** naming the worker and the tool,
   with Open to go to its terminal. The roster carries the same rows, so the
   page and the server's count agree. It is counted and pushed like every
   other item. The push says only that the Hive needs the operator, as every push
   does; it names neither the worker nor the tool.
5. **How soon.** The item appears on the supervisor's next pass, at most 30
   seconds after Claude's notification, so within about 40 seconds of the
   dialog opening. The card that asked said "about six seconds": that is
   when Claude reports the wait, not when the item lands. The engine has no
   channel to wake the API sooner.

## What this does not do

- It answers no dialog, allows no tool, and changes no permission rule.
- It does not read what the tool would do.
- A worker held at a dialog with a delivery waiting behind it for 15 minutes
  also raises the held-delivery card. Answering the dialog clears both.

## Consequences

- Schema 241: `permission_prompts`, one row per waiting worker, and the
  notification kind `permission_prompt`.
- The worker engine changes: the new hook and the turn's tool name take
  effect after the worker engine update, and a worker's settings carry the
  hook from its next start.
- The roster names the tool beside Awaiting you.

## Context, continued: why this and not an allow rule

The task asked first for an allow rule, so a read-only artifact read would not
stop a worker at all. Claude marks reading another organization's artifact as
a safety check without a "don't ask again", so an allow rule most likely cannot
silence it. That was read from Claude's code, not tried. The operator was asked
what Swarm should do instead and chose this.

## Evidence

- Engine tests: a `PermissionRequest` reads as the dialog's tool, bounded,
  with its input, URL and suggestions never kept, and its compact form reads
  back the same. A dialog with no tool says nothing. The tool lasts until its
  call resolves, the turn ends or fails, and a dialog alone is not yet a wait.
  The settings test pins the new hook, installed once.
- Persistence tests on a real SQLite store: one Needs you item per waiting
  worker, keyed by when it was first seen; a look that could not read a worker
  keeps its row; another tool is a new item; a wait without a tool is still an
  item; it reaches the push queue.
- API tests: a permission wait carries its tool only while the worker reads
  as waiting on it, never for a question or a busy screen; a look clears only
  the workers it saw.
- Web: the card's tests, and the app harness rendered in light and dark at
  393, 1024, 1366 and 2000 px with no horizontal overflow.

## Not proven

- No live dialog has raised the item yet. That needs the worker engine update
  and a worker restarted onto the new hook.
- That an allow rule cannot silence the artifact read was read from Claude's
  code, not tried.
