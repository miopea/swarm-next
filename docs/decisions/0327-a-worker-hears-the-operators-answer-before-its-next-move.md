# 0327 — A worker hears the operator's answer before its next move

- Status: Accepted
- Date: 2026-12-19
- Asked for by: a worker's report that an answer the operator typed reached
  nobody. Queen confirmed it as broken and routed it to be built.
- Amends: ADR 0196 (a wait on the operator can be answered in their own words),
  Decision 4, the worker is told what was said; and ADR 0221 (three unanswered
  Rechecks come to the operator), in how the worker hears the answer.

## Context

When the operator answers what a task waits on them for, the task goes back to
its worker, and the brief it comes back with quotes the answer. The brief is
the only thing that puts the answer in front of the worker.

A brief waits until the worker's terminal rests. A worker's own move of a task
counts that task's waiting brief as delivered, because a worker that moves a
task knows about it. It does not follow that the worker knows what the brief
said.

Both happened on 2026-12-19:

| Time after the answer | What happened |
| --- | --- |
| 0 s | The operator told the worker to do a step itself. The task came back and started, and its brief waited: the worker was in the middle of a turn. |
| 47 s | The worker, not told, filed a card about the plan the operator had just dropped. That blocked the task and counted the brief as delivered. |
| 91 s | Queen granted the card. The brief was queued again, and held because something had just been typed. |
| 116 s | The worker handed the task off for review, writing that someone else would do the step. The brief counted as delivered again. |

The answer was never typed. Queen approved a command for a plan that no longer
held, and the record said the opposite of the operator's last word.

On that Hive the operator had answered 145 waits: 122 in their own words, and 23
through a card on the same task. In 35 of them the worker first moved the task
within two minutes. One loss is proven. The others were not checked.

A second gap is of the same kind. After three unanswered Rechecks the operator
may answer for the party that never did (ADR 0221). No brief ever quoted that
answer: it stood only in the task's history. All 10 such items on that Hive were
answered in words.

## Decision

1. **Swarm records which worker was told each answer.** It is kept on the wait,
   in `task_waits.answer_told_to` (schema 279). A brief whose arrival was
   confirmed tells it. An answer for a party that never answered counts the
   same way, and the brief now quotes it, saying whom the operator answered for.
2. **A worker's act on the task is refused once while it has not been told.**
   The acts are moving its task to Active, Blocked or Review, and filing a card
   about it. The refusal says what the task waited on and quotes the whole
   answer, which records it as told. Nothing is moved, filed or linked.
3. **The same act made again goes through.** The worker decides, now knowing
   the answer, whether it still holds.
4. **Setting the task aside is not refused.** It is the one move that keeps
   the brief waiting, so the answer still arrives with it.
5. **A brief quotes the answer only until its worker has been told it.** Before,
   every brief after the answer repeated it until a later wait was cleared.
6. **Only the last answer counts.** Once the operator cleared a later wait with
   Done, an older answer is not told.
7. **Told is per worker.** Whoever takes the task next is owed the answer too.

## Alternatives considered

- **Give the answer back in the reply to the move.** The move would stand. In
  the case above the card would have been filed and granted, and the task would
  sit in Review under a note the worker has to take back, with Queen already
  reading it.
- **Do not count the brief as delivered.** A brief is typed only for Ready and
  Active work, so after a handoff it would wait for a return that may never
  come.
- **Hand the answer over in the middle of the turn (ADR 0305).** The worker
  would hear sooner. But that path carries task messages and not briefs, only
  Claude workers have it, and a worker that makes no more tool calls before its
  move would still miss it. This decision is needed either way.

## Limits

- A worker that neither moves the task nor files a card hears the answer when
  it next rests, as before.
- An answer to a wait on merged work sends the task back to Awaiting release
  with no brief (ADR 0196). Its worker hears it only if it acts on the task.
- An answer the worker met some other way is said once more: in the task's
  history, on its own card, or in a brief whose arrival was never confirmed.
- Answers from before schema 279 count as told, because nothing recorded it,
  except where a brief is still waiting to be typed.
- A question a worker asks in its terminal during night watch can still block
  its task on a card it filed earlier (ADR 0310). The answer is then still owed
  and comes with the next brief or at the next act.

## Verification

- In the store: an answer no brief carried is owed once; a confirmed brief
  tells it and an unconfirmed one does not; no later brief repeats an answer
  its worker was told, by a refusal or by a brief; an answer for a party that
  never answered is told both ways; a later Done leaves nothing to tell; the
  next worker is told as well; earlier answers count as told unless their brief
  still waits.
- Through the tools, for a worker in the middle of a turn: a handoff, a block
  and a card are each refused once with the answer, leaving the task Active and
  no card filed, and go through when made again. Setting the task aside is not
  refused.
- Not yet observed on a Hive. What to read there: answers whose worker moved
  the task afterwards while `answer_told_to` was empty. There should be none.
