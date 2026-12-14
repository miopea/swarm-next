# 0296 — A held release can wait for one card's run

- Status: Accepted
- Date: 2026-12-14
- Decided by: Swarm Next, on a task filed after reading what twelve parked
  tasks of one repository waited for. No operator ruling was asked: this
  gives one step of a task the record that ADR 0280 gave the whole task.
- Amends: ADR 0280, what a held release names.
- Builds on: ADR 0289 and ADR 0294 (a card's run, and when Swarm sees it
  over), ADR 0293 (a held release can wait for a date).

## Context

ADR 0280 lets Queen record the task a parked release waits for, and the hold
ends when that task is done. Sometimes a release needs only one step of the
task. A database upgrade was planned as several command cards: one released
a migration before the upgrade, and the upgrade itself came hours later.
Twelve merged tasks of one repository were held on the upgrade task, because
the task was the only thing a hold could name. Each of them needed the
migration release, which was one granted card. The holds would have ended at
the task's last step, hours after the card had run.

Measured on one Hive on 2026-12-14, holds per task waited for:

- one task held 12 parked tasks. It reached 3 at 18:10Z and 12 at 21:15Z;
- three others held 4, 4 and 3, two of them through a whole-release hold;
- every other task held 1 or 2. Each of those was a task shipping after a
  sibling.

Whether a card had run could already be read from the store: a grant's
`consumed_at` is when its command started, and `run_settled_at` is when Swarm
saw the run over (ADR 0294). Nothing records whether the command did what it
was for. The worker that ran it says so in its next note or move on the
card's task.

## Decision

1. **A parked release can wait for one command card.** Queen records it with
   `swarm_hold_release_for_card`, or takes it back. The record is the
   `release_card_holds` table (schema 271). Like a task hold, only Queen or
   the operator sets one, and only on work in Awaiting release. It replaces a
   hold on the card's own task, and the task's history says so.

2. **It ends when the card has run and been read back.** That is all of:
   - the card's grant was spent, so its command started;
   - Swarm saw the run over;
   - the worker that ran it has noted or moved the card's task since the run
     started.

   A note written while the run may still be going reads back nothing. The
   notice to whoever releases the work quotes the first line of that
   read-back, so the releaser reads what the run did rather than trusting
   that it ran.

3. **It also ends when the card can no longer run.** It ends as not arrived
   when the card is withdrawn, answered without its command, or its task is
   abandoned or removed. The notice says what the release needed will not
   come that way, as an abandoned task's does. When the card's task
   completes, the hold ends as arrived, as a hold on that task would. A
   granted card not yet run keeps the hold standing while the session it was
   granted to is open. A grant runs only in that session, and a card has one
   grant, so a grant left unspent when the session ends will never run: the
   hold ends as not arrived, and the notice says the grant lapsed with its
   session. A run that started before the session ended still waits to be
   read back.

4. **Refused:** a card that asks no command, since no run of it can end the
   wait; a card that has already run and been read back, or can no longer
   run; and the parked task's own card, whose release would wait for itself.

5. **It holds a release as a task hold does.** Nobody is asked why the work
   has not shipped, the card's task is ranked by what it holds up, and the
   operator's release card names the card and how far its run has got. It is
   not a loop edge between tasks: a card runs while its task is open, so
   waiting for one closes no loop through the task.

6. **At three parked tasks of one repository waiting for one thing, Queen's
   board listing says so.** Page 0 carries `held_releases`: the repository,
   the task or card waited for, how many parked tasks wait, and when the
   oldest of their holds was recorded and how many hours ago. One or two is
   a task shipping after a sibling, which is what a hold is for. Each of the
   four holds that reached three was a repository's releases queuing behind
   one piece of work, and the largest reached three three hours before it
   reached twelve.

## Consequences

- When a release needs one step of a task, it ships once that step is done
  and read back, not at the task's last step.
- A read-back can be wrong. Swarm quotes it and does not judge it, and
  Queen's go still releases the work.
- A worker that runs a card and writes nothing on its task leaves the hold
  standing. Its next note or move ends it.

## Not done

- A hold on a step that is not a command card, such as a task's Review. No
  case of one was found.
- The board lane and the operator's view do not show crowded holds. Queen
  weighs them; the operator sees the held tasks as before.

## Evidence

- `a_hold_on_a_card_ends_when_its_run_is_read_back_not_when_its_task_completes`
  (store): the hold replaces the one on the card's task, ranks the task, and
  stands while the card waits, while its run may be going and after the run
  until it is read back. It ends at the read-back with the task still
  Active, and the notice quotes it once.
- `a_card_still_running_holds_the_release_whatever_its_worker_writes`
  (store).
- `a_card_withdrawn_unrun_ends_the_hold_and_sends_the_releaser_to_queen`
  (store).
- `a_grant_left_unrun_when_its_session_ends_ends_the_hold_and_says_why` and
  `a_run_started_before_its_session_ended_still_holds_until_read_back`
  (store): a lapsed grant ends the hold and is refused for a new one; a run
  that started is settled when its session ends and still waits for its
  read-back.
- `only_a_command_card_that_can_still_run_holds_parked_work` (store): a
  worker, open work, the parked task's own card and a withdrawn card are
  refused.
- `three_parked_tasks_waiting_for_one_thing_are_shown_with_the_oldest_hold`
  (store), and `queen_holds_a_parked_release_on_one_cards_run` (API): the
  tool adds, repeats without change and removes, and Queen's listing shows
  the hold at three and not at two.
- Five rules were removed in turn: the seen-over check, the read-back, the
  card hold counting as a hold, the lapsed grant, and a started run counting
  as not lapsed. Each time, the test above that covers it failed.
- **Not proven:** a real card's run ending a hold on this Hive. The tests
  build the grant rows the permission hook and the run watcher write.
