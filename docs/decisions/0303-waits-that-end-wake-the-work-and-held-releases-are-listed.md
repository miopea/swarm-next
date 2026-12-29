# 0303 — Waits that end wake the work, and held releases are listed each morning

- Status: Accepted
- Date: 2026-12-16
- Decided by: Swarm Next, on the operator's report of 2026-12-16: "I don't
  [know] why we keep holding deployments when they are ready. Same with the
  queen not finishing reviews." Measured on one Hive.
- Amended by: ADR 0304. A hand-back leaves Review, so none waits there to be
  woken: the wake for one, and its delivery exception, are deleted.
- Amends:
  - ADR 0166, which refuses a board worker named as a wait;
  - ADR 0248, a hand-back that waits on another task;
  - ADR 0256, the operator's morning notice.
- Amended by: ADR 0346. Releases waiting for the same thing share a line in the
  morning notice.

## Context

Four causes were offered for ready work and finished reviews sitting for
hours. Each was tested against the code and this Hive's store at about 12:00Z
on 2026-12-16.

1. **A wait on a release Swarm could see, named as if it could not.** Three
   built branches were blocked with an outside wait on another repository's
   production release, with a Recheck at 12:00Z. That release was carried by a
   task on the board, held by the same worker. It completed at 06:06Z. Linked
   with `prerequisite_id`, the branches would have come back then, because a
   task wait clears when its tasks complete (ADR 0119). Named only in the
   wait's words, by the release's pull request number, they sat until the
   Recheck. The mechanism existed and was not used.

   In the 7 days before, 266 outside waits were recorded, and 12 of them
   named that one release. Only 1 named a task still open on the board by its
   full id as the party it waited on. 7 more named one in their Needs line,
   and some of those cite the task rather than wait on it.

   The 40 of 45 Recheck waits with no `blocked_until` are by design: a Recheck
   is stored as the wait's `resume_at`, and `blocked_until` is set for date
   waits only.
2. **Reviews that sat 4 to 14 hours did not wait on Queen's reading order.**
   Queen read each of the six within minutes of its handoff:
   - three were kept in Review while their pull requests waited for another
     repository's release batches, which is cause 4;
   - two waited on unfinished prerequisites, one of them behind cause 1's
     branches;
   - one had been handed back waiting on a task (ADR 0248). That task
     completed at 09:31Z and the hand-back was its worker's again. The
     worker, with nothing else to do, heard nothing until Queen asked at
     11:33Z.

   Queen's review focus is a rotation that reaches every candidate within a
   third as many runs as there are candidates, and none of the six was behind
   it.
3. **Holds outlived their reasons, unseen.**
   - Of 11 open `release_holds` rows, 10 sat on completed or abandoned tasks,
     as did all 3 open `release_dates`. Every reader of these rows needs the
     held task in Awaiting release, and Completed and Abandoned are final, so
     they hold nothing. They are kept 30 days for the release-wait measure.
   - The hold that mattered held a release until a date, citing an operator
     budget ruling the operator had since changed. It was lifted by hand at
     11:49Z, once someone looked. Nothing listed holds and their reasons
     where the operator looks each day.
4. **Deploy windows.** The 14:00Z and 22:00Z swap windows are the operator's
   own ruling until 22 December. Merges held so a swap's contents do not
   change, and a batch held behind a safety card, are deliberate. This one is
   not a defect.

## Decision

1. **A wait on board work is refused with the link that works.** An outside
   wait whose party names an open task on this board by its full id is
   refused. Open means neither completed, abandoned nor removed. The refusal
   names the task and its title. It says to link it with `prerequisite_id`
   and a "Needs from it:" line, with no Waiting on or Recheck lines. Two
   names are citations and pass: a task already finished, and the task being
   blocked. Only a whole id counts, because a short one names decisions too.
   The wait format now says that a release, merge or deploy carried by a task
   on the board is linked the same way, the worker's own task included.

   This refusal would not have caught cause 1, which named no task id. What
   reaches that case is the format's line, which every refusal repeats. The
   refusal catches the one form Swarm can read, and points it at the link.
2. **A hand-back hears its wait end.** When the last task a returned review
   waits on finishes, and its worker still owes the hand-back, Swarm messages
   that worker once, on the task, as Swarm. The message names the task that
   finished and Queen's request message. It moves nothing: the worker's
   answer still returns the review to Queen. It runs in the coordination
   pass, after cleared waits come back.

   The message stays deliverable while the hand-back it is about is owed.
   Swarm's other messages to workers are release reminders, which are
   cancelled once their task leaves Awaiting release (ADR 0180). That rule
   at first took this message for one, and cancelled the first one sent four
   seconds after it was written. A Swarm message on a Review task now
   survives while that task's hand-back, returned before the message was
   written, is unanswered. Once the hand-back is answered or the task leaves
   Review, it is cancelled, and the reason says so.
3. **The morning lists held releases.** The operator's morning notice
   (ADR 0256) gains a fourth list: every hold standing on work in Awaiting
   release, whether on a task, a date or a card. It is ordered oldest first,
   and each line gives what the hold waits for, how long it has held, and the
   reason given. Holds on shipped work are neither listed nor changed.

## Alternatives considered

- **Link the task named in the wait's words automatically.** A wait's words
  also cite tasks it does not wait on: some Needs lines name an open task as
  the source of a reading, and others name a completed one. ADR 0248 turned
  down guessed links for the same reason. The refusal asks the one who knows.
  It reads only the party, so a citation in the Needs line is never refused.
- **Order reviews oldest first.** None of the six waited on order, and the
  rotation already guarantees each candidate a turn, so reordering would not
  have moved any of them. It is not done. A time limit on reviews is the
  operator's to rule.
- **End the hold rows of shipped work.** They hold nothing, the release-wait
  measure reads them, and ending them would rewrite its history. Listing only
  the holds that stand keeps them out of what people read.

## Consequences

- A worker that names a board task as an outside wait retries once, with the
  link.
- A review handed back behind other work reaches its worker when that work
  finishes, rather than at Queen's next ask.
- The morning notice can be posted for held releases alone.

## Not addressed here

- A release named only in words or by its pull request number, as in
  cause 1. Nothing maps it to a task, so the format asks for the task
  instead.
- A hold's reason is not re-read when the ruling it cites changes. The
  morning list puts it in front of the operator each day instead.

## Evidence

- `a_wait_naming_an_open_task_on_the_board_is_refused_for_the_link`
  (application) replays cause 1:
  - an outside wait naming the release task is refused, with its id and
    title;
  - linking that task instead blocks on a task wait;
  - completing it brings the work back;
  - once that task is complete, naming it, or the blocked task itself, passes.
- `a_hand_back_is_told_once_when_the_last_task_it_waits_on_finishes` (store):
  - nothing is sent while either of two tasks is open;
  - one message is sent when the second finishes, naming it and the request;
  - the message is claimed for the worker's terminal, not cancelled;
  - nothing is sent on the next pass, and the review stays in Review.
- `the_word_that_a_wait_ended_is_dropped_once_its_hand_back_moves_on`
  (store): once the worker takes the review back up, the queued message is
  cancelled with the hand-back's reason, not the release reminder's.
- On this Hive, the first message was written at 12:57:05Z on 2026-12-16 and
  cancelled at 12:57:09Z as "its task left Awaiting release before the
  reminder arrived". It was the only one of 71 Swarm messages to workers
  that week cancelled for that reason. With the old rule restored, the first
  test above fails at the claim.
- `each_morning_lists_every_release_held_with_its_reason` (store):
  - a date hold and a task hold are listed oldest first, with age and reason;
  - a hold on shipped work is not listed, and neither is one made after the
    morning.
- Ablations, each failing its test, all restored afterwards:
  - the board-task lookup given no text;
  - the wake's "still held" condition always true;
  - the morning list emptied.
- Replay on a copy of this Hive's store. As it stood, the wake told nobody.
  Wound back to 09:32Z, it told exactly one worker: the idle one from
  cause 2, naming the finished task and Queen's request.
