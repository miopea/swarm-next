# 0217 — A write the host did not answer is kept like an undrawn one

- Status: Accepted
- Date: 2026-12-07
- Decided by: no product choice. ADR 0212 already promises one unread write per
  terminal. This makes the promise hold when the host is slow to answer, and
  changes nothing a person does.
- Amends:
  - ADR 0212, decision 1. A write whose Write request timed out was not kept,
    on the grounds that its bytes might never reach the terminal. Now it is
    kept, the same as an acknowledged write the terminal never drew. A write
    the host answered with anything other than an acknowledgement is still
    not kept.

## Context

On 2026-12-07 at 23:23Z Swarm sent Queen `/compact`. It finished at about
23:24:22Z. In the next twenty seconds Swarm wrote her next review, then a
worker's message. The terminal host answered neither write within ten seconds
("a coordination write was not answered in time"). Both were written from the
same output sequence, so the terminal had drawn nothing between them.

The host wrote both later. They sat together in Queen's prompt, a marked paste
each, and nothing pressed Enter. The operator found them there.

The review's own recovery (`settle_uncertain_queen_review`) presses Enter only
when its paste stands alone at the end of the prompt. The message's recovery
(ADR 0173) does the same for its own. Two pastes together match neither.

ADR 0212 already holds a terminal to one unread write, so writes cannot pile up
like this. It kept only writes the host acknowledged. A timed-out write was
left out because an idle terminal might never draw past bytes that never
arrived, which would hold every delivery to it for good. The day's evidence
says such writes do arrive. Each timed-out write to Queen that evening landed
in her prompt within about a minute: a review at about 20:45Z, and both writes
above.

The old reasoning was also weaker than it looked. Dropping a request only
closes its socket, and the host goes on to carry the write out.

## Decision

1. **A write the host did not answer in time is kept as undrawn.** It is
   recorded on the worker session with its marker and the output sequence
   before it, exactly as ADR 0212 records an acknowledged write the terminal
   never drew. Its delivery is still reported uncertain, and its message is
   still held unconfirmed by ADR 0173.
2. **Everything else in ADR 0212 applies unchanged.** Nothing more is written
   to that terminal until it draws past the write. Then one read settles it:
   - whole and unsent in the prompt, Enter sends it;
   - gone, the write is let go;
   - the terminal working or asking, it waits.
3. **An Enter that sends Queen's uncertain review confirms that run.** When the
   kept write's marker is the run whose delivery went uncertain, the run is
   marked delivered, as ADR 0212 already marks a task message delivered. She
   has it, so it no longer waits as uncertain while she works it.
4. **A write the host answered with anything other than an acknowledgement is
   not kept.** The host replied, and did not say it wrote the bytes.

## Consequences

- After a compaction, a slow host costs one write, not a stack of them. The
  first write lands alone, and the next delivery finds it and sends it.
- No schema change. The record ADR 0212 added holds this write too.
- A write the host truly never carries out now holds that terminal, unlisted,
  until the terminal draws or its session ends. This is the risk ADR 0212
  declined. It is taken here because every write measured landed. Writing on
  regardless is what stacked the prompt.
- The engine update that answers writes within two seconds (ADR 0215) should
  make timeouts rare. This covers the ones that remain, and a Hive still on
  the older engine.

## Not proven

- Covered by a test whose fake terminal host never answers a write and later
  draws it. Not yet observed on a Hive.
- That a timed-out write always lands. Every one measured on 2026-12-07 did.
