# 0198 — Workers in one repository share its untouched work

- Status: Proposed. It changes how Queen routes work to any repository with
  more than one worker, and how Swarm hands that work out. Nothing is built
  until this is accepted.
- Date: 2026-12-04
- Asked for by: the operator, on 2026-12-04, in chat. Two workers share one
  repository. One had caught up on its work and the other had a backlog, and
  the operator had to ask the first to ask Queen to move tasks across:
  "Ready and blocked should be seen across the work trees and spawned workers.
  Awaiting release, review, active would be worker specific." They were
  interviewed the same day, and their answers are the requirements below.
- Relates to: ADR 0047 (one Active task per worker), which is unchanged; ADR
  0119 (typed waits), whose return to the worker is unchanged; and the
  per-worker worktree that a second worker in a checkout already gets.

## Context

Today Queen picks one worker for every task. Swarm briefs that worker and
nobody else. A Ready task waits for its own worker, even while another worker
on the same code sits idle. No idea of "workers of one repository" exists in
the code.

That happens on this Hive. Measured read-only on 2026-12-04, three live worker
profiles work in one git repository: two Claude workers, one in the checkout
and one in a worktree of it, and a Codex worker in the checkout. Between them
they held 18 Ready and 23 Blocked tasks, and 27 of those had never been
started. No other live repository has more than one worker. For the work to
reach whichever of them is free, the operator has to notice and ask, and Queen
has to move tasks by hand.

The operator's answers in the interview:

1. Workers are one family when they work in the same repository, as git sees
   it. Worktrees, and a second model working in the same folder, join by
   themselves.
2. A family member that is live, resting and has no work of its own is handed
   the family's next shared task, as dispatch hands out work today.
3. Only untouched work is shared. A task a worker has started stays with that
   worker. Its branch and context are in that worker's folder, and git will
   not check one branch out in two worktrees.
4. Blocked work goes back to the worker that blocked it.
5. Queen can pin a task to one worker, with a reason, for example that it
   needs a browser one of them lacks.
6. Swarm never wakes a stopped worker for this: "it is up to the queen to wake
   a worker still".
7. A task routed to such a repository is shared by default: "shared because
   each task default when created until someone takes it over". It belongs to
   no worker until Swarm hands it to one.

## Decision

### Who shares

1. A worker's repository is its workspace's git common directory: the
   absolute, canonical path `git rev-parse --path-format=absolute
   --git-common-dir` prints. Live workers whose workspaces print the same path
   share a repository. A worker counts when its profile is not archived, is
   not ephemeral, has no system role, and is not a connection's profile.
   Queen and Scout never count.
2. Swarm reads the repository when a profile is created, when its workspace
   changes, when the API starts, and when a session starts. It stores the path
   on the profile. No timer re-reads it. A workspace git cannot read has no
   repository, and that worker works exactly as today.
3. A repository is shared only while it has two or more counting workers. A
   repository with one worker looks and behaves exactly as it does today. This
   is per Hive: Apiary tasks routed to another Hive are untouched.

### Shared tasks

4. A Shared task has no assigned worker. It names its repository instead. The
   board labels it "Shared" and lists the repository's workers. It counts
   against no worker: it is in no worker's queue and makes no Active claim.
5. A Shared task is only ever Ready or Blocked. The store enforces that with a
   check on the row. From Blocked it returns to Ready still Shared. Queen may
   abandon it, which clears its repository. A move to Active, Review or
   Awaiting release needs a holder, so
   on a Shared task it is refused, and the refusal names the hand-over and
   the pin.

### Routing

6. `swarm_assign_task` keeps `worker_id` and gains an optional `pin_reason`.
   Assigning to a worker whose repository is shared makes the task Shared in
   that repository, with two exceptions:
   - With `pin_reason`, the task goes to that worker alone: a pin. The reason
     is written to the task's history and shown on its card. Afterwards a
     pinned task is an ordinary assigned task and never returns to Shared.
   - A task that has ever been Active, or that is Active, in Review or
     Awaiting release now, goes to the named worker as today. It is not
     untouched, and re-assigning stays Queen's repair lever for stranded work.

   The tool's answer says which of the three happened and names the workers a
   Shared task is shared with. Its description says the same, so Queen routes
   by repository and pins by exception.
7. The operator's board follows the same rule. For a shared repository its
   assign menu offers "Shared" first. Choosing a named worker pins the task
   with the reason "chosen by the operator". Unassigning returns a task to
   Queen's unrouted queue, as now. Drafts stay Queen's.
8. Swarm does not guess what a worker can do. Work that needs one worker's
   tools, such as a browser, is pinned by whoever routes it.

### Hand-over

9. Each delivery pass, before it claims briefings, Swarm hands Shared Ready
   work to resting workers. A worker can take a task when:
   - it is in the task's repository and has a live session;
   - its provider reads Resting (Unknown is not resting for this);
   - nobody is at its terminal;
   - it holds no Active task and no Ready task of its own;
   - presence admits its provider, as briefing already requires.

   A task can be handed over when it is Shared, Ready and not removed, its
   prerequisites are all complete, no pending decision holds it, and no
   typed wait holds it. Those are the tests that already hold a briefing back.
10. Tasks go in board order, by position and then id, the order briefings
    already use. Workers go in profile order, by creation time and then id,
    so the result does not depend on who asked first. A worker gets at most
    one task per pass.
11. Each hand-over is one SQLite transaction:
    - It sets the task's holder and workspace and clears its repository, only
      where the task is still Shared in that repository, unassigned, Ready
      and not removed. Exactly one row must change, or nothing is written.
    - In the same transaction it checks again that the worker holds no Active
      or Ready task.
    - It records the assignment and a queued briefing.
    - It writes the history line: "Swarm handed this shared task to <worker>,
      which was resting with no work of its own."

    That pass's briefing claim then delivers it like any assigned task.
    SQLite takes one writer at a time, so two hand-overs, or a hand-over and
    Queen's or the operator's assign, cannot both take one task. Whichever
    commits second finds it no longer Shared. That is how a double pickup is
    prevented.

### ADR 0047, and work already started

12. One Active task per worker is unchanged. A Shared task has no worker, so
    ADR 0047's "an unassigned task has no worker concurrency claim" covers it.
    Swarm hands work only to a worker with no Active and no Ready task, so it
    never puts a second task in anyone's queue. The move to Active still runs
    0047's guard in its own transaction.
13. Once a task has a holder, it is that worker's. Active, Review, Awaiting
    release and Blocked stay with it. A cleared wait returns the task to its
    holder, as ADR 0119 says.
14. One exception keeps untouched work moving. Suppose Swarm handed a worker a
    task, the task has not been Active since, and that worker's session has
    ended. Then the task returns to Shared, with the history line "returned to
    the shared work of <repository>: <worker> stopped before starting it". A
    pinned task never returns this way.

### Waking, seeing, recording

15. Swarm never starts or wakes a worker for Shared work. When a shared
    repository has Ready work that no live worker can take, that work is in
    Queen's queue, as Ready work for a worker with no live session is today.
    She wakes one, and it takes the work once it rests.
16. Every worker already sees every open task in brief. A worker's list marks
    its own repository's Shared tasks, Ready and Blocked, as `shared` and
    names the repository. A worker cannot take one itself: Swarm hands it
    over, as the operator asked.
17. Schema:
    - `worker_profiles.repository` (nullable text).
    - `tasks.shared_repository` (nullable text), with a check that a row
      naming one has no assigned worker and is Ready or Blocked, and an index
      on it with state.
    - History kinds for shared, pinned (with its reason), handed over, and
      returned to Shared.

## Consequences

- Queen routes to a repository, and the free worker takes the next task.
  Rebalancing by hand ends for work nobody has started. Work already started
  is never moved: it stays with the worker that started it.
- No worker's queue grows past one Swarm-handed task, and no task is ever
  briefed to two workers.
- A worker without a browser, such as the Codex worker, can be handed work
  that needs one, unless the work is pinned. Swarm reads no tool lists, so a
  wrong pin, or a missing one, is a routing mistake Queen corrects by
  pinning.
- Shared work waits while no worker in its repository is live. That is the
  operator's rule: Queen decides who wakes.
- The repository read is one git call per profile at the moments above. A
  folder that stops being a repository leaves its worker out of any family at
  its next read.
- The pass needs each session's Resting reading, which only the API holds, so
  the hand-over runs in the API's delivery pass and stays deterministic: no
  model call, no timer beyond the pass that already delivers briefings.
- The task model gains a field. If the field is added to the domain `Task`, it
  changes the worker engine build, and the release says so.

## Open for review

What happens to the backlog already routed to a shared repository's workers?
Two answers can each be defended:

- **Share it.** When this ships, every Ready or Blocked task held by a worker
  in a shared repository, that its history shows was never Active, becomes
  Shared, each with a history line saying so. That turns today's 27 untouched
  tasks into work either Claude worker can take. A task whose history cannot
  show it was never Active is treated as started. Recommended, because it is
  the operator's own default ("shared … until someone takes it over") applied
  to tasks nobody has taken over yet.
- **Leave it.** Only work routed after the change is Shared. Nothing Queen
  routed moves without her doing it, and the backlog drains as it does today.

This is listed in `docs/09-open-questions.md`, and is not chosen silently,
because it moves work Queen has already routed.
