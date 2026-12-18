# 0282 — Ready work nobody has started is shared

- Status: Accepted on 2026-12-12
- Date: 2026-12-12
- Asked for by: the operator, on 2026-12-12, in chat: "Any ready work that
  wasn't started needs to move to the shared", "all shared workers should
  share the ready number", and "Having a long queue of ready tasks is fine as
  long as they are prioritized". Queen settled the two cases the request left
  open: a due Check is shared unless it says why it needs the worker that did
  the work, and a worker the operator chose on the board stays.
- Amended by: ADR 0315 (decision 6), ADR 0316 (decision 6).
- Amends: ADR 0198 (which work returns to Shared), ADR 0200 (when a pin
  holds), ADR 0222 (who a Check and its follow-up go to) and ADR 0182 (who may
  read another task).
- Relates to: ADR 0201 (Ready work nobody holds routes itself), ADR 0262
  (Ready work is ranked), ADR 0270 (started work set aside stays with its
  worker).

## Context

ADR 0198 shares untouched work when Queen routes it. ADR 0200 returned the
work she had pinned. Everything else that gives a task to one worker was left
as it was, so a task could still be Ready, untouched, and wait for one worker
while a sibling rested:

- an assignment made before its repository had a second worker;
- a Check, which Swarm gives to the worker that did the work;
- the follow-up of a failed Check, which Swarm gives to the same worker;
- a task its worker blocked before starting it, which came back Ready to that
  worker alone;
- a task Swarm handed over, whose worker then started something else.

Measured read-only on this Hive on 2026-12-12: three repositories are shared.
No Ready, untouched task was held by one worker at that moment, because Queen
had been re-sharing them by hand. 22 untouched Blocked tasks were, and each
would have come back Ready to its worker alone. 17 of them were Checks, and
two of those waited for a worker with no live session.

Of about 850 hand-overs in seven days, 820 were started first, half within
0.3 minutes and 90% within 1.8. Nine were started only after their worker had
started other work, half of them after 30 minutes and one after 4.3 hours.

## Decision

1. **In a shared repository, Ready work nobody has started is shared,
   whatever gave it to one worker.** Each delivery pass returns it to its
   repository's shared work before any briefing is claimed, and the history
   line says why. Four things keep a task with its worker:
   - the operator chose that worker;
   - Queen pinned it where the repository's workers run different providers
     (ADR 0200);
   - it is a Check with a reason to stay (decision 3);
   - Swarm has just handed it over, and its worker is about to start it.

2. **A hand-over holds only until its worker starts something else.** It
   already returned when the worker stopped (ADR 0198). Now it also returns
   when the worker goes Active on another task first, and whoever rests next
   takes it.

3. **A Check says why it stays.** A handoff's Check line may carry a fourth
   line, `Stays with me: <what only you have>`. Swarm files that Check pinned
   to its worker with that reason, which the card shows. The line with no
   reason, or one over 500 characters, refuses the handoff as any unreadable
   Check line does. A Check without the line goes, when it is due, to
   whichever worker of the repository is free. Queen may pin a Check already
   filed, with a reason, even where every worker runs the same provider: what
   a Check needs can be a signed-in browser, which no provider tells.

4. **Whoever holds a Check reads what it checks.** A worker could read another
   worker's task where the board names it as a prerequisite of its own, or
   where Queen or the operator had set a read link (ADR 0182). Now holding a
   Check also opens the task it checks, and holding the follow-up of a failed
   one opens both. As with a prerequisite, the board names the task, never the
   worker that wants to read it. It opens reading only.

5. **Blocked work keeps its holder until it is Ready again.** Whoever blocked
   a task answers for the block. Queen's pins on untouched Blocked work go on
   returning at once, with their wait (ADR 0200), except a pin on a Check.

6. **Started work never returns.** Its branch is in one worker's folder, and
   a task set aside (ADR 0270) has been started. Amended by ADR 0315: started
   work that has waited 15 minutes behind a busy holder returns when its
   recorded commits are pushed and a sibling is free. Amended by ADR 0316:
   Queen can return a held Ready or Blocked task, started or not, with its
   wait, when its recorded commits are pushed.

## Consequences

- In a shared repository the Ready number its workers share is all of its
  untouched Ready work, apart from what the operator or a stated reason keeps
  with one of them. Its order is the ranking's (ADR 0262).
- A Check is read by somebody who may not have done the work. So its line has
  to name a query or a page, not "my script", and the tool says so.
- Checks filed before this carry no reason. Those that need something only
  their worker has are Queen's to pin.
- A worker can have been briefed on a hand-over that then returns. If it tries
  to start the task later, it is refused, because it no longer holds it.
- An assignment Queen makes without a pin in a shared repository already
  shared the task, so nothing she does today changes.
- No schema change, and no change to the worker engine build.

## What it was weighed against

- **Returning Blocked work at once too.** It would share the block as well,
  and a block nobody holds is Queen's to answer. The worker that wrote the
  block knows what it waits for.
- **Leaving a hand-over alone until its worker stops.** Simpler, but it keeps
  the one case where Swarm's own routing leaves a task waiting behind a busy
  worker.
- **Adding a read link to each Check.** A link is a permission Queen or the
  operator gives, with a limit on how many there are. The Check already says
  what it is about.

## Removal condition

None.

## Amended 2026-12-13

A hand-over its worker is about to start lasts only until its brief is
delivered. Swarm then moves it to Active (ADR 0287), so it is started work and
never returns. A hand-over whose brief fails or cannot be confirmed stays Ready
and returns as before.
