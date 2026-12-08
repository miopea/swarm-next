# 0218 — A closed permission prompt is kept for counting

- Status: Accepted
- Date: 2026-12-08
- Amends: ADR 0206, decision 3
- Amended by: ADR 0236. The kept tool names a subagent's dialog too, and
  the tool's action when its input gives one as a single word.

## Context

ADR 0206 keeps one row per worker waiting at a permission prompt, and deletes
it when a look sees that worker not waiting. Nothing else records the prompt:

- the push Swarm sends for it is deleted once it is sent;
- no log line names it.

So a prompt that closed before somebody looked leaves no trace. Four spot
checks over a day found the table empty each time. That did not say whether
no prompts had happened, or whether the hook never fired.

The operator reported that workers stop for approval to read an artifact "all
the time". To act on that, Swarm needs to say how often prompts happen, for
which tools and on which workers, without anyone watching at the right minute.

## Decision

1. **A prompt that a look sees end is kept.** The row moves to
   `permission_prompt_history` with its worker, tool, the time Swarm first
   saw it, and the time of the look that saw it gone. A prompt ends this way
   when:
   - the worker is seen not waiting;
   - the worker has no live session;
   - another tool's dialog replaces it, which ADR 0206 already counts as a new
     prompt.

   A look that could not read the worker closes nothing, as in ADR 0206.
2. **The history is bounded.** Each look drops prompts that closed more than
   30 days ago, and keeps at most the newest 2,000.
3. **It is a record, nothing more.** It reaches no page, card or push.
   Needs you and the roster read the open rows exactly as before. Counting is
   a read-only query against this table.

## Consequences

- Schema 247 adds `permission_prompt_history`, empty to start: a prompt that
  closed before the step left nothing to keep.
- It is app code. It takes effect on reload; the worker engine is unchanged.
- A deleted worker's prompts go with it, as its open row already does.

## What it does not count

- **A prompt answered before the next look.** Claude reports the wait about
  six seconds after the dialog opens, and the supervisor looks at most every
  30 seconds. So a prompt answered within about 36 seconds may leave no row.
  The history counts the prompts that held a worker past a look, which are
  the ones that waited on the operator.
- **Exact times.** Both times are those of looks, up to 30 seconds after the
  real moment.
- **Who answered the prompt, or how.** Swarm does not know.

## Evidence

- Store tests on a real SQLite store:
  - A prompt seen answered is kept once, with its first-seen and closing
    looks.
  - A look that could not read the worker keeps nothing.
  - Another tool closes the prompt before it.
  - The history drops prompts closed over 30 days ago and keeps the newest
    2,000.
- Ablations:
  - Without the move into the history, three of those tests fail.
  - Without the pruning, the bounding test fails.
- The schema-step test covers the new table.

## Not proven

- No live prompt has reached the history yet. That needs this release
  reloaded and a worker stopping at a prompt.
