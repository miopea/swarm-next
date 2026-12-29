# 0259 — Broken work is undone first

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, who confirmed the Queen scope spec
  (`docs/specs/queen-scope.md`) as written on 2026-12-11. This ADR builds the
  last of the six authority changes in part 5 of its "To build" list.
- Amends: ADR 0256 (Queen's daily summary now lists what was undone).
- Amended by: ADR 0345. A failed undo's notice leads the page until it is over.
- Builds on: ADR 0203 (which undos are Queen's to answer), ADR 0209 (notices),
  ADR 0257 (a line in a message, checked by Swarm).

## Context

The spec says that when something Queen granted or released breaks, she has the
worker undo it first, using the swap back or the values the change saved, and
then tells the operator. She uses only an undo the change itself saved. A worker
that releases checks the live site afterwards and swaps back at once if that
fails.

Nothing told Queen any of this, and nothing recorded an undo. ADR 0256 left a
gap in her daily summary for it.

## Decision

1. **Queen asks on a line of its own.** In her message to the worker that ran
   the change: `Undo now: <what broke, and the undo its change saved>`. Swarm
   records the ask, and adds to the message how to carry it out and how to
   report it.
2. **The worker reports on a line of its own**, in its message to Queen on that
   task: `Undone: <what was put back, and what shows it>` or
   `Not undone: <why>`. A worker that swapped a bad release back before anyone
   asked reports the same way. When Queen has not asked, `Not undone:` needs
   `Broke: <what is broken>` beside it, or it records nothing (see "Corrected on
   its first day").
3. **The operator is told when the report arrives.** Swarm posts a notice
   holding what broke, in Queen's words, and what was put back or why it was
   not, in the worker's. The daily summary lists each one, and any ask on an
   open task that has had no report.
4. **An undo that did not work is a card.** Queen's guidance has her file the
   operator one card at once, saying what is broken and what she recommends. So
   does a change that saved no undo.
5. **No authority changes.** The undo's own command goes through a command card
   as before, and Queen answers the kinds ADR 0203 gives her. A restore of a
   database, a fix, or a reversal written by hand is not an undo.
6. **The steps are in each review's prompt** and in her `coordinate` skill,
   including that a go for a production release asks the worker to check the
   live site and swap back if it fails.

## Corrected on its first day

Within ten hours of the reload, four notices told the operator that an undo had
failed. Nothing had broken in any of the four. Queen's messages said "if it
breaks, answer `Undone:` or `Not undone:`", and workers closed a release that had
passed its check with "Not undone: every check passed".

- `Not undone:` now records an undo only when it answers a breakage somebody
  named: Queen's `Undo now:`, or the worker's own `Broke:` line. The operator is
  told what broke in the words of whoever said it.
- Without one the message still reaches Queen. Nothing is recorded, no notice is
  posted, and the tool's answer tells the worker so, with the two lines to send
  if something is broken. It is not refused: the message is true, and a refusal
  would cost a second send after each good release.
- Her daily summary leaves out the four rows already stored.
- Her guidance asks for neither line when nothing broke.

## Choices

- **`Undo now:` and not `Undo:`.** In the 45 days before this ADR, "Undo:"
  started a line in 27 messages, each time to say how a change could be put
  back. Nobody had used the other three.
- **Lines and not tools.** A running session keeps the tools it connected with
  (ADR 0053), and the moment something breaks is the wrong one to learn that.
- **A notice and not a Needs you item.** When the undo worked, nothing is left
  for the operator to do. When it did not, Queen's card is the item.

## Consequences

- The operator hears of an undo when it is reported, not the next morning.
- Swarm records what the worker says. It does not check that the site works
  again, nor that the undo used was the one the change saved.
- Swarm does not chase a missing report. The ask stays in each morning's
  summary until the worker reports or the task closes.
- If the task has closed, Queen files an urgent one for the same worker, because
  a message on a closed task is refused (ADR 0184).
- One table (schema 258). The tool list and the worker engine do not change.

## Tests

`queen_undos.rs`:

- an ask reaches the worker with how to report, and posts no notice yet; the
  report posts one notice with both sides' words, and each stage is in the
  summary of its own morning;
- an undo that failed says so in the notice and the summary;
- a worker that swapped back unasked reports the same way;
- "Not undone:" with nothing said to be broken posts no notice, is in no summary
  and is told to its worker; with a "Broke:" line it posts one that says what
  broke;
- an empty line is refused; an "Undo:" line, and a message that only mentions
  undoing, record nothing.

`daily_notices.rs`: Queen's summary carries the undone list. The existing tests
that every procedure is in each review's prompt and in the `coordinate` skill
cover the guidance.
