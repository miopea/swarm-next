# 0212 — A terminal that stops drawing takes one write until it draws again

- Status: Accepted
- Date: 2026-12-07
- Amended by: ADR 0217. A write the host did not answer in time is kept too,
  because the host goes on to write it.
- Decided by: no product choice. Every delivery already promised one write
  into an empty resting prompt (ADR 0067). This keeps that promise when a
  terminal stops drawing, and changes nothing a person does.
- Amends:
  - ADR 0173. A write whose render was never seen was settled only if it was a
    task message, and only once the terminal had drawn. Now any coordination
    write the host acknowledged and the terminal never drew is kept, and
    nothing else is written to that terminal until it draws again.
  - ADR 0208. Compaction is safe to ship only with this: each compaction left
    Queen's terminal not drawing for a minute or two.

## Context

On 2026-12-07, after each `/compact` Swarm typed into Queen's terminal, the
terminal's output sequence stopped moving for about one to two minutes. Its
last frame was an empty resting prompt, so every read in that time said it
was ready for input.

Deliveries to her went on in the meantime. Each was written, acknowledged by
the terminal host, and never drawn. Ten seconds later each delivery gave up:
the log line reads "render was not confirmed before the deadline" with the
baseline sequence equal to the observed one (16822 and 16822 for both).

When the terminal drew again, the writes sat in her prompt together. No
single delivery marker matched that text, so every later delivery held
behind it as somebody's typing (`PromptHoldsUnsentText`). Every run, outcome
and message to Queen was held. The first hold lasted from about 12:15Z until
the operator pressed Enter at 13:03Z. The second began at 13:18Z after the
next compaction.

ADR 0173's recovery could not help. It covers only task-message writes. It
also matches one write's marker against the prompt, and a prompt holding
three writes matches none of them.

The terminal host logged bursts of broken-pipe errors as the terminal drew
again. Why the provider drew nothing for so long is not established.

## Decision

1. **A write the host acknowledged and the terminal never drew is kept.**
   Swarm records it on the worker session, with its marker and the output
   sequence before it. One record per live session; the first stands. A write
   whose Write request timed out, or got an answer that is not an
   acknowledgement, is not kept. Its bytes may never have reached the
   terminal, and an idle terminal would then never draw past it.
2. **Nothing else is written there until the terminal draws past it.** While
   the terminal's sequence has not moved past the kept one, every delivery to
   it defers with "this terminal has not drawn since Swarm's last write to
   it". The deferral is not listed, the same as a terminal whose state cannot
   be read.
3. **Once it has drawn, one read settles the write.**
   - The prompt holds the write whole and unsent: Enter sends it, after the
     terminal's cooldown as in ADR 0173. The delivery that asked waits for the
     turn the Enter starts. If the write was a task message's, that message is
     marked delivered and its hold is cleared, so ADR 0173 does not send it
     again. An Enter that is not confirmed keeps the write, and the next
     delivery reads the prompt again.
   - The prompt is empty or holds something else: the write is let go, and the
     delivery goes on as it would have.
   - The terminal is working or asking: the write stays kept until it rests.
4. **The record goes with the session.** An ended session holds none.

This covers every terminal and every coordination write, not only Queen and
compaction. No separate hold while a compaction runs is needed.

## Consequences

- After a compaction, the first delivery to Queen goes in and the rest wait.
  When she draws again, that one is sent, and her prompt is never left
  holding several.
- Schema 245 adds `undrawn_write_marker` and `undrawn_write_sequence` to
  `worker_sessions`. Each is NULL exactly when the other is.
- A terminal that never draws again holds every delivery to it, unlisted,
  until its session ends. Writing to it would not have reached anyone either.

## Not proven

- Covered by tests that drive a fake terminal host through the freeze, the
  late draw and the Enter. Not yet observed on a Hive.
- The cause of the freeze itself, inside the provider or the terminal host.
