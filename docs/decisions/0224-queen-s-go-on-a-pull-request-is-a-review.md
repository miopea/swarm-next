# 0224 — Queen's GO on a pull request is a review, not a wait

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in an interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decision 3). Finished work
  that waits on Queen's GO goes to Review, not to Blocked.

## Context

Since ADR 0166, "Waiting on: Queen" puts a task in Queen's queue until she
answers on it. Workers used it for every GO they needed before merging. In
the 30 days to 2026-12-08, 546 of the 1,088 waits on Queen asked for her GO
on a pull request. That was finished work, sitting in Blocked for the
minutes until she answered, so Blocked flickered with work nobody was stuck
on.

Not every GO is a review:
- "GO on the Stage 3 plan" asks her to decide before work starts.
- "Her choice for #122" asks her to choose.
- "GO for PR #86, which carries this task's step 3" is one step of a longer
  task. Review would hide the steps still to do, which the standing rule
  forbids: unfinished work blocks, it does not go to Review.

## Decision

1. **A Blocked note waiting on Queen for her GO on a pull request is
   refused,** with the advice to move the task to Review. Her GO and the
   merge then move it on. A Check line goes with the handoff if the work
   needs watching once it ships (ADR 0222).

2. **A wait asks for a pull request GO when its Needs line does both:**
   - names a pull request: "PR", "pull request", "#" followed by a number,
     or a /pull/ address;
   - asks Queen to GO, merge, land or review it.

   Measured against the 1,088 live waits:
   - 546 matched, all pull request GOs;
   - the 70 that asked for a GO without naming a pull request were plans and
     decisions;
   - the 107 that named one without asking for a GO were choices.

   Both of the last two groups stay waits.

3. **Work with more to do still blocks,** by saying what is left:
   `Still to do: <the done-when lines not yet met>`. The block then stands
   as a wait on Queen.

4. The refusal comes from the shared wait parser. Every path that blocks a
   task reads the same rule, and nothing is written before it. The wait
   format and the transition tool's description say it.

## Consequences

- Blocked holds work that someone on the board must unstick. A pull request
  waiting for Queen's GO sits in Review, where she reviews.
- A worker blocking one step of a longer task writes one more line.
- Merged Review work still waits for Queen to move it on. Moving it to
  Awaiting release when its merge lands is the second half of decision 3,
  in its own ADR.

## Removal condition

None.
