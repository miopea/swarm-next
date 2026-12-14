# 0284 — A question to a busy worker, and a check that still stands

- Status: Accepted
- Date: 2026-12-12
- Decided by: the builder, on a task Queen filed from what she saw in her own
  runs. She said she had read no code and did not know the cause.
- Amends:
  - ADR 0241: what woke her is what she covers, except a row on a review whose
    worker owes her an answer;
  - ADR 0105: a carried recovery check is now shown to her as standing.
- Relates to: ADR 0269, which hands a Review's next move to its worker while it
  owes Queen an answer.

## Context

Queen saw two things in the same half hour.

1. She asked the worker on a finished task a question that needs an answer.
   The board then showed the next move as the worker's. The worker was busy, so
   the question waited to be typed to it. Every run she finished in the next 21
   minutes ended incomplete and named that task, and nothing she could do moved
   it.
2. One worker's checked wait, "the live pages keep their old text until about
   20:20Z", had to be recorded again in every run, or so she believed.

What the code and the store showed:

1. Her run must cover what woke her (ADR 0241). One of those is a row Swarm
   raises when finished work has its evidence and was never closed. Its sibling
   row, for finished work without evidence, leaves out a review its worker owes
   her an answer on. This one did not, so it kept the task on her list after her
   question made it the worker's. On 2026-12-12, 28 of her runs finished
   incomplete over such a task, and in 11 of them it was the only thing left.
   The rule that a question hands the next move to the worker arrived that day
   (ADR 0269), and so did these finishes.
2. Her check did carry. Her finish counts a saved check while the task and the
   worker's screen are unchanged (ADR 0105), and it covered those runs. Nothing
   she read said so. In the week to 2026-12-12, 330 of her 589 saved checks
   repeated one that still covered its row, a median 83 seconds after it.

## Decision

1. The row "finished work has approved evidence and was never closed" does not
   count while its worker owes Queen an answer on the review, the same hold its
   sibling row has. Once the worker answers, it counts again: closing the work
   is hers.
2. Each worker recovery row Queen reads says `your_check_stands` while her own
   saved check covers it: when she made it, what kind it was, and its reason.
   Her short row says "your check of 20:13Z still covers it, so record
   nothing". The same saved receipt and the same test as her finish decide it,
   so the two cannot disagree about the same observation. Her procedures say a
   row that shows it needs nothing from her.

## Consequences

- A question to a busy worker no longer leaves her runs incomplete while it
  waits. If the worker never answers, the stalled-work alarm already follows
  that worker (ADR 0269).
- She should stop recording checks that already stand. Each one writes a line
  in the task's history and spends a call.
- Nothing about what covers a row changes. A check that no longer holds on what
  is observed now, such as a working verdict on a terminal now resting, is not
  shown as standing.
- Not proven here: whether she reads the field and stops. That is what the
  Check on this change measures.

## Evidence

- `evidenced_work_waits_on_the_answer_its_worker_owes`: the task is on her list,
  leaves it with her question, and is back once the worker answers. With the new
  hold taken out, it fails at "her question hands the next move to the worker".
- `a_standing_check_says_so_until_the_row_moves` and
  `a_saved_check_that_no_longer_holds_is_not_standing`, in the store.
- `a_recovery_row_carries_her_standing_check_only_when_there_is_one` and
  `a_recovery_row_her_check_covers_says_record_nothing`, on what she reads.
- `recovery_tool_round_trip_replays_checked_wait_without_completing_work` now
  reads her attention after the record and finds the check standing on the row.

## Extended to her holds on queue rows (2026-12-13)

The same gap, one list over. A queue row in her attention list said "Yours to
move" and nothing of a hold she had recorded. On 2026-12-12 she held an
Awaiting release task at 19:39Z. At 20:39Z its row still read "Yours to move
(awaiting_release)" and named no hold. No review focus listed it, and no
finish had named it uncovered: her finish counted the hold throughout. She
checked the wait again and recorded the same hold on an unchanged revision.

From 08:11Z that day to 01:05Z the next, 3 of her 27 accepted holds were
recorded again on an unchanged revision.

- One was this case.
- Two came at 12:16Z, right after her brief gained the rule that a hold on
  work waiting for a worker stopped at a prompt names that prompt. That is one
  rewrite for a new rule, not a repeat.

3. A queue row carries `your_hold_stands` while her own hold covers its task:
   what kind it is, and when she recorded it. Her short row says "Yours
   (awaiting_release), held: your hold of 19:39Z still covers it, so record
   nothing". The same saved receipt and the same test as her finish decide
   it: the store reads both from one function. Her procedures say a queue row
   that shows it needs nothing from her.

### Evidence

- `a_hold_stands_exactly_while_her_finish_counts_it`, in the store: nothing
  stands before the hold, the hold stands while her finish counts it, and
  neither does once the evidence changes.
- `a_queue_row_says_her_hold_stands_until_its_evidence_changes`, through the
  attention tool, full and compact.
- `a_queue_row_her_hold_covers_says_record_nothing`, on the short row.

## Extended to the cards her holds name (2026-12-14)

A hold can wait for a card that is not its task's. On 2026-12-13 she held a
merged task on "the operator's pending card", which belonged to another task.
The operator answered it at 15:08Z. The task's evidence revision reads its
own cards, its activity and its messages, so nothing it read had changed. The
hold went on covering a wait that had ended, and nothing asked her about it.
At 17:05Z she rewrote it to say what the answer was, on the same revision.

From the development deployment at 01:39Z that day to 01:41Z the next, 1 of
her 22 second or later accepted holds was recorded on the revision her
previous hold on that task returned. This was that one.

4. The revision also reads where each card of another task stands, when the
   task's latest hold names that card by its full id: its state, its answer,
   and when it was answered, withdrawn or superseded. A card she names is
   answered, the hold stops covering, and she is asked again at once. A hold
   that names no other task's card leaves the revision as it was, so at this
   deployment 1 of the 19 current holds on open tasks is asked again.

### Evidence

- `a_hold_naming_another_tasks_card_ends_when_that_card_is_answered`, in the
  store: the hold stands, an answer to a card it does not name leaves it
  standing, and the answer to the card it names ends it. Without the new read
  it fails at that last step.
- `full_ids_are_read_whole_and_nothing_shorter`: a short id, an uppercase id
  and a longer run of hex are not read as a card.
