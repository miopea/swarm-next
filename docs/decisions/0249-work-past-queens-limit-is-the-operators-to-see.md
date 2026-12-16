# 0249 — Work past Queen's limit is the operator's to see

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, in the Queen scope interview of 2026-12-11
  (`docs/specs/queen-scope.md`, "Limits on Queen herself"). This ADR builds
  the second of that spec's parts.
- Amended by: ADR 0304. Queen is reminded of a review at half her limit,
  and only a move restarts her clock on a review.
- Builds on: ADR 0158 and ADR 0203 (the command cards Queen answers),
  ADR 0243 (a card she hands on), ADR 0241 (what is on her list), ADR 0221
  (an item in Needs you that owes the operator nothing to press).

## Context

Swarm limits a worker's silence and a queue's wait. It also hands Queen a
shared queue head and a release head past their limits (ADR 0244, ADR 0246).
Nothing limits Queen herself. A command card she may grant is kept out of the
operator's Needs you on purpose, so if she does not answer it, nobody sees it.
A draft or review that is hers stays hers however long it sits.

The spec sets her limits, with day and night taken from the operator's Night
Watch hours (22:00 to 07:00 New York on this Hive):

| Work waiting on her | Day | Night |
| --- | --- | --- |
| A command card | 30 min | 2 h |
| A draft or review | 2 h | untouched at 08:00 |

Work of hers past its limit goes to the operator's Needs you as an item.

Measured on this Hive on 2026-12-11 at about 19:45Z:
- In 14 days, 970 command cards were hers to answer. She granted 514, on
  average 4 minutes after filing; 6 waited more than 30 minutes, the longest
  291. She handed 430 on.
- Of 25 tasks in Review and none in Draft, 2 were hers and not held; both
  had been touched within the last 11 minutes.

So these limits fire when she stalls, not in the ordinary run of her work.

## Decision

1. **Her limits are read from the Night Watch hours,** whether or not Night
   Watch is switched on, since the hours are what the operator calls the
   night. With no hours set, every hour counts as day. The domain rule is
   `queen_due` in `swarm-domain/src/queen_limits.rs`; the store gives it the
   Hive's clock.
   - A card: 30 minutes from its filing when it is filed by day, 2 hours when
     it is filed at night.
   - A draft or review: 2 hours untouched by day. When those 2 hours end at
     night, or it starts waiting at night, it is late once still untouched an
     hour after the night ends: 08:00 when the night ends at 07:00. The hour
     follows the operator's hours, so a later night end moves it too.

2. **A card past her limit is handed to the operator.** The coordinator hands
   it on as a card she hands on herself is handed on (ADR 0243):
   - it joins their Needs you and notifies them;
   - it is no longer hers to grant, so her list and her coverage drop it;
   - its reason reads "Queen's limit passed: 30 minutes for a card filed by
     day, and she had not answered it. Swarm handed it to you (ADR 0249)."
   - if she tries to grant it, the refusal says her limit passed, not that she
     handed it on.

   The coordinator wakes when the next card's limit passes, as it wakes when
   a pacing cooldown ends (ADR 0140), so the hand-on does not wait for its
   30-second tick. It hands each card on once.

3. **A draft or review past her limit is listed in Needs you,** one item per
   task, on the waiting-on-you list beside operator actions and silent waits.
   - Hers means on her list (`ACTIONABLE_TASKS`): a draft, or a review not
     behind unfinished work and not handed back to its worker. One with a
     pending card is left out, because the card is the wait.
   - Its limit counts from the latest of: its last change, the answer to a
     review she handed back, a prerequisite finishing, a decision on it being
     answered, and her own last activity or message on it. A review receipt
     she records writes activity, so it counts.
   - The item owes the operator nothing, so it has no Done. It names the task,
     how long it has gone untouched and when her limit passed, and offers to
     open the task. It goes when she touches the task or the task moves.
   - Nothing is stored. The list is read from the tasks each time, so it
     cannot disagree with the board and needs no timer.
   - The badge counts it, and a push goes out under the `queen_automation`
     kind, keyed by the task and when it was last hers afresh, so a new stall
     on the same task is news again.

4. **Her own list is unchanged.** A late draft or review stays hers. Needs you
   shows the operator that it is late; it does not take it from her.

## Alternatives considered

- **Leave a late card hers as well as the operator's.** Rejected: whoever
  pressed first would win, and the board could not say whose move it is. A
  card has one owner, as ADR 0243 already has it for a card she hands on.
- **Hand a late draft or review to the operator too.** Rejected: the spec
  asks that the operator see it, not that it change hands. Routing a draft
  and judging a review stay Queen's work.
- **A stored "late since" per task, set by a pass.** Rejected for drafts and
  reviews: the derived list needs no timer and cannot drift from the task.
  A card's hand-on is stored because it changes who may answer.
- **A Done button that dismisses a late item.** Not built: nothing would make
  it come back if she then left the task another day. Moving the task, or her
  touching it, clears it.

## Consequences

- Command cards no longer wait out of sight: past 30 minutes by day, or
  2 hours at night, the operator has them.
- The operator sees a stalled draft or review within 2 hours by day, and at
  08:00 after a night.
- `operator_waits` takes the time it reads at, and each item may carry
  `queen_late`. The board's waiting-on-you card shows these in their own list.
- No schema change and no tool surface change. The coordinator, the store and
  the board change, so a reload applies it. The rule lives in `swarm-domain`,
  so the worker engine build moves too, though nothing in it changes how
  workers run.

## Not addressed here

- Queen's brief does not yet say a card was handed on for her limit. She
  learns it when the card leaves her list, or from the refusal.
- The other parts of the spec: spare workers (part 3), the daily notices
  (part 4), her authority (part 5) and her auto-mode rule (part 6).

## Evidence

- Domain: `queen_limits` tests for the card by day and at night, a review by
  day, across the night's start and from the night, and no Night Watch hours.
- Store: `queen_limits` tests:
  - a card is handed on at its limit and not a second before, only once, with
    the reason, in Needs you, and refused to Queen;
  - a card filed at night waits 2 hours;
  - a review is listed at its limit, her message clears it, and her limit runs
    again from that message under a new key; moving it clears it;
  - a draft counts from its last change;
  - work behind an unfinished prerequisite or handed back is not listed, and a
    hold lifting starts its limit;
  - at night a review is late an hour after the night ends.
- Board: `OperatorWaitCard` tests for the late list with no Done, and for a
  page with only late work.
- Seen in a browser on the harness surface `typed-waits` at 1280, 768 and 390
  wide, with no sideways scroll.
- Ablations, each restored afterwards:
  - with no card ever handed on, both card tests fail;
  - with no draft or review ever late, the four draft and review tests fail.
