# 0304 — Review holds only Queen's move, and her limit on it is kept

- Status: Accepted
- Amended by: ADR 0314. A reply to a hand-back still Blocked is no longer
  refused: it goes to Queen as an ordinary message and answers nothing yet.
- Date: 2026-12-16
- Decided by: the operator, in a worker's session on 2026-12-16 at about
  15:45Z. They chose "Build it" on this proposal: "Work she sends back leaves
  Review (to Blocked if it waits on something, back to the worker if there's
  work to do), so Review only holds reviews she owes. Any review she hasn't
  moved within a set time is pushed to her again, and shown to you if she
  still doesn't move." Their reason: "If I trusted the system this would be
  fine but we have issues with the queen doing her job". Queen read it and
  asked for two things, both in decisions 1 and 4.
- Amends:
  - ADR 0248, a hand-back that waits links what it waits on;
  - ADR 0249, work past Queen's limit is the operator's to see;
  - ADR 0303, waits that end wake the work.
- Leaves alone: ADR 0254 and ADR 0269, a GO or a question that needs an
  answer.

## Context

A review Queen hands back stays in Review (`return_review_in`: "THE TASK
DOES NOT MOVE"). Its next move becomes the worker's, but the board shows it in
the same column as work waiting on her. Measured on this Hive at 15:18Z on
2026-12-16:

| In Review | Count |
| --- | --- |
| Handed back, worker owes the next move | 6 |
| Waiting on another task | 1 |
| A question from Queen the worker owes | 2 |
| Waiting on Queen | 0 |

Five of the six were Platform's. Queen had accepted them, with "keep this task
in Review until released" while they waited for Platform's next release batch.
Some had sat for 10 hours. The operator read the column as reviews Queen had
not done.

Queen did miss reviews earlier in the week. Here "over an hour" means a
review waited more than an hour before her first message or move, or again
after a worker answered:

| Day | Reviews that waited over an hour for her | Hours |
| --- | --- | --- |
| Wed 10 | 43 | 448 |
| Thu 11 | 41 | 713 |
| Sun 14 | 7 | 33 |
| Mon 15 | 6 | 37 |
| Tue 16, to 15:40Z | 6 | 22 |

ADR 0249 already raises a draft or review past Queen's limit to the
operator: 2 hours by day, and anything untouched by 08:00 after Night Watch.
It has two gaps:

- **Nothing reminds Queen first.** The first anyone hears of a late review is
  the operator's Needs you.
- **Any word of hers restarts her clock.** "Since" takes her last activity
  or message on the task, and a review receipt counts. A message that moves
  nothing ("reading it now") keeps a review off the operator's list for
  another two hours.

## Decision

1. **A hand-back moves its task out of Review.** This happens in the same
   transaction as Queen's request.
   - A hand-back that waits on tasks goes to Blocked, linked to them as
     prerequisites as today (ADR 0248). It comes back by itself when they
     finish, the way any linked wait does, and starts when word reaches a free
     worker (ADR 0298, ADR 0302).
   - A hand-back with no task in `waits_on` goes to Ready, still assigned to
     its worker, and its worker is briefed again. It never becomes Blocked:
     a wait the board cannot follow is not recorded by a hand-back.
   - Work Queen accepted that waits only to ship is not handed back. It goes
     to Awaiting release with a release hold, and the refusal for a wait
     recorded on a Review (`REVIEW_IS_NOT_A_WAIT`) keeps naming that as its
     home.
   - In both cases the request message stays deliverable and owed. Leaving
     Review no longer withdraws it on this path: any other exit from Review
     still does.
   - The worker answers by bringing the task back to Review with what they
     did, or by replying to the request. A reply brings the task straight
     back to Review from Ready or Active, so a worker busy on other work can
     answer without setting it aside. A reply to a hand-back still Blocked
     is refused: it comes back by itself. Re-entering Review answers the
     request and makes the next move Queen's.
2. **The hand-back's exit is a set-aside, not a restart.** As with
   Active to Ready (ADR 0270), the ticket and the Apiary's copy stay in
   progress and the task's evidence stays. A shared task stays with the
   worker who did it.
3. **Every pass moves out any Review still holding an owed hand-back.** The
   same function runs from the hand-back and from the coordination pass. This
   empties the six Reviews standing at the release, and any later one a path
   misses. Because no Review can then hold an owed hand-back, ADR 0303's
   word that a hand-back's wait ended is no longer needed. Its function, its
   delivery exception (PR #380) and their tests are deleted.
4. **Queen is reminded first, at half her limit.** When a review has been
   hers for an hour by day, her next review names it, and so does every
   review after until she moves it. Each line names the task, says how long
   it has been hers and when it goes to the operator, and the section says
   that only a move restarts the clock, not a message. At night the reminder
   comes at the end of the night, an hour before the limit: 07:00 for a
   night that ends then. It is not a message on the task: Swarm writes no
   task message to Queen, and the schema refuses one. Her reviews run on
   any change to her list and every 15 minutes while it holds work, so the
   reminder reaches her within 15 minutes of the half mark.
5. **Only a move restarts her clock on a review.** "Since" for a review takes
   its entry into Review, a worker's answer, a prerequisite's finish or a
   decision's answer, and nothing of hers short of moving it. Her messages
   and receipts no longer count. Drafts keep today's rule.

## Alternatives considered

- **Keep hand-backs in Review and label them.** This is the cheapest change.
  But the column would still mix the two, so neither the operator nor Swarm
  could read "Review" as "Queen's backlog".
- **Move a GO out of Review too.** A GO is answered within minutes in nearly
  every case (ADR 0254 measured 652 of 770). Taking it out of Review would
  make the worker pick the task up again to run one command, and one Active
  task per worker (ADR 0047) would set other work aside to do it. GOs stay as
  ADR 0254 made them. Their wait shows as the worker's.
- **A shorter limit instead of a reminder.** The limit is the operator's
  (ADR 0249, from the Queen scope spec). A reminder adds a step before it,
  without moving it.

## Consequences

- Review on the board is Queen's backlog. A task there with no GO or
  question outstanding is one she owes.
- A hand-back that waits on a release batch shows as Blocked on that
  batch's task. It comes back when the task completes, not when someone
  remembers.
- Queen hears about a late review an hour before the operator does. A word
  that moves nothing no longer buys her two more hours.
- Tool text that says "The task stays in Review" changes to say where it
  went.

## Risks this build must cover

- **Ready read as unstarted.** On 2026-09-01, moving a hand-back to Ready
  invalidated a valid evidence claim. That is why `return_review_in` stopped
  moving tasks. Evidence is now read from deployments and exemptions, not from
  state. Each reader that treats Ready as new work is checked, and has a test
  where it matters: the Jira transition, ready ordering, shared-pool
  holders, queued outcome deliveries and unstarted checks.
- **Review to Blocked is not a move today.** It is allowed only on the
  hand-back's path. A worker still cannot block a Review directly.
- **Live tasks.** The first pass after the release moves the standing
  hand-backs. Each gets an activity note naming this ADR.

## Evidence

Each test below was run with its change taken out, and failed at the
assertion named. The changes were then restored.

| Decision | Test | Change taken out | Failed at |
| --- | --- | --- | --- |
| 1, waits | `hand_back_waits::a_hand_back_that_waits_links_it_and_names_who_moves_it` | the move out of Review | state Review, expected Blocked |
| 1, work to do | `hand_back_waits::a_hand_back_with_work_to_do_goes_to_its_worker_and_comes_back_as_the_answer` | the move out of Review | state Review, expected Ready |
| 1, reply | the same test | the reply's move back to Review | state Ready, expected Review |
| 1, reply while waiting | `hand_back_waits::a_reply_to_a_hand_back_still_waiting_is_refused_and_moves_nothing` | the refusal | the reply was accepted |
| 1, comes back started | `hand_back_waits::a_hand_back_that_waits_links_it_and_names_who_moves_it` | a hand-back's block counted as started work (ADR 0298) | state Ready, expected Active |
| 2 | `jira::a_hand_back_leaves_its_ticket_where_it_was` | the set-aside's ticket skip | one ticket write to Ready, expected none |
| 3 | `hand_back_waits::the_pass_moves_a_hand_back_still_in_review_out_of_it` | the pass | moved 0, expected 1 |
| 4 | `queen_limits::queen_is_reminded_of_a_review_at_half_her_limit` | the hour before the limit | nothing named at the half mark |
| 4, wording | `coordination_delivery::a_review_names_the_reviews_near_queens_limit_and_is_silent_without_one` | the section | no section in the review |
| 5 | `queen_limits::a_review_queen_leaves_unmoved_is_in_needs_you_until_she_moves_it` | messages excluded from a review's clock | her message kept it off Needs you |

The Apiary's copy is skipped by the same flag as the ticket and has no test
of its own. Shared tasks needed no change: a task that has been in Review
counts as started, and started work stays with its worker (ADR 0282).
