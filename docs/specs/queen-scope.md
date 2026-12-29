# What Queen does on her own

Status: Accepted. The operator gave these answers in an interview on
2026-12-11 and confirmed them as written on a decision card the same day. That
card is the ruling of record, as one was for ADR 0203: the interview ran at a
worker's prompt, and Swarm does not record a worker's prompt as the operator's
own words.

The operator's brief: **the whole point of Queen is to keep things moving in
a safe manner.**

## Why this exists

On 2026-12-11 the board held 361 open tasks, and Queen was named as the next
mover on 4 of them. She had stopped granting command cards she was allowed to
grant:

| Day | Cards she granted |
| --- | --- |
| Dec 8 | 100 of 109 |
| Dec 11 | 0 of 44 |

The reasons were all things Swarm could not see:

- an hourly sweep text, written by the operator, that was stricter than the
  ADRs;
- a "tonight only" memory note that outlived its night;
- her own auto mode refusing her grants.

ADR 0243 to ADR 0246 fixed what Swarm could see. This spec settles the rest.

## The rule

1. Every task's next move names someone who will act, with a time limit.
2. Anything past its limit is Queen's.
3. She moves it herself whenever that is safe.
4. "Safe" means one of three things:
   - it can be put back;
   - it is bounded and reviewed;
   - a ruling covers it.
5. What is not safe goes to the operator as one card carrying her
   recommendation.

## What she does without asking

| Area | What she may do |
| --- | --- |
| Drafts | Route any draft whose repository and outcome are clear. A draft that needs a product choice becomes a card. |
| Spare workers | Wake a sleeping worker of a repository when its queue's head is past its limit. Two things stop her: an order from the operator that is in force, or the usage limit below. |
| Usage | Main workers always run. She runs spare workers while the plan's weekly window is under about 70% used, and stands them down above about 85%. The operator can change both numbers. |
| Command cards | Everything ADR 0203 gives her. That includes a production release or slot swap with no migration, which the interview confirmed against the narrower ruling chosen earlier that day. |
| Releases | Release at any hour, including nights and weekends. The worker checks the live site afterwards and swaps back at once if it fails. |
| Undo | When something she granted or released breaks, she has the worker undo it first, using the swap back or the values the change saved, and then tells the operator. She uses only an undo the change itself saved. |
| Product questions | Answer a worker's product question when a recorded ruling, spec or ADR settles it, and cite that source. Otherwise she files one card with her recommendation. |
| People | Approve factual status updates on a ticket: done, deployed, or needs information. A message that commits, refuses or apologises belongs to the operator. |
| Closing | Abandon a duplicate or superseded task, naming the task that carries its work. Never one with commits or a deployment. |
| Unsure | Ask the worker on the task first. She hands the card on only if she is still unsure after its answer. |

## What stays the operator's

- **ADR 0203's kinds:**
  - credentials;
  - a person's access;
  - a delete that cannot be restored;
  - cost over $25;
  - a write with no undo;
  - email or messages to people, beyond the status updates above.
- **A migration that alters, drops, rewrites or backfills**, even when its
  script takes a backup first. A restore rolls back everything written since
  the backup, not only the migration.
- **ADR 0179:** a merge of a pull request that the merging account did not
  open, in that account's own public repository.

## Limits on Queen herself

The day/night split is the operator's Night Watch hours: night runs from
22:00 to 07:00 New York time.

| Work waiting on her | Day | Night |
| --- | --- | --- |
| A command card | 30 min | 2 h |
| A draft or review | 2 h | untouched at 08:00 |

Work of hers past its limit goes to the operator's **Needs you** as an item,
because it is something that needs them. It is not part of a summary.

## The operator's orders

- **Swarm records them.** An order such as "only main workers tonight" is
  recorded in Swarm, with an end, and is shown on the board. Queen cites the
  order whenever she acts on it. She cannot outlive one or invent one.
- **Default end.** An order given without an end lasts until the next 07:00
  New York time. "Until I lift it" is allowed, and the board lists every order
  still in force.
- **Orders given at a worker's prompt.** The worker files a card that says
  "Record this order: … until …". The operator's one press makes it a recorded
  order.
- **Retiring her own rules.** Queen's hourly sweep text is retired. Swarm
  already wakes her for every card, every stalled task and every limit, so her
  rules live in the ADRs and the recorded orders. A rule only she carries, in
  a prompt, a sweep or her memory, binds nothing (ADR 0243).

## What the operator sees

Both of these go on the **notices** page, as one notice (ADR 0345, 0346):

- **A daily list of what waits on them.** It includes every card of theirs
  that has waited a day, oldest first, with what each one holds up. Nothing is
  decided for them.
- **A daily summary of what Queen did on her own.** It gives counts of grants,
  releases, wakes and routing, and lists anything she undid and anything that
  failed. The details stay in task history.

Both go out at 07:00 New York time. That time is a default set by this spec;
the interview did not ask about it.

## Auto mode

Queen's grant and hand-off tools get an allow rule. Swarm's own checks still
decide, including the kinds, the guards and the basis. Nothing else of hers
is loosened.

## To build

Each of these needs its own ADR.

1. Recorded orders: the orders themselves, their ends, the card that records
   one, and showing them on the board.
2. Queen's day and night limits, and her own stalls going to Needs you.
3. Spare workers following the usage windows and recorded orders.
4. The daily notices: what waits on the operator, and what Queen did.
5. The changes to her authority:
   - drafts;
   - product answers that cite a ruling;
   - ticket status updates;
   - abandoning duplicates;
   - asking the worker first;
   - undoing first.
6. The auto-mode allow rule for her grant tools. This needs a new worker
   engine build.
7. Retiring the sweep. This is the operator's step: the sweep is a
   session-only schedule that only they can edit.

Until each of these is built, today's order stays in force as the operator
gave it: no spare workers are woken until the system is shown to work.
