# 0308 — A worker resting with work is nudged after five minutes

- Status: Accepted
- Date: 2026-12-17
- Amended: 2026-12-17, the nudge is delivered; and a card holds only the work
  it is about. 2026-12-19, the five minutes are counted with the work (all
  below).
- Decided by: the operator, 2026-12-17 (UTC). They reported that they had just
  told three workers holding Awaiting release work or tasks to get back to
  work, because the workers were sitting idle. Asked what Swarm should do when
  a worker rests while it holds work, they asked whether 10 minutes was too
  long. They then chose "5 minutes (Recommended)", whose description read:
  "Would have caught all three tonight (idle about 7, 8 and 18 minutes) before
  you did. Skips a worker with a message, a card it filed, or a running
  command on its way."

## Context

A resting worker never wakes by itself. Swarm wakes it for something new: a
brief, a message, a card's answer. Nothing woke a worker that rested while it
still held work:

- **An Active task reads as busy.** Nothing is handed to its worker, and the
  stalled-work alarm (ADR 0254) goes to Queen, after 30 minutes. It goes once
  per state of the task, so a worker that rests again later on the same Active
  task raises nothing.
- **Merged work waiting for its release** reaches Queen after four hours when
  its releaser has nothing Active (ADR 0300). Until then nobody is told.

The three workers that night, read from this Hive's database read-only:

- **One kept a task Active from 00:32Z** and rested. It had written that the
  task stays Active because its remaining steps needed a release, two
  follow-up bumps, a card and the operator's sign-in. Its alarm had already
  gone to Queen once, at 23:34Z, for the same Active state, so nothing more
  could. It sat about 18 minutes.
- **One held nineteen tasks in Awaiting release and nothing Active.** Queen
  answered it at 00:42:42Z with the conditions for its next step. Nothing
  recorded that wait, and nothing reached it again. It sat about 8 minutes.
- **One was Active on a sweep since 00:06Z** and rested from about 00:42Z.

## Decision

1. **A running worker is nudged once its terminal has rested five minutes
   while it holds work, with nothing on its way to it.**
   - Rested means the latest look at its screen found a resting prompt, with
     nothing it started still running and no permission dialog. It also means
     the terminal has drawn nothing for five minutes, read from the terminal
     host's last output time.
   - Holds work means it has an Active task. With nothing Active, it means
     Awaiting release work it releases that nothing recorded holds. The
     releaser is read as ADR 0300 reads it: the worker Queen named, else the
     assignee, with a spare worker's main worker in its place. A recorded hold
     is a card waiting on the operator, a release card for its workspace, a
     wait Queen named for work, a card's run or a date, Queen's own hold, or
     production already carrying it.
2. **The nudge is one message from Swarm on the task it names.**
   - It authorises nothing.
   - For an Active task, it says: go on with the work. If the work cannot go
     on, move it to Blocked and name what it waits on, so the wait reaches
     whoever must move and the worker can be handed other work. Finished work
     whose pull request waits for Queen's GO goes to Review.
   - For Awaiting release, it is the release reminder's choice (ADR 0180):
     release it if Queen's go covers it. If not, tell Queen on the task what
     it waits on.
3. **Nothing on its way means nothing in flight.** A worker is left alone
   while any of these holds:
   - a message, brief or card answer to it is being typed, or its typing is
     uncertain;
   - a card it filed is pending on its Active task, or on no task (amended
     below; a card on a stay of merged work holds that stay);
   - somebody is in its terminal;
   - it stands at a permission prompt;
   - it is being stood down.

   A queued message or brief is not on its way: one to a worker with an Active
   task waits behind that task (ADR 0305). That night, two of the three workers
   had one queued for over an hour. Read literally, the operator's "a message
   on its way" would have skipped them both. What runs in the background is
   read from the screen, not from the command card's record: two of one
   worker's card runs that night were never marked over.
4. **Once until the work moves.** The work moves when a task the worker holds
   changes state, or when Queen, the operator or a card's answer reaches it.
   - The worker's own messages do not count. A worker that answers the nudge
     by telling Queen what it waits on is not told again until she answers.
   - Swarm's own messages do not count, or each nudge would arm the next.
   - A nudge sent in the same second as a move counts as answering it. Two
     nudges for one move would be worse than none.
5. **Queen is left out.** Her own automation reads her queue.

## Consequences

- A worker idle on held work is told within about five minutes, not when the
  operator notices.
- A worker resting on a real wait is told once. Its answer is to Block the task
  with the wait named, which then reaches whoever must move. Awaiting release
  cannot be Blocked, so there the answer is a message to Queen, who records
  the hold.
- A worker that resumes after a nudge, works without touching the board and
  rests again is not told again until its work moves. The stalled-work alarm
  to Queen still follows it.
- Each nudge costs the worker one turn. It comes at most once for each move of
  its work.
- The nudge needs no worker engine update: it runs in the app.

## Not done

- **The stalled-work alarm's once-per-state rule is unchanged.** It is Queen's
  signal and has its own limits. The nudge reaches the worker first.
- **Ready work assigned to a resting worker is not nudged.** Dispatch hands it
  out, and its own alarm covers a brief that never started it.

## Evidence

- Store tests, in `resting_nudges`:
  - `a_worker_resting_with_an_active_task_is_nudged_once_until_its_work_moves`:
    - nudged once;
    - its own message to Queen, queued or delivered, arms no second nudge;
    - Queen's answer reaching it does.
  - `a_worker_with_something_in_flight_to_it_is_not_nudged_but_a_queued_one_is`:
    queued, it is nudged; dispatching or uncertain, it is not; delivered, it is
    again.
  - `a_card_it_filed_someone_in_its_terminal_and_queen_are_left_alone`.
  - `merged_work_it_releases_is_held_work_only_while_nothing_holds_it_and_nothing_is_active`:
    - a card waiting on the operator holds its stay, even one filed by another
      worker;
    - the message names the count and the longest wait;
    - an Active task replaces it.
  - `a_worker_holding_nothing_or_not_running_is_not_read`: Ready work, and an
    ended session.
- API tests, in `resting_nudge`: rest needs five quiet minutes on a resting
  screen. A working or unknown screen, a running shell or an open dialog is not
  rest.
- Ablation: with the in-flight check on messages removed, the in-flight test
  failed; restored, it passed.

## Amendment, 2026-12-17: the nudge is delivered

The first live nudge, about a worker's Active task at 02:32:30Z, was cancelled
in the second it was sent: "its task left Awaiting release before the
reminder arrived". The delivery pass cancelled every queued message from Swarm
whose task was not in Awaiting release. That rule was written when the release
reminder (ADR 0180) was Swarm's only message to a worker.

A nudge is now told apart from the reminder by its record in
`resting_nudges`:

- A nudge about an Active task stays queued while the task is Active.
- Once its task has moved on, it is cancelled with "the work it nudged about
  moved before it arrived".
- The reminder's rule is unchanged.

Evidence:

- `a_nudge_about_active_work_survives_delivery_until_the_work_moves`:
  through the delivery pass, a nudge on an Active task is not cancelled. A
  nudge whose task went to Blocked first is cancelled, with that reason.
- Ablation: with the old rule put back, that test failed; restored, it passed.
- The store's message (87), release_wait (34) and reminder (4) tests passed.

## Amendment, 2026-12-17: a card holds only the work it is about

Decided by Swarm's own worker, on a task Queen routed to it. The skip list
in the option the operator chose was written by this worker. It read "a card
it filed" and meant a worker waiting on a card's answer. This amendment keeps
that meaning and drops the cards the work does not wait on.

What was seen, from this Hive's database, read-only:

- A worker's Active task came back to it at 10:30:24Z when Queen granted its
  release card. The grant and the brief reached it by 10:33:33Z.
- It rested from 10:33:37Z. At 10:49:52Z it was still resting, with the grant
  unused. Nothing else was on its way to it: no message, brief or answer
  being typed, no prompt, nobody in its terminal.
- No nudge went. It had filed two cards hours earlier, at 06:29Z and 07:12Z,
  on two other tasks, neither of them Active. Both waited on the operator. "A card it filed is pending" held it for as long as either
  stayed open.

What holds now:

- **A pending card it filed on its Active task holds the worker**, as before.
  The work waits on that answer.
- **A pending card it filed on no task holds the worker.** It may be about
  anything, this work included. Eighteen of 2,772 cards filed since
  2026-12-01 named no task.
- **A pending card it filed on merged work it releases holds that stay**, and
  the nudge names the rest. Before, it held them all. A card waiting on the
  operator already held its stay (Decision 1). A command card waiting for
  Queen's grant did not, so this keeps it held.
- **A card on its other work holds nothing.** Its answer still wakes the
  worker when it comes, and that counts as the work moving (Decision 4).

A card belongs to a task by its own task or a link, the same membership the
board reads.

Evidence:

- `a_card_it_filed_holds_only_the_work_it_is_about`:
  - a card on another task leaves the worker nudged about its Active task;
  - a card on no task holds it;
  - a command card for Queen on one of two stays holds that stay alone.
- `a_card_it_filed_someone_in_its_terminal_and_queen_are_left_alone` still
  passes: a card on its Active task holds the worker.
- Three ablations each fail the new test at its own assertion:
  - the old rule put back;
  - the card on no task no longer counted;
  - the stay's own-card clause removed.

## Amendment, 2026-12-19: the five minutes are counted with the work

Decided by Swarm's own worker, on a task Queen routed to it.

Decision 1 counted the five minutes from the terminal's last output alone. A
worker rests properly while its task is Blocked. When that task came back and
Swarm started it (ADR 0298), the worker had already rested long enough, so it
was nudged at once. The line said nothing was on its way to it, seconds before
its brief or its card's answer was typed.

Measured on this Hive from the first delivered nudge, 2026-12-17 02:32Z, to
2026-12-19 14:55Z: 34 nudges were about Active work. 9 of them were filed 0 to 2
seconds after Swarm started the task. None was filed between then and five
minutes.

What holds now:

- **The five minutes count from the later of two moments:** the terminal's last
  output, and the last time the work moved, as Decision 4 reads it. The same
  figure is what the nudge tells the worker.
- **A queued delivery still does not hold the nudge,** a card's answer
  included. An answer is typed within seconds of the task starting, so five
  minutes cover it. One still queued after that is held up, and the worker
  should hear something.

Evidence:

- `rest_before_the_work_moved_does_not_count`, in `resting_nudge`: a worker at
  rest for 11 minutes whose task starts now is not nudged, and is once five
  minutes pass.
- The other rest tests pass unchanged, with work that moved long before.

## Not proven

- Whether the nudge gets workers moving again in practice is unproven until
  a nudge is seen delivered and acted on.
