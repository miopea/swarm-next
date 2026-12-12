# 0272 — Queen reads that a worker is stopped at a prompt

- Status: Accepted
- Date: 2026-12-12
- Decided by: Queen, who routed this work on the operator's standing aim: "we
  are still seeing friction at the transition points for tasks, so we need to
  make sure that works more smoothly". She left the other half of the same
  task, what Swarm does about a prompt nobody answers, to the operator.
- Builds on: ADR 0206 (a worker stopped at a permission prompt is in Needs you),
  ADR 0244 (whose a shared queue is), ADR 0255 (one ask reaches the operator
  once).
- Amends: ADR 0185, which lists the sections of Queen's attention list.
- Amended by: ADR 0275. A prompt that Swarm answers no after 30 minutes says when,
  in each of these places.

## Context

A worker that reaches a prompt in its terminal stops until somebody answers it
there. Swarm sees this within about 40 seconds, puts it in the operator's Needs
you and sends a push (ADR 0206). Nothing Queen can read said it. Her worker list
left it out, and a briefing held behind such a worker read "already working".

Measured on one Hive, 2026-12-08 to 2026-12-12:

- 72 prompts were opened that were not questions to the operator. Workers stood
  at them for 24.8 hours. The two longest were 7.2 hours and, still open when
  this was measured, 5.6 hours. Both were at night.
- During the second, the stopped worker was the only one awake in its
  repository. Queen recorded holds on its queue that said it "waits for the one
  awake worker to rest". They were right by everything she had been shown. She
  learned of the stop from another worker, after five and a half hours, and
  then filed a card for something already in Needs you.

## Decision

1. **Each review starts with it.** While any worker stands at a prompt, the
   review names up to eight, the longest wait first: the tool it asks about,
   since when, the Active task it stopped on, and how many Ready tasks nobody
   else can take. With none, the review says nothing about it.
2. **Three reads say it too.**
   - Her worker list has `permission_prompt` on that worker, with the tool and
     since when.
   - Her attention list has a section, `workers_at_a_prompt`. A briefing held
     behind such a worker says that it is stopped, not that it is working.
   - The evidence she reads before recording a hold has `waits_on_a_prompt`.
3. **A task waits on a prompt only when nobody else could move it.** It is that
   worker's own task, or it is shared and every live worker of its repository
   stands at a prompt. With one free worker live, Swarm hands it over as usual.
4. **She is told it is already with the operator.** The text says to file no
   card, and that a hold names the answer it waits for. She cannot answer the
   prompt and is not asked to.
5. **It wakes nobody.** A prompt starts no review. She could do nothing in one
   that the operator's push has not already asked for.

6. **What it has not moved is not hers to recover.** Swarm asks Queen to look at
   a worker's work when it stops moving. While that worker stands at a prompt it
   does not: the work is not in her attention list, wakes her for nothing and is
   not asked for when she finishes. It is hers again once the prompt is answered
   and the work still has not moved. A card waiting for the operator already held
   such work off her list, and a prompt is the same wait.

   Her own record of the wait did not help, because it holds only until that
   task or that screen changes. In three days, 51 of her reviews ended
   incomplete over a worker at a prompt, 43 of them over nothing else.

All of these read the rows ADR 0206 writes. Nothing new is stored, and there is
no schema change.

## What this does not do

- It answers no prompt and shortens no stop. Whether Swarm may answer "no" to a
  prompt nobody has answered is the operator's decision.
- The board still shows the stopped worker as the next mover of its task.

## Evidence

- `a_queue_waits_on_a_prompt_only_while_no_other_worker_could_take_it`: one
  worker stopped and its sibling asleep, the sibling live and free, both
  stopped, and the prompt answered.
- `a_worker_already_working_is_a_different_answer_from_an_open_terminal` now
  also reads the prompt on the held briefing.
- `a_review_names_the_workers_stopped_at_a_prompt_and_is_silent_without_one`.
- `queen_reads_that_a_worker_is_stopped_at_a_prompt`: the worker list, the
  evidence and the attention list, before and during the stop.

## Not proven

- No live review has named a stopped worker yet.
