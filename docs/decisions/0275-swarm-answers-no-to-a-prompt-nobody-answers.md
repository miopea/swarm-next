# 0275 — Swarm answers no to a prompt nobody answers

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, on 2026-12-12, on a card about the permission
  prompts that stop a worker. How long to wait: "30 minutes, any time". Which
  prompts: "Every permission prompt". The card said that Swarm never answers
  yes, that a question is never answered for them, and that each no is written
  on the task and listed in the daily notice.
- Builds on: ADR 0206 (a worker stopped at a permission prompt is in Needs you),
  ADR 0236 and ADR 0237 (which tool, and whose prompt), ADR 0272 (Queen reads
  that a worker is stopped).
- Amends: ADR 0129, whose mod now also answers no to such a prompt; ADR 0206,
  which says that Swarm answers no dialog; ADR 0256, whose
  waiting notice now lists these too; ADR 0272, where a review now says when a
  prompt ends by itself.
- Amended by: ADR 0276. A prompt of a kind the operator switched on in Settings
  is answered yes as it opens, and never waits.

## Context

A worker that reaches a permission prompt does nothing until somebody answers
it in its terminal. It takes no task, reads no message and holds up what waits
behind it. At night nobody answers.

Measured on one Hive, 2026-12-08 to 2026-12-12, questions to the operator left
out: 75 prompts, 28 hours of workers standing still. 59 of them, and 27.4 of
the hours, were about reading or listing artifacts. Nine lasted longer than 30
minutes. The two longest were 7.2 and 5.6 hours.

A worker can often go on without the page or command it asked for. When it cannot,
it can take its next task while it waits for an answer on the board.

## Decision

1. **After 30 minutes Swarm answers no, and only ever no.** At any hour, for
   every worker that runs Claude, Queen included, and for the prompts of their
   subagents.
2. **A question is never answered.** `AskUserQuestion` and `ExitPlanMode` open
   the same way a permission prompt does, and both ask the operator something.
   A prompt whose tool Swarm could not read is not answered either.
3. **The operator's own answer wins.** The prompt is in Needs you, with its push,
   from the first minute as before. Needs you now says when Swarm answers it.
4. **The worker goes on.** With the no it reads that nobody answered, that the
   operator has not refused it, and that it should go on without it: not ask for
   the same thing again, and not look for another way to do it. It says on its
   task what it could not read or run. If it cannot finish without it, it blocks
   the task on the operator and takes its next one.
5. **Each no is on the record.** Swarm notes it on the task the worker stopped
   in, so whoever reviews the work sees what it went on without. The operator's
   morning notice about what waited on them lists each, by worker, tool and task.
6. **Queen reads it.** Where she reads that a worker is stopped, she reads when
   the prompt ends by itself, and that a hold waits for the prompt.

## How it works

- Swarm's grant mod (ADR 0129), which every Claude worker already loads, wraps
  each tool call. When Claude's own checks end in asking, it starts the wait.
  When the call may run, or has ended in any way, it stops it. When the wait
  ends first, it tells Swarm and then refuses the call, and Claude closes the
  dialog and hands the worker the refusal.
- So the dialog opens as it always did, for the worker's own calls and for those
  of its helpers, and whoever answers first is who answered. An allowed call is
  never refused, however long it runs.
- The engine's helper `provider-unanswered` tells Swarm, because the worker's
  credential never enters the mod. It tries three times, five seconds apart,
  with one id, so a reload in those seconds neither loses the record nor writes
  it twice. If Swarm still cannot be reached the worker is answered no all the
  same, and is told to write it on its task itself.
- The mod also says when the prompt ends, as the dialog opens, and only for a
  prompt it is waiting on. So Swarm shows an end only where there is one. A
  worker that started before the worker engine update waits for a person as
  before, and its card says nothing about an end.
- Starting a helper, a workflow or a watch is not waited on. Those run on beside
  the worker, and Claude keeps a tool in front of it while a mod listens to its
  calls. A prompt to start one waits for a person, and says no end.
- What the prompt asked to do is still never sent to Swarm or kept, only the
  tool and its action (ADR 0236). What was missed is the worker's to say.

## Alternatives not chosen

- **An agent that presses yes.** The operator asked that Scout and Queen be able
  to say yes to harmless prompts. Both are Claude sessions, and Claude may not
  approve a permission prompt on a person's behalf. They were asked instead
  which kinds may pass by a switch of their own, and chose. That is a decision of
  its own, and this one holds whichever way the switch stands.
- **Only at night, or only for artifacts.** Offered on the card and not chosen.
- **Esc in the terminal, typed by Swarm.** It stops the whole turn, and it would
  type into a terminal a person may be using.
- **A settings hook that waits on `PermissionRequest`.** Built first, and dropped
  after probing it. Claude runs that hook before it opens the dialog of a
  background helper, so the wait would have hidden the prompt and then refused
  it. A session that cannot ask anybody refuses at once, and would have waited
  30 minutes to do so. And Claude ends such a hook when a person answers, not
  when another hook does, so it would have recorded a no that nobody gave.

## Consequences

- Schema 265: `unanswered_prompts`, kept for 30 days and at most 2,000, and
  `no_at` on an open prompt.
- A new worker engine build. Nothing here is in effect until the worker engine
  update, and for each worker from its next start after it. The engine protocol
  does not change.
- The mod now hears every tool call but those named above, where it heard only
  Bash. It adds nothing to a call that asks nobody.
- The same tool asking again is now another prompt, with its own push, because
  its end is another time.
- Codex, Gemini and other workers have no such mod, and wait as before.
- A worker may finish work without something it wanted. The note on the task is
  how a reviewer sees that.

## Evidence

- The mod as Swarm writes it, run under node through each way a prompt ends:
  nobody answers; Swarm cannot be told; a person allows it, refuses it, or allows
  it while Swarm is being told; another hook answers; nothing is asked; a question
  is asked. Taking out any of its guards fails a test.
- Engine tests: only a prompt that can be named and is no question is told; a lost
  try is made again and the tries end; the end goes with the dialog it was said
  about, and a question never has one.
- Store and API tests on a real SQLite store: the note is written once on the
  Active task, also when the same prompt is reported twice; with no Active task
  it goes to the notice alone; a question is refused; the route takes only a
  worker's own credential, and only while it has a session.
- The morning notice lists them with and without anything else waiting.
- Real Claude sessions in a scratch folder, for a worker's own call, a background
  helper's and a workflow helper's. The dialog opened at once in each, Claude's
  notification came after six seconds as before, the no closed the dialog, and the
  session went on and finished its turn. A person's refusal ended the wait at
  once. An allowed call that outlasted the wait ran to its end. Those runs
  had the wait cut to 12 seconds. One with the whole 30 minutes, with the same
  hook and no helper, refused at 1,800 seconds and finished its turn two seconds
  later.

## Not proven

- No worker of a live Hive has been answered no yet. That needs the worker engine
  update and a worker started after it.
- A person allowing the prompt was not tried in a real session, only with a
  stand-in for Claude's engine: an agent may not answer a permission prompt yes.
- In the moment between telling Swarm and answering, a person can still allow the
  call. It then runs, although the task says that Swarm answered no.
