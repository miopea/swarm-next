# 0257 — Queen names what she relies on

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, who confirmed the Queen scope spec
  (`docs/specs/queen-scope.md`) as written on 2026-12-11. This ADR builds four
  of the six authority changes in part 5 of its "To build" list: drafts,
  product answers, closing, and asking the worker first. Ticket status updates
  and undoing first each get their own ADR.
- Builds on: ADR 0223 (who set a date), ADR 0227 (a Split line), ADR 0243 (a
  card Queen hands on names its basis), ADR 0249 (Queen's own limits).
- Amended by: ADR 0274. A message from a worker the operator named closes work
  as their own decision does.

## Context

The spec lets Queen decide four things herself, each on a condition:

- route a draft whose repository and outcome are clear;
- answer a worker's product question when a recorded ruling, spec or ADR
  settles it, citing that source;
- abandon a duplicate or superseded task, naming the task that carries its
  work, and never one with commits or a deployment;
- hand a card on as unsure only after the worker has answered her.

Read on the operator's Hive, over the 30 days before this ADR:

- Queen abandoned 113 tasks. Nothing checked any of them. 7 had commits
  recorded and 3 had a deployment. 55 named another task in their note, 39
  named only a decision, and 19 named neither.
- Those 19 were mostly work that did not exist: a reminder email, a note that
  asks for nothing, a check already done elsewhere.
- She wrote "RULING:" at the start of a line in 10 messages, each time for a
  ruling of her own.
- She can hand a card on as `unsure` with nothing showing she asked.
- The condition on drafts was written nowhere she reads.

## Decision

1. **Closing names its ground.** When Queen abandons or retires a task, her
   note holds exactly one of these lines, and Swarm refuses the move without
   it, saying which to add:
   - `Carried by: <full task id>` names the one task that carries the work. It
     must be another task on this board, and not an abandoned one. A completed
     task counts: the work is done there.
   - `Source: decision <full id>` cites the operator's ruling. It must be a
     decision the operator resolved in this Hive and nobody has superseded. A
     card Queen granted is not one.
   - `No work: <what shows it>` says there is nothing to do, and how she knows.
2. **Work that was built closes on the operator's ruling.** A task with
   commits or a deployment recorded is closed as not done only with the
   `Source: decision` line.
3. **Both doors.** Abandoning and retiring are checked alike, in the store, in
   the transaction that closes the task. A rule on one would send the work
   through the other.
4. **An answer cites a ruling that exists.** When Queen's message to a worker
   has a `Source: decision` line, Swarm checks the decision the same way and
   refuses the message if it does not hold. A message with no such line is
   sent: Swarm cannot tell a product question from any other, so it does not
   guess. A `Source:` line naming a spec or an ADR is not checked, because the
   worker can open the file it names.
5. **Unsure means she asked.** The basis `unsure` (ADR 0243) is refused until
   the worker that filed the card has answered a question she sent, after the
   card was filed, on a task the card is about. A card about no task has
   nowhere to ask, and is not held. A worker that never answers holds nothing
   up: the card goes to the operator at her limit (ADR 0249).
6. **Drafts are guidance.** Whether an outcome is clear is a judgement, so
   Swarm does not check it. Each review's prompt and her `coordinate` skill
   now state the test, with the other three rules.

## Choices

- **`No work:` is an addition to the spec's words.** The spec names duplicate
  and superseded tasks. It does not say what Queen does with a draft that asks
  for nothing. Triage of drafts was already hers, with abandoning named as one
  of its outcomes, so this keeps that and makes her say what she saw. Refusing
  it would have left about one closing in six with no honest way through.
- **A line in the note, not a new tool argument.** A running session keeps the
  tool arguments it connected with (ADR 0053), so a required argument would
  refuse every closing until she reconnected. The refusal teaches a line at
  once.
- **`Source: decision` and not `Ruling:`.** Date holds already cite a decision
  that way (ADR 0223), and Queen uses "Ruling:" for her own.
- **The operator and Swarm's own sweeps are not asked.** The rule is on
  Queen's judgement. A worker still cannot close work at all.

## Consequences

- A closed task says where its work went, or whose ruling ended it, in a form
  a later reader can follow.
- A ruling the operator gave at a worker's prompt, and the worker relayed, is
  not enough to close work that was built. It becomes one decision first.
- Two of the spec's conditions stay unproved by code: that a draft's outcome
  was clear, and that an answer which cites nothing was not a product answer.
- The citation check also tightens ADR 0243: a superseded decision no longer
  serves as the `operator_ruling` basis.
- No schema change, and the worker engine does not change.

## Tests

`queen_sources.rs`:

- a duplicate with no line, a shortened id, its own id, a task not on the
  board, an abandoned carrier, or two lines is refused and does not move;
- work with a commit is refused on a carrier or a `No work:` line, refused on
  a pending decision, and closes on a resolved one;
- a superseded ruling closes nothing, and its replacement does;
- retiring is refused and allowed on the same lines as abandoning;
- the operator closes work with no line, built or not;
- an answer citing a pending decision is refused and not recorded, and one
  citing a resolved decision, a file, or nothing is sent.

`queen_grants.rs`: `unsure` is refused before she asks, while the worker has
not answered, and on an exchange from before the card was filed; it is taken
once the worker answers.

`agent.rs`: through the tool itself, both refusals show Queen the line to add,
and a closing that has it goes through.
