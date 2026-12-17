# 0313 — A compaction's result is read from the send on

- Status: Accepted
- Date: 2026-12-17
- Decided by: Swarm's own worker, on the task that followed the operator's
  choice "Cut the inflow" on 2026-12-17, which asks for each compaction's
  result to be recorded.
- Builds on: ADR 0208, under which Swarm compacts Queen's context at a run's
  end and keeps Claude's account of the result with the run.
- Leaves alone: when Swarm compacts her, and how it reads her context size.

## Context

ADR 0208 had Swarm keep the tokens each compaction left and how long it took,
read from Claude's compaction marker in her conversation file. Swarm read the
last 8 MiB of the file for it.

Claude follows each compaction marker with one record of the session's data
flow. It was 6.2 MiB on 2026-12-09, 8.3 MiB on 2026-12-12 and 12.8 MiB on
2026-12-17, growing by about 0.8 MiB a day. From 2026-12-12 the record alone
was longer than the window, so the end of the file began inside it and never
reached the marker. None of the 366 compactions Swarm sent from 2026-12-11 to
18:59Z on 2026-12-17 had its result recorded, and nothing said so. The next one
was: Claude's record had started over at a few KB, and the marker was back
inside the window.

A larger window only moves the cliff. Reading back from the end until a line
older than the send fails too: a compaction writes the messages it keeps after
its marker again, with their old times, up to 69 of them.

## Decision

1. Just before Swarm sends `/compact`, it keeps where her file ends, in
   memory, with the run.
2. It looks for the result by reading forward from there, whole lines only,
   and passes over any line longer than 1 MiB without holding it. The first
   compaction at or after the send is the one it looks at. The marker comes
   before Claude's record, so it is a few KB in.
3. Each look goes on from where the last one stopped. A line still being
   written is read again once it is whole.
4. When the length at the send is not known, as after an API restart, the look
   starts 64 MiB before the end and passes over the partial first line.
5. The rest is as ADR 0208 has it: a compaction Swarm asked for, written at or
   after the send, is recorded within an hour of it.

## Consequences

- Each compaction Swarm sends gets its tokens after and its duration, so what
  a compaction leaves and costs can be measured.
- After an API restart between a send and its result, a marker more than
  64 MiB from the end is not found. At 0.8 MiB a day the record reaches that in
  about two months, and the result then goes unrecorded for those compactions
  only.
- How Swarm reads her context size is unchanged: right after a compaction the
  last 8 MiB hold only the record, and Swarm waits for her next reply.
