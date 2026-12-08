# 0208 — Queen's context is compacted at the end of a run once it passes 300k tokens

- Status: Accepted
- Date: 2026-12-06
- Amended by: ADR 0234. A review queued for her also holds the compaction,
  so it is delivered first.
- Decided by: the operator, 2026-12-06, in the speed work agreed with them:
  Swarm sends `/compact` at the end of a Queen run, while her prompt rests and
  her context is past a threshold. The operator chose 300k tokens.
- Builds on: ADR 0091 (bounded Queen run history), ADR 0123 (Swarm types a
  slash command into a resting Claude), ADR 0160 (Queen starts a new
  conversation each week).

## Context

A Claude conversation carries everything since its last compaction into every
turn. Queen's context only grows between compactions, and a large context
makes each of her turns slower and dearer.

ADR 0160's weekly fork stops her conversation file growing. It does not
shrink her context: the fork starts at the last compaction and carries every
turn since.

Claude compacts by itself only near the end of its window. When it does, it
compacts in the middle of whatever turn reached the limit, and the turn
waits. Claude's own compactions of one long worker conversation took 52 to
111 seconds.

Queen works in runs (ADR 0091). When a run finishes and her prompt rests,
nothing of hers is in flight: it is the cheapest moment to compact.

Swarm can read her context size. Claude writes each reply's usage into the
conversation file: input, cache creation, cache read and output tokens. Their
sum is her context after that reply. A compaction writes a
`compact_boundary` line with the size before and after, how long it took,
and whether it was asked for (`manual`) or Claude's own (`auto`).

## Decision

1. **The size is read from the end of her own conversation file.** Swarm
   reads at most the last 8 MiB of the file her pinned conversation names, in
   Claude's projects folder (`$CLAUDE_CONFIG_DIR`, else `~/.claude`). The size
   is the newest of her own replies, or the size after a compaction when that
   is newer. Subagent turns, Claude's own notices (empty usage) and a line
   still being written are skipped. The reading is cached against the file's
   length and modification time.
2. **`/compact` is sent once per run, only at the run's end.** All of these
   must hold:
   - a run has finished within the last hour;
   - no compaction is recorded for it yet;
   - her prompt reads resting;
   - no run is in flight, no Steward takeover is active, and the operator is
     not engaged with her terminal;
   - her context is above 300,000 tokens.

   It goes through the same guarded delivery as every coordination message,
   so it is written only into an empty resting prompt and waits while the
   operator's presence holds automation. Unlike `/restart`, it waits out the
   minute's cooldown after another delivery to her (`Cooled`): nothing about
   it is urgent.
3. **Each compaction is on her run history.** Sending records the run, the
   time and her size before. When a manual compaction appears in her file
   after the send, within an hour, Claude's own account is added: when it
   finished, her size after, and how long it took. A send whose result never
   appears stays recorded as sent. The record is deleted with its run.
4. **A file Swarm cannot find or read sends nothing,** and says so once in
   the log until it changes. An unknown size is never read as a small one.
5. **Developer Dogfood lists each compaction** under Queen's run history:
   before and after, or that Claude's result was not seen.

## Consequences

- Queen's context drops back after any run that leaves it large, at a moment
  no turn of hers is waiting.
- Schema 242 adds `queen_compactions`, one row per run at most, kept as long
  as the run's history.
- A run whose end passes while she is busy for an hour, or while the operator
  works with her, is not compacted. The next run's end gets its chance.
- The API reads Claude's projects folder from its own environment. A Hive
  whose terminal host gives Claude a different `CLAUDE_CONFIG_DIR` finds no
  file, and the log says so.
- The send waits on operator presence like every message Swarm types, so a
  present operator holds compaction too.
