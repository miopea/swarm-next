# 0312 — Queen is woken only for something new

- Status: Accepted
- Date: 2026-12-17
- Decided by: the operator, who chose "Cut the inflow" on 2026-12-17 when
  shown what fills Queen's context. Swarm's own worker built it on the task
  that followed.
- Builds on:
  - ADR 0241, under which what wakes her is what her run must cover;
  - the unchanged-board recheck, which gives an unchanged list another look
    after fifteen minutes.
- Leaves alone: what counts as hers to act on, the recheck, runs the operator
  asks for, the coverage rule, and the cards she must see.

## Context

Swarm woke Queen whenever her list differed from the one her last run
started with. On 2026-12-17 she ran 551 times. 353 runs ended within ten
seconds, and 331 of those held no move or message of hers.

Watching her list's fingerprint for seven minutes that afternoon showed two
ways it differed with nothing for her to do:

- **Work left the list.** What her run settled left it after the run's
  starting list was taken, so the list at her finish differed from it, and
  the next pass queued another run. That run found a shorter list, and she
  closed it in four seconds.
- **What woke her left before the run reached her.** A draft was filed and
  routed within two seconds. The run it queued was delivered 24 seconds
  later, and she closed it in four.

## Decision

1. A run is queued for her only when her list holds an entry she has not
   looked at, or more work than she looked at. An entry is what it was: a
   task with its state and the newest activity of anyone but her, an
   attention row, a message exception, or the prerequisites hash.
2. When work only leaves her list, the list she looked at shrinks to match.
   Work that comes back unchanged, as when a date hold passes, is new again.
3. A queued run whose new entries have all left before delivery closes
   itself, as a run whose list emptied already did. It is not a look: the
   recheck still counts from her last finished run, and a run that recheck
   is due for is delivered.
4. A run the operator asks for is never closed this way.

## Consequences

- She is woken for work she has not seen, so fewer runs end in seconds with
  nothing done. Fewer review prompts reach her context, and it fills more
  slowly between compactions.
- Work that leaves her list and comes back between two of Swarm's passes,
  unchanged, is not new. The recheck shows it to her within fifteen minutes.
- Work that arrives during a run and that she has already handled still
  wakes her once after it, as before: Swarm cannot tell what she read.
