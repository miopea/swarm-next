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
- Amends: ADR 0206, which says that Swarm answers no dialog; ADR 0256, whose
  waiting notice now lists these too; ADR 0272, where a review now says when a
  prompt ends by itself.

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

- Claude runs the hooks on `PermissionRequest` while its dialog is open. Swarm
  installs a second one there, `provider-unanswered`, beside the one that reports
  the dialog. It waits 30 minutes, tells Swarm, and then answers no.
- When a person answers first, Claude ends that process. It has said nothing, so
  nothing is recorded. When Claude itself is gone, the pipe it would have read
  the answer from is closed, and the process ends the same way.
- It tells Swarm before it answers, because the answer carries Swarm's words and
  the task they are on. It tries three times, five seconds apart, with one id, so
  a reload in those seconds neither loses the record nor writes it twice. If
  Swarm still cannot be reached the worker is answered no all the same, and is
  told to write it on its task itself.
- The hook's own time limit is the wait and one minute more. Claude cancels a
  hook that passes its limit, and the prompt would then wait for a person, as
  before this decision.
- The time is told with the dialog, by the helper that reports it, so Swarm
  shows an end only for a worker that has one. A worker that started before the
  worker engine update waits for a person as before, and its card says nothing
  about an end.
- What the prompt asked to do is still never read or kept, only the tool and its
  action (ADR 0236). What was missed is the worker's to say.

## Alternatives not chosen

- **An agent that presses yes.** The operator asked that Scout and Queen be able
  to say yes to harmless prompts. Both are Claude sessions, and Claude may not
  approve a permission prompt on a person's behalf. They were asked instead
  which kinds may pass by a switch of their own, and chose. That is a decision of
  its own, and this one holds whichever way the switch stands.
- **Only at night, or only for artifacts.** Offered on the card and not chosen.
- **Esc in the terminal, typed by Swarm.** It stops the whole turn, and it would
  type into a terminal a person may be using. The hook is how Claude takes an
  answer from a program.

## Consequences

- Schema 265: `unanswered_prompts`, kept for 30 days and at most 2,000, and
  `no_at` on an open prompt.
- A new worker engine build. Nothing here is in effect until the worker engine
  update, and for each worker from its next start after it. The engine protocol
  does not change.
- One small process waits for each open prompt, for at most 31 minutes, and
  belongs to that worker's Claude session.
- The same tool asking again is now another prompt, with its own push, because
  its end is another time.
- Codex, Gemini and other workers have no such hook, and wait as before.
- A worker may finish work without something it wanted. The note on the task is
  how a reviewer sees that.

## Evidence

- Engine tests: only a prompt that can be named and is no question is answered;
  the wait lasts its whole time and ends when the reader is gone, for a pipe and
  for a socket; the answer is a no that lets the turn go on; a lost try is made
  again and the tries end; the settings carry the hook once, beside the
  operator's own, with a limit longer than the wait.
- Store and API tests on a real SQLite store: the note is written once on the
  Active task, also when the same prompt is reported twice; with no Active task
  it goes to the notice alone; a question is refused; the route takes only a
  worker's own credential, and only while it has a session.
- The morning notice lists them with and without anything else waiting.
- Probes with a real Claude session in a scratch folder: the dialog opens at
  once and Claude's notification still comes after six seconds, so Needs you and
  the push are unchanged. A hook that waited the whole 30 minutes was heard: its
  no closed the dialog, and the session went on to finish its turn.

## Not proven

- No worker of a live Hive has been answered no yet. That needs the worker engine
  update and a worker started after it.
- A person allowing the prompt while the hook waits was not tried. Refusing it
  was: Claude ended the waiting process within a tenth of a second.
- In the moment between telling Swarm and answering, a person can still answer
  first. The task then says that Swarm answered no when they did.
