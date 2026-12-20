# ADR 0330: A worker can be kept out of shared work

Status: Accepted, 2026-12-20. Amends ADR 0198 (shared work), ADR 0244 (shared
work that is Queen's) and ADR 0324 (due checks given to free workers).

The operator can keep one worker out of shared work. Swarm then hands it no
shared task and no due check of its repository, however long it rests with
nothing to do. Work named for it still reaches it.

## A costlier worker was handed coding work

The operator ran one worker of a repository on a model that costs twice as
much, for a pass that only reads and measures. They pinned five tasks to it,
and told Queen and the worker that the other two workers do all the coding.

The last pinned task it could work on completed, and under a minute later
Swarm handed it the repository's shared lint task: it was resting with no work of its own, and it
was first in profile order. The worker refused the task and wrote no code, but
in refusing it blocked the task for two days. Queen then had to put the worker
to sleep and share the task again by hand.

Nothing could have prevented it:
- Queen's pin is declined where every worker of the repository is the same
  kind (ADR 0200), so she could not tie the work to the others.
- An awake worker took shared work whenever it rested. Only a sleep or a
  stand-down (ADR 0295) kept it out, and Queen sees the moment to sleep it only
  when she next rests.
- Swarm records the Hive's one worker model (ADR 0116), not a model switched
  inside a running session, so "on a costlier model" could not be read.

## Decision

1. **A worker has a setting, "Keep out of shared work".** It is off for every
   worker, including every worker already there (schema 280). The operator sets
   it in the worker's editor, beside "Read the whole board". The roster shows
   "kept out of shared work" on the worker's row, and Queen's worker list gives
   `no_shared_work`. It is read on every delivery pass, so it takes effect at
   once, running or not.

2. **Swarm hands such a worker no shared task.** It rests with nothing to do,
   and the shared task waits for another worker of its repository.

3. **It is given no due check of its repository, and is not woken for one.**
   A check that stays with it, because it needs what that worker has, is still
   its own (ADR 0324).

4. **Work Swarm handed it before the setting goes back.** If it has not
   started that work, the work returns to its repository's shared work, saying
   that the operator keeps the worker out of it.

5. **It does not count as a worker who could take shared work.** With only it
   live, the repository's shared work is Queen's, as when no worker is live.
   Asleep, it is not a worker Queen could wake for a long queue (ADR 0244).

6. **Everything named for it is unchanged.** The operator's pins, Queen's pins
   where they hold, its own assigned work, and what it has started all reach it
   as before. The repository is still shared: whether its work is shared is
   still decided by how many workers it has (ADR 0198).

## Consequences

- A worker the operator runs for one purpose does that and nothing else,
  without anyone watching for the moment its work runs out.
- A repository whose workers are all kept out of shared work has no one to
  take it. Its shared work is Queen's, as when nobody runs.
- Queen's assignment to such a worker shares the task when the workers are the
  same kind, and it then goes to another worker. Her worker list says so.

## Not done

- Swarm does not turn the setting on by itself, for example for a worker on a
  model other than the Hive's. It cannot see a model chosen inside a session.
- Queen cannot set it. The operator's spend decides it.
- A pin cannot say "sleep when this is done". The setting covers the case that
  asked for it.

## Evidence

- `a_worker_kept_out_of_shared_work_is_never_handed_it` (store): resting alone
  with nothing of its own, it is handed nothing; with the other worker resting,
  the other takes the task, though the kept-out worker is first in profile
  order; the operator's own assignment to it stays with it.
- `unstarted_shared_work_leaves_a_worker_once_it_is_kept_out` (store): handed
  work goes back to the shared work, with its reason, and not straight back to
  it.
- `a_worker_kept_out_of_shared_work_does_not_count_as_one_to_take_it` (store):
  with only it live, the work is Queen's; asleep beside a live worker, a queue
  past its limit is not hers.
- `a_worker_kept_out_of_shared_work_is_given_no_check_of_its_repository`
  (store): the check goes to the other worker, which is woken for it.
- `the operator can keep a worker out of shared work, and only that change is
  sent` (web): the editor sends the setting only when it changed, and the row
  shows it.
- Each guard was removed in turn, and the test above that covers it failed.
