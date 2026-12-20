# ADR 0333: The operator's choice of worker holds

Status: Accepted, 2026-12-20. Builds on ADR 0198 (shared work and pins), ADR 0200
(a pin holds only where workers differ in kind), ADR 0201 (Ready work nobody
holds routes itself), ADR 0274 (a worker whose word counts as the operator's) and
ADR 0282 (Ready work nobody has started is shared).

When the operator names the worker for a task, that worker holds it until the
operator says otherwise. The name can be given as the task is filed, or by Queen
on the operator's cited word. Queen and Swarm's own routing cannot share the
task or move it to another worker.

## Work meant for one worker was shared within seconds

The operator asked for four steps of one job to run on one worker, which they
keep out of shared work (ADR 0330). The steps were filed as drafts with no way
to name a worker, so:

- each step went to its repository's shared work in the second it was made
  Ready (ADR 0201), and another worker was handed the first step and started it
  within a minute;
- the operator pinned each step to their worker on the board;
- Queen, relaying the same order, pinned the steps too. Every worker of that
  repository is the same kind, so her pins were declined (ADR 0200), and each
  declined pin shared the untouched steps again, undoing two of the operator's
  pins within two minutes.

Only the operator's own pins on the board held, and only until something routed
the task again. The operator: "We need a way that allows work to be assigned to
a worker directly when explicitly asked".

## What changes

A pin records whether it was the operator's choice: `task_routes.operators_choice`
(schema 281). Every pin the operator made on the board before this is marked so.
A choice is made three ways:

1. **On the board**, as before.
2. **At filing.** `swarm_create_task` takes `worker_id` with `operator_source`.
   The draft is pinned to that worker as it is written, so it is never shared.
   `operator_source` is one of:
   - the operator's words naming the worker, quoted, from a worker whose word
     counts as theirs (ADR 0274);
   - `message <full id>`, for a message Swarm marks as carrying their word;
   - `decision <full id>`, for a decision they resolved.

   A named worker with no session is said so in the answer, and the task waits
   for it.
3. **By Queen.** `swarm_assign_task` takes `operator_source`, citing a message or
   decision as above. Her own words do not count. The pin holds whatever kind of
   workers the repository has, and whatever that worker is doing. Queen pins a
   draft this way before making it Ready, so it is never shared.

While the latest line routing a task is the operator's choice:

- Queen routing it to another worker, with or without a pin, is refused. The
  refusal names the worker and says to ask the operator.
- Queen routing it to the worker they chose pins it again with their reason.
- Unassigning it and returning it to shared work (ADR 0316) are refused.
- Swarm's pass for Ready work nobody has started (ADR 0282) leaves it with the
  worker, as it already did for a pin the operator made on the board. That pass
  now reads the choice from the pin, so a choice relayed at filing or cited by
  Queen holds too, including for a worker kept out of shared work.

The operator moves it on the board as before. Queen moves it again only on their
newer word: a message or decision older than the present choice is refused.

## What does not change

- Queen's own pins still hold only where workers differ in kind (ADR 0200). The
  operator's word is what makes the difference, not who passes it on.
- One Active task per worker. A Ready task can be pinned to a worker that is busy
  on another, and the worker gets to it as its own work.
- Started work stays with its worker (ADR 0325), as before.

## Not chosen

- **Let Queen pin anything on her own judgment.** ADR 0200 declined her pins for
  continuity because whoever is free should take the next task. That still holds.
  The operator's named worker is a different thing, and the cited source keeps it
  apart from her judgment.
- **A worker field on the move to Ready.** Pinning the draft first does the same,
  with one tool, and leaves no moment in which the task is Ready and unheld.

## Consequences

**Validation.** The `operators_choice` tests in the persistence crate cover:

- a task filed for a named worker reaching that worker with no "Shared with"
  line, including a worker kept out of shared work and a worker that is asleep;
- Queen's move, re-pin elsewhere, unassign and return to shared refused on the
  operator's pin;
- a relayed choice holding through Ready, Blocked, Ready, Active and Ready;
- Queen pinning on a cited message among workers of one kind and to a busy
  worker, and refused on an unmarked message, an unknown decision or her own
  words;
- the migration marking the board's earlier pins.

`the_worker_the_operator_named_is_read_and_holds` covers both tools end to end.
Taking out the routing guard, the unassign guard, the reading of the choice in
the unstarted-work pass or in the return to shared work, or the migration's
marking each fails a test.
