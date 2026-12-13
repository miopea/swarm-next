# 0295 — A worker put to sleep stays asleep until it is woken

- Status: Accepted
- Date: 2026-12-13
- Decided by: Swarm Next, on a task filed after reading what happened when
  the operator asked Queen to put two spare workers back to sleep. No
  operator ruling was asked. Queen's sleep and the operator's Stop are
  theirs; this makes them hold.
- Amends:
  - Queen's sleep tool, `swarm_sleep_worker`, which no ADR set out: asked
    while the worker holds Active work, it records a stand-down instead of
    refusing.
  - ADR 0252 (a waiting message or a card's answer wakes a sleeping worker):
    neither wakes a worker Queen or the operator put to sleep.
- Builds on: ADR 0198 (shared work), ADR 0250 (holding a spare worker's
  wakes), ADR 0287 (handed-over work starts when its brief lands).

## Context

The operator asked Queen to wake two spare workers for a repository's shared
work, and to put them back to sleep once its shared Ready work fell under 15
tasks. One went to sleep at once. The other took 18 minutes and five messages
from Queen, for two reasons.

- **Swarm kept handing it shared work.** Queen's sleep was refused while the
  worker held Active work. Each time it rested, Swarm handed it the next
  shared task, and under ADR 0287 the brief set that task Active, which
  refused the sleep again. It was handed five tasks in two minutes and
  blocked each one unstarted. Queen's messages about its last real job waited
  behind each one.
- **Swarm woke it in the second it went to sleep.** When the sleep finally
  went through, a message had been waiting for the worker 10 minutes. ADR
  0252's waker wakes a sleeping worker for that. It holds back only a spare
  worker Swarm's own usage rule holds, and this one was not held, because its
  repository's queue head had waited past its limit. The waker recorded the
  wake in the same second as the stop, and the worker was running again 21
  seconds later, with two more shared tasks handed to it.

Nothing recorded that Queen or the operator wanted the worker asleep. The
session's ended reason said so in words, and no wake read it.

## Decision

1. **A sleep is a record, kept until someone wakes the worker.** Queen's
   sleep tool and the operator's Stop button write it before the session
   ends: who, why, and when. It is the `worker_sleeps` table (schema 270).
   Swarm standing a spare worker down above the usage limit writes none,
   because ADR 0250's rule already decides when that worker may run again.

2. **No wake Swarm makes on its own starts a worker that is asleep.** That
   covers:
   - a message that has waited 10 minutes (ADR 0252), which records no
     revival for it;
   - a card's answer (ADR 0252), which waits for the worker's next run;
   - a wake for its assigned work queued before the sleep (ADR 0250), which
     stays queued and is recorded as held, saying why;
   - a revival recorded in the moment before the sleep. The revival reads the
     sleep under the worker lifecycle lock a stop takes, and clears itself.

3. **Three things wake it, and end the sleep.** Queen's start, the operator's
   Start button, and Queen assigning it Ready work, which already queues a
   wake (ADR 0038). Each is someone choosing to have it run.

4. **Asked while the worker holds Active work, Queen's sleep is a
   stand-down.** The worker is not stopped in the middle of a turn, as
   before. From that moment it is handed no shared work. Swarm ends its
   session on a supervisor pass, before any delivery, once all of these hold:
   - it holds no Active task;
   - nobody is in its terminal;
   - no command card its session filed is waiting, granted for a task it has
     yet to hand in, or running. Ending the session would withdraw a waiting
     card, and "finish this last job, then sleep" usually ends in one;
   - its terminal reads Resting.

   Queen's start calls off a stand-down still waiting.

5. **A worker with autostart on is never asleep this way.** Autostart is the
   operator's standing word that Swarm keeps the worker running, and Swarm
   starts it again by itself. A sleep that also held would stop it again on
   the next pass, and the two would take turns. So no sleep is recorded for
   one. A sleep left from before autostart was turned on counts for nothing.
   Queen's sleep on one that holds Active work is refused as before.

6. **What waits for a sleeping worker is said where Queen looks.** Her worker
   list gives each sleep's `by`, `reason`, `since`, `standing_down` while it
   still runs, and `waiting_messages`. A message she sends to a worker that is
   asleep is answered with who put it to sleep, why, and what wakes it.

## Consequences

- Queen puts a busy worker to sleep with one call and does not watch for the
  moment it is free.
- A worker the operator stopped stays stopped. Before, any message that had
  waited 10 minutes for it started it again.
- A stand-down waits for a card the worker filed. A card nobody answers keeps
  the worker running. Queen's list says it is standing down, and the card is
  on the operator's board.
- Its own Ready work is still briefed to a worker being stood down, because
  that is the work it holds, and a task coming back from a card must reach
  it. A worker with a long queue of its own may take a while to sleep. The
  stand-down pass runs before deliveries, so a worker seen resting with
  nothing open stops before its next brief.

## Not done

- The operator's board does not show a sleep. The worker shows as stopped, as
  before.
- A sleep does not move the worker's Ready work elsewhere. ADR 0273 decides
  whose a queue is from Swarm's own spare holds, and a sleep is not one.

## Evidence

- `a_worker_being_stood_down_is_handed_no_shared_work` (store): the shared
  task goes to the other worker, and to nobody when only the stood-down one
  rests.
- `a_waiting_message_wakes_a_stopped_worker_and_not_one_put_to_sleep`
  (store): the waker names the stopped worker and not the one put to sleep,
  and the sleep counts the message waiting for it.
- `queen_assigning_ready_work_to_a_worker_put_to_sleep_wakes_it` (store): the
  wake is queued and the sleep ends.
- `a_stand_down_comes_due_once_nothing_the_worker_started_is_open` (store):
  it waits for the Active task, then the waiting card, then the granted card,
  and comes due once the task is handed in.
- `a_worker_with_autostart_on_is_not_put_to_sleep` (store).
- `a_worker_put_to_sleep_is_held_until_queen_wakes_it` (API): a revival from
  before the sleep does not start it, the start is refused with the reason,
  its queued wake is held, and ending the sleep frees it.
- `sleeping_a_busy_worker_records_its_stand_down_and_stops_only_a_free_one`
  (API): with Active work the answer is `standing_down` and the session stays
  bound; with none, it is stopped at once.
- Each guard was removed in turn, and the test above that covers it failed.
- **Not proven:** the stand-down pass ending a real session. The tests prove
  which workers are due; no test runs a terminal host for the stop itself,
  which is the same operation as Queen's sleep and the operator's Stop.
