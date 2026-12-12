# 0281 — A card comes only when its answer is not known

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, on one card with two questions about the two cards
  Swarm files by itself:
  - merged work nobody released: they chose "Queen handles it; card after a
    day". She gives the go or records what holds it, and they get a card only
    when she has done neither for a day;
  - work left parked by an answer: they chose "Return it to the queue, tell me".
    The morning notice says so, and Swarm still asks when the answer itself
    said to wait.
- Amends:
  - ADR 0205, when the card for merged work comes, and what takes it down;
  - ADR 0280, whose question about held work this answers;
  - ADR 0119, what becomes of a block whose card is answered;
  - ADR 0256, what the morning notice lists.

## Context

Swarm files two cards that no worker asked for. Both always got one answer.

- **Merged work waiting for release.** 53 cards in seven days, all answered
  "Release it". They came an hour past the threshold of ADR 0180, which is less
  than Queen often needs to reach the work.
- **Work left parked by an answer.** 79 cards, all answered "Release them to the
  queue". None of the 79 answers behind them said to wait.

The second card also asked about work that needed no answer. In 21 days, 132
answers ended a block that waited for the card itself. 119 of those tasks came
back by themselves (ADR 0119). The other 13 got a card only because the check
ran before the pass that returns them. Three more cards asked about work the
operator had just said they would do themselves.

## Decision

### Merged work

1. **Queen has a day.** The card comes when merged work has waited a day past
   ADR 0180's threshold, instead of an hour.
2. **What she recorded holds it off.** Work she says is held raises no card
   while that stands: a task its release waits for (ADR 0280), or an outside
   condition in words (ADR 0251). Words she recorded before the operator's
   latest answer do not count for the wait after it.
3. **Her go starts the day again.** A go counts when it carries its command
   (ADR 0203), because that is the one Swarm stores as a fact. Work still here a
   day later was not released by it, so the operator hears.
4. **The card names everything in its line,** as before. Beside work that
   nothing holds, it says what the held work waits for.
5. **It goes when she records the task its release waits for.** Other work in
   the line that still waits raises its own card. Words do not take a card down:
   on work with a card open they may say only that it waits on the operator.

A production slot swap, a migration and a change to production data still ask
with their own command card.

### Work left parked

6. **An ordinary answer returns the work to the queue.** When an answer leaves a
   blocked task with nothing to end its block, the task goes to Ready with a note
   that quotes the card and the answer. The worker reads the answer, and blocks
   the task again if it still needs what it waited for.
7. **The morning notice lists each one,** with the card that was answered.
8. **Swarm asks only when the answer says to wait.** It reads the button and the
   note for words such as "wait", "hold", "until" and "not yet", and not for
   their opposites, such as "don't wait". One card then covers everything that
   answer stopped, with "Keep them parked and set a revisit date" suggested.
9. **That card is filed in the same transaction as the answer.** The pass that
   returns work cannot reach it first.
10. **"Keep" now keeps.** Each task then waits on Queen for its date. Before, it
    changed nothing, and a block that waited for the card came back anyway.
11. **Nothing is asked about work that still has an end:** a task, another card
    or a date, something the operator said they would do, an outside party with
    its Recheck, or a Check. A block that waited for the card itself comes back
    by itself, as it did. A former draft still goes to Queen (ADR 0152).

## What this gives up

- **Words that hold a release have no end.** Only a recorded task ends by itself.
  Merged work held in words raises no card until it moves or the operator answers
  a card on it. Queen's procedure says to name the task when there is one.
- **A go in plain words is not a fact.** Swarm stores only a go with its command.
  After a go in words the card can still come, a day past the threshold.
- **The wait words are a list.** An answer that says to wait in other words
  returns the work to the queue. Its worker still reads the answer first. Over
  30 days of answers on one Hive, 11 that stopped blocked work said to wait by
  this list, and two of those meant only part of it.
- **That question is new for some work.** A block that waited for the card itself
  used to come back even when the answer said to wait.

## Alternatives not chosen

- **Keep the hour, and leave out only held work.** Of the 17 tasks named in one
  week's cards, one had a recorded hold. Almost every card would still have come.
- **Release merged work with no go.** The operator refused that on 2026-12-06
  (ADR 0205), and their answer here keeps the go.
- **Ask a model whether an answer says to wait.** The words were enough for all
  79 answers, and a wrong reading costs one task started early.

## Consequences

- No schema change.
- The card for merged work comes far less often. Replayed over one week on one
  Hive, the rule gives 6 cards where 53 came. Queen has since begun to record
  holds, which lowers it further.
- Merged work waits on Queen alone for a day longer. A Check compares how long
  merged work waits for release in the seven days after with the seven before.

## Evidence

- `the_card_waits_a_day_past_the_slow_tail` and
  `the_card_waits_a_day_past_holding_others`.
- `a_release_queen_says_is_held_files_no_card_until_that_ends`,
  `a_card_beside_held_work_says_what_that_waits_for`,
  `the_card_goes_when_queen_records_what_the_release_waits_for`,
  `a_reason_in_words_holds_the_card_off_until_the_wait_starts_again` and
  `queens_go_starts_the_day_again`.
- `an_answer_puts_the_work_it_left_parked_back_in_the_queue_without_asking`,
  `work_that_waited_on_the_card_itself_is_left_to_come_back_by_itself` and
  `work_the_operator_took_on_themselves_is_not_put_back_or_asked_about`.
- `answering_a_decision_asks_about_the_work_it_leaves_parked`,
  `keeping_work_parked_does_not_ask_the_same_question_forever` and
  `one_card_settles_everything_an_answer_that_says_to_wait_has_stopped`.
- `each_morning_lists_the_work_an_answer_put_back_in_the_queue`.
- **Not proven:** no live Hive has run either rule yet.
