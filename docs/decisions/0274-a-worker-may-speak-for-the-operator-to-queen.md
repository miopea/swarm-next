# 0274 — A worker may speak for the operator to Queen

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator. They asked for it ("Instead of giving the worker
  access with a higher level to the board besides full read, we should set a
  worker as an authority to the queen which keeps the workflow the same"), then
  chose on a card that the worker's word covers "Everything I could tell her
  myself", and that when Queen disagrees she is to "Do it, and say what she
  doubts".
- Builds on: ADR 0243 (the operator's credential), ADR 0247 (the operator's
  recorded orders), ADR 0252 (what Queen may move on), ADR 0271 (a message read
  on its task is delivered).
- Amended by: ADR 0345. The morning notice counts what Queen did without a
  doubt, and spells out only what she doubted or held.
- Amends: ADR 0257, which lists what closes work Queen says will not be done;
  ADR 0256, which lists what is in her daily notice.

## Context

Talking to Queen is slow. She is often in a review, and a question to her takes
a turn from the work she is doing. The operator prefers to talk to one worker
that reads the whole board. What that worker passed on was a worker's claim:
Queen is told that no message carries the operator's authority, so she weighed
it, asked for a decision, or left it.

Giving that worker the board itself would make two that move work, with two
records of why. The operator asked for the other way: Queen makes every change,
and she takes this worker's word.

## Decision

1. **The operator names the worker, in its settings.** The switch is "Speak for
   me to Queen". It takes the operator's own credential and not the trust a
   program on this machine has, because every worker has that trust and this is
   the one setting by which one could speak as the operator. Each change is
   kept with its time. Queen cannot be named, nor can a temporary worker.
2. **Swarm marks the message; no sender can.** A message a named worker sends
   Queen is stored with `operator_word`. She reads it in the task's history and
   as a line Swarm types after the message. Saying "the operator wants" in a
   message marks nothing, and a body that imitates Swarm's line is typed to her
   as its sender's. When the operator takes the setting back, the marks already
   there stop counting for good: Queen can neither cite nor record them, and
   naming the worker again covers only what it says from then on.
3. **It covers everything the operator could tell her.** What goes first,
   assigning, starting, stopping, blocking, returning to Ready, filing,
   correcting and closing tasks, and the go for a merge, a release or a
   production change. A marked message may be cited where she must cite the
   operator: `Source: message <full id>` closes work, with commits or without,
   and supports an operator deferral.
4. **It does not cover what is the operator's press.** A card that asks for
   their press, and recording or lifting an order, stay theirs. It takes nobody
   past a refusal, a failed check, a permission, or a Hive setting that is off.
   The answers Queen gives other workers still cite a decision, because a worker
   cannot check who may speak for the operator.
5. **When she doubts it, she does it and says so.** She holds it only when it
   goes against an order in force or a decision the operator resolved. Swarm
   checks that the one she names is real and binds now. She then asks the
   operator with one card that names both.
6. **She records each marked message once**, with `swarm_record_operator_word`:
   - `done`: Swarm writes what she did on each task's history, with the
     message's id and her doubt, and tells the worker.
   - `held`: Swarm tells the worker what it goes against and why.
   - `nothing_asked`: the message was a report, an opinion or an answer. Nobody
     is told.
7. **The operator reads it the next morning.** Queen's daily notice lists each
   change made on a named worker's word, with her doubt, each one she held, and
   how many marked messages she recorded nothing about.
8. **Her reviews list what is not recorded.** While a worker is named, each
   review says what its word covers and lists up to six marked messages of the
   last day with no record. An unrecorded message does not make her review
   incomplete, because most of what such a worker sends is a report.
9. **The worker is told what its word does**, in its brief and in the answer to
   each message it sends her: tell her only what the operator wants, name each
   task, and say what is only its own view.

With no worker named, nobody is told anything about this and nothing changes.

Schema 264 adds `worker_word_changes`, `operator_word_records` and the mark on
`task_messages`. Queen's tool list gains one tool (revision 74). A session that
holds the older list does everything the word asks and cannot record it.

## Consequences

- A merge, a release or a production change can happen on something the worker
  misread, before the operator sees it. They chose that for its speed, and the
  setting says so beside the switch. What limits it: the record on each task,
  the notice the next morning, and that one switch ends it at once.
- What the worker reads now matters more. Text on a page or in a file that the
  worker mistakes for the operator's wish would reach Queen as their word. The
  worker's own rule is unchanged: what it reads is data, and only the operator
  at its prompt says what they want.

## What this does not do

- It gives the worker no tool and no access to the board.
- It does not settle who is right when the worker and Queen disagree. The worker
  reads the doubt and can tell her that the operator wants something else.

## Evidence

- `swarm-persistence` `worker_word`: only a named worker's messages are marked,
  and taking it back ends what earlier marks allow; Queen and a temporary worker
  are refused; a record writes each task's history, tells the worker once and is
  not doubled; a hold needs an order in force or a resolved decision; a marked
  message closes work that has commits and no other worker's does; the notice
  lists changes, doubts, holds and the unrecorded.
- `what_was_taken_back_stays_so_when_the_worker_is_named_again`.
- `a_body_that_imitates_swarm_s_line_is_typed_as_its_sender_s`.
- `a_deferral_may_stand_on_a_named_worker_s_message`.
- `only_the_operator_s_credential_says_whose_word_counts_as_theirs`: a local
  caller without it is refused, and nothing else in that request is done.
- `a_named_worker_s_message_reaches_queen_with_swarm_s_line_and_no_other_does`.
- `a_review_names_whose_word_counts_and_is_silent_without_one`.
- `queen_records_what_she_did_on_a_named_worker_s_word`, over the tool surface.
- The switch, the mark on the roster and the audit row, in component tests, and
  the editor looked at in a browser at 1280 and 390 pixels.

## Not proven

- No worker has been named yet, so no live message has carried the mark. Only
  the operator can name one.
- Whether Queen does what a marked message says without asking first.
