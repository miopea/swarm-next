# 0243 — A card Queen hands on names its basis

- Status: Accepted
- Date: 2026-12-11
- Amended by: ADR 0354. A ruling is no basis for handing on the undo of a release.
- Decided by: the operator, 2026-12-11 (UTC), after seeing that the board had
  stopped moving. Asked what Queen should grant herself, they chose "Writes
  and staging deploys": guarded production data writes and staging deploys
  are hers again. They also said: "there is nothing that should have caused
  us to create LESS automation", and "I approved a LOT of cards this morning
  that should have just run in general".
- Amends: ADR 0158 (her hand-off), ADR 0203 (the kinds she hands on).

## Context

Since ADR 0203 (2026-12-06), Queen answers every command card whose worker
names none of the operator's reasons. On that day the operator ruled
"Production data writes: Queen, if guarded+undoable".

Measured on this Hive's store, counting cards that named no operator reason:

| Day | Filed | Queen granted | Average wait |
| --- | --- | --- | --- |
| 2026-12-08 | 109 | 100 | 1 min |
| 2026-12-09 | 99 | 75 | 2 min |
| 2026-12-10 | 78 | 5 | 56 min |
| 2026-12-11, to 12:20Z | 44 | 0 | 102 min, up to 37 h |

From the evening of 2026-12-09, she handed each production data write and
each deploy, staging included, to the operator within about 16 seconds. Of
115 hand-offs on 12-10 and 12-11, 96 cited "my standing sweep rule" or "your
standing instruction". No resolved decision says that. The operator then
allowed 50 of the 60 cards that reached them, all with Allow: 45 production
writes, 5 staging deploys. A repository whose tasks each stop at one such
card made no progress for a day and a half. Work waiting on it in other
repositories stopped too.

Nothing in Swarm changed to cause this. Its grant guidance last changed on
2026-12-06, and that change widened what she answers. The rules that cut her
automation were these:

- **Her hourly sweep**, a scheduled prompt that exists only in her session,
  written by the operator. It says she never runs or grants deploys. A
  resolved decision on 2026-11-30 already overrode that for reviewed merges
  that deploy on their own. The line stayed in the prompt and came back
  every hour. Swarm cannot read or edit it.
- **Auto mode refused her grant 16 times** from 2026-12-07 to 12-09: deploys,
  slot swaps and two data writes. Workers carry an allow rule for Queen's
  release instruction (ADR 0131). Nothing covers her own grant tool. The
  last run of refusals came just before she began citing the sweep rule.
- **A memory note of her own** meant to keep four extra repository workers
  asleep for one night. It said to delete it after that night ended, but it
  was still there two days later. 88 tasks waited in one repository's shared
  queue behind the one worker still running.

The hand-off tool took a free-text reason. "My standing sweep rule" passed it
as easily as "it deletes a storage account". A rule only she carried could
withhold every card of a kind, and the board showed only that cards were
reaching the operator.

## Decision

1. **A hand-off names its basis.** `swarm_hand_command_to_operator` requires
   `basis`. It takes one of the kinds her guidance sends to the operator:
   - the operator's four reasons (`credentials`, `permissions`,
     `spend_over_25_usd`, `irreversible_delete`);
   - `no_undo`, `messages_people`, `altering_migration`;
   - `beyond_the_work`: the command does more than the reviewed work needs;
   - `operators_merge` (ADR 0179);
   - `auto_mode_refused`;
   - `unsure`;
   - `operator_ruling`.

   The operator reads the basis on the card before her reason, for example
   "A write with no undo. It overwrites 40 rows and saves none."
2. **A ruling needs its decision.** `operator_ruling` requires
   `source_decision_id`, and the store accepts it only for a decision the
   operator resolved in this Hive. Her own grant, a pending card, a withdrawn
   one and another Hive's card are all refused. No other basis takes a
   source. The refusal says that a rule in her own prompt, sweep or memory is
   not a ruling: grant the card, or ask the operator.
3. **Her guidance says so.** Her review guidance and the tool description
   each say that a rule only she carries keeps no card from her. Her brief
   is at its length cap, so the rule is where she hands a card on.
   A card is the operator's when one of the kinds applies, or when a resolved
   operator decision she cites says so. Otherwise it is hers to grant. The
   guidance also lists auto mode refusing her grant as a reason to hand it
   on. The tool surface moves to revision 56.

What she grants is unchanged from ADR 0203. That covers guarded production
data writes and staging deploys, which the operator's answer on 2026-12-11
confirms.

## Consequences

- Withholding a whole kind of card needs a decision the operator made. Drift
  in her prompt or memory now shows up as a refused hand-off and not as
  cards in Needs you.
- `unsure` stays a legitimate basis, and it can carry the same drift. The
  basis is in each reason's first words, so a count over a day shows
  whether `unsure` is growing in place of a source.
- `auto_mode_refused` makes the classifier's refusals countable. If they
  recur for kinds she may grant, the next step is an allow rule for her grant
  tool, measured as ADR 0131's rule was.
- Swarm still cannot see a rule in her session. Her sweep prompt and her
  memory are hers and the operator's to edit. This change stops such a rule
  from reaching a card unnoticed.

## Not addressed here

- A deep shared queue is not on Queen's list while one worker in its
  repository is running, so nothing prompts her to wake another one. ADR 0244
  takes that up, with the other work whose next move names nobody who will
  act.

## Evidence

- `a_ruling_queen_cites_is_one_the_operator_resolved` (store): a pending
  card, her own grant and an unknown id are each refused, and the card stays
  hers. An operator-resolved decision hands it on, and the card reads "Your
  ruling <id>. …". With the store's check reduced to "the decision exists",
  the test fails.
- `a_hand_off_basis_names_its_ruling_and_nothing_else_does` (domain): every
  name the tool offers parses. `operator_ruling` without a source, a source
  with another basis, and an unknown basis are refused.
- `queen_grants_a_card_whose_worker_names_no_operator_reason` (MCP): a ruling
  with no source is an error, and a named basis hands the card on.
- `a_rule_only_queen_carries_keeps_no_card_from_her`: her review guidance
  and the tool description say it, and the schema requires `basis`.
