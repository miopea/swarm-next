# 0288 — The operator lifts an order on the board, and no card claims a lift

- Status: Accepted
- Date: 2026-12-13
- Decided by: the operator, on 2026-12-13. Their task asked for a Lift button
  on the board, and accepted either of two fixes for the cards: a card answer
  that really lifts the order, or a card that points at the board's Lift
  button. This builds the second.
- Amends:
  - ADR 0247: the board's orders band, left out there, is built here.
  - ADR 0250: the band shows what a "no spare workers" order does.

## Context

ADR 0247 gave the operator's orders their routes, a lift among them, and left
the board's orders band to a later change. That change never came. Nothing on
the board called the routes, so the operator could record an order by pressing
a card and could lift none.

On 2026-12-13 the operator wanted two spare workers started, and two orders in
force held them (ADR 0250). Queen asked on three cards. Each offered an answer
saying the orders were lifted: "I've lifted both, start them", "Lifted now,
try again" and "I lifted both on the board". The operator pressed the first
two. A press records the answer and nothing else, so both orders stayed in
force and the workers stayed asleep. The third card was withdrawn.

## Decision

**The board shows the orders and lifts them.** At the top of the board, above
Add work, a band lists each order in force: its words, when it ends, when it
was recorded, and what Swarm does about it when it has a kind. Each order has
a Lift button. One press sends the lift with the operator's credential, and
the order then shows as lifted, with the time. An order lifted in the last day
stays in the band, marked lifted. With nothing in force and nothing lifted in
the last day, there is no band. A refused lift says why and leaves the order
in force.

**No card claims a lift while an order is in force.** Swarm refuses a card
whose button or question option claims a lift: it says something was lifted
or is being lifted, or it starts with "lift". The refusal tells the asker that
an answer lifts nothing and that only the operator lifts an order, with its
Lift button in the band. It says to ask them to press it there, naming the
order by its words. An answer that waits for the operator's own lift, such as
"Refuse it until I lift the order", files as before. With no order in force
nothing is checked, since there is nothing a claim could mislead about.

**Queen is told where the button is.** Her orders list in every review says
the operator lifts an order with its Lift button in the orders band, that a
card's answer lifts nothing, and that she never offers an answer saying an
order was lifted.

## Consequences

- One press on the board ends an order. Swarm's next wake reads the orders in
  force, so a spare worker that order held is woken when nothing else holds it.
- The cards Swarm writes itself are not checked. None offers a lift.
- The rule reads words. A card could still word a false claim another way, and
  the refusal is not proof that none does. The band is what makes a real lift
  one press away.

## What it was weighed against

- **A Lift action on the card.** A press would then lift the order the card
  names. But it would put a second way to end an order on cards anyone can
  file, and each would need the operator's credential, as "Record this order"
  does. The board already has the route.
- **Telling Queen only.** Her text already said only the operator lifts an
  order, and she offered the claims anyway. A rule Swarm checks holds; a
  sentence does not.

## Removal condition

None while orders exist.

## Evidence

- `the operator lifts an order in force with one press, and the band shows it
  lifted` (web): one press sends one lift to the order's route, with the
  operator's credential, and the band then shows no order in force and the
  order lifted.
- `a refused lift keeps the order in force and says why` (web).
- `an_answer_that_says_lifted_claims_a_lift` (domain): the three answers from
  2026-12-13 claim a lift; the two that waited for the operator's lift do not.
- `a_card_cannot_offer_a_lift_while_an_order_is_in_force` (persistence): a
  claim is refused as a button and as a question's option while an order is in
  force, and files once the order is lifted. Removing the check fails it.
- `one_lift_press_on_the_board_frees_a_spare_worker_the_order_held` (API): a
  spare worker held only by an order is refused a wake, the board's one lift
  request succeeds, and the same wake is then allowed.
- Seen in the harness at 1280, 640 and 390 wide, with a press lifting one of
  two orders.
