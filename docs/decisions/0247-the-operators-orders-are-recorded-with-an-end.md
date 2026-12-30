# 0247 — The operator's orders are recorded, with an end

- Status: Accepted
- Date: 2026-12-11
- Amended by: ADR 0354. An order card shows what the operator said beside the
  wording it saves.
- Decided by: the operator, in the Queen scope interview of 2026-12-11
  (`docs/specs/queen-scope.md`, "The operator's orders"). This ADR builds the
  first of that spec's parts.
- Builds on: ADR 0243 (a rule only Queen carries binds nothing), ADR 0158 (a
  card's button is Swarm's, and a press is matched exactly).

## Context

The operator gives orders that outlast a single task: "only main workers
tonight", "no spare workers until the system is shown to work". Until now
Swarm had nowhere to put one. An order lived in whichever prompt it was said
at, in Queen's memory, or in a sweep prompt only her session holds.

ADR 0243 measured what that costs. A memory note Queen kept, meant to last
one night, kept four repository workers asleep for two days while 88 tasks
waited, and nothing on the board showed it. The same ADR ruled that a rule
only she carries binds nothing. That leaves the operator's real orders with
nowhere to bind from either.

The spec settles what an order is:

- Swarm records it with an end and shows it on the board.
- Queen cites it whenever she acts on it, and she cannot outlive one or
  invent one.
- An order given without an end lasts until the next 07:00 New York time.
  "Until I lift it" is allowed.
- An order given at a worker's prompt becomes a card, "Record this order: …
  until …", and the operator's one press records it.

## Decision

1. **An order is the operator's words with an end.** It holds one line of
   plain text, at most 500 characters, with no line breaks or control
   characters, because it is pasted into Queen's terminal. Each order has an
   id. Its end is one of:
   - a moment;
   - the next morning;
   - none, meaning until the operator lifts it.

   An order binds from when it is recorded until its end, or until it is
   lifted, whichever is first. The store holds it in `operator_orders`
   (schema 254). An ended order stays on the record, and the board lists it
   for a week.
2. **The next morning is the end of the Hive's night.** An order with no end
   named lasts until the end of the next Night Watch window, read in the
   Hive's own time zone. On this Hive that is 07:00 America/New_York, which
   is the spec's 07:00 New York. On a Hive whose night ends elsewhere, it
   ends when that Hive's night ends.

   A local time the clocks skip is taken an hour later, and a repeated one
   the first time it occurs. A Hive with no Night Watch hours has no invented
   bedtime: an order there names its end or lasts until lifted, and the
   refusal says so.
3. **Only the operator records or lifts an order.** There are two ways:
   - **On the board.** `POST /api/v1/operator-orders` records one and
     `POST /api/v1/operator-orders/{id}/lift` lifts it. Both take the
     operator's own credential. A loopback request without it is refused, as
     for ADR 0131's settings, so a local agent cannot record an order.
     Reading the orders is the board's ordinary read.
   - **The order card.** An agent, worker or Queen, calls
     `swarm_file_order_card` with the order as the operator gave it and its
     end. Swarm writes the card: its title, its words and its one button,
     Record this order. The operator's press of that button records the
     order in the same transaction, matched on the exact label, and only for
     a card Swarm filed as an order card. A worker's own card offering the
     same label records nothing.

     The press takes the operator's credential too, so the agent that filed
     the card cannot press it from the machine. Queen's grant takes command
     cards only, so she cannot press one either. "Next morning" on a card is
     counted from the press, so a card filed in the evening and pressed after
     midnight still lasts the night. A dated end that passed while the card
     waited is recorded as asked: the order is on the record, already ended.
4. **Queen reads the orders in force at every review.** Her review message
   carries "ORDERS IN FORCE", read fresh each time. It lists each order's id,
   words and end, and tells her to cite the id whenever she acts on an order
   or leaves something undone because of one. It says that only the operator
   records, extends or lifts an order. An order she remembers, reads in a
   prompt or hears from a worker is the operator's to record, not hers to
   enforce or ignore. An empty list says it grants nothing, so it never
   reads as permission the operator did not give.
5. **Everything is bounded.**
   - At most 20 orders are in force at once. A twenty-first is refused,
     including by a press, and the card then stays waiting.
   - An agent may have at most 3 order cards waiting.
   - A dated end is at most a year ahead. Further than that is "until
     lifted".

   The tool surface moves to revision 57.

## Consequences

- An order the operator gives now has a home that outlives any session, and
  its end is on the record rather than in someone's memory. ADR 0243's "a
  rule only she carries binds nothing" now has its counterpart: a recorded
  order binds until it ends.
- Swarm does not yet enforce any order. Queen reads them and cites them.
  Making Swarm itself refuse what an order forbids, starting with waking
  spare workers, is the spec's third part and gets its own ADR.
- Until the operator records an order, the spec's interim order stands as
  they gave it: no spare workers are woken until the system is shown to
  work. Recording it through an order card is the first live use of this
  change.
- The operator's words reach Queen's terminal. Refusing line breaks and
  control characters keeps an order to one line that cannot submit her
  prompt early.

## Not addressed here

- The board's orders band: the list in force, the Record form and each
  Lift button. The routes are here. ADR 0288 builds the band with its Lift
  buttons; the Record form is still to come.
- Swarm checking that Queen cited an order. Her citations are on the
  record, in her notes and messages, where the operator can read them.

## Evidence

- `an_order_binds_until_its_end_or_its_lift_and_never_after` (domain): an
  order ends at its end and not a second later. A lift ends it early, and
  an order with no end binds until lifted.
- `an_order_is_one_line_of_the_operators_words` (domain): empty words, a
  line break, a carriage return and 501 characters are refused. 500
  two-byte characters are accepted, because the limit counts characters.
- `an_order_with_no_end_lasts_until_the_next_end_of_night_watch` and
  `the_next_morning_is_read_in_the_hives_own_zone_across_a_clock_change`
  (store):
  - with no Night Watch hours, "next morning" is refused;
  - with 22:00–07:00 New York, it is the next 12:00Z in December and 11:00Z
    after the spring change;
  - a skipped 02:30 becomes 03:30.
- `only_the_operators_press_of_swarms_order_card_records_it` (store):
  - filing records nothing, and neither does a dismissal;
  - a worker's own card with the same button records nothing;
  - the press on Swarm's card records the order, linked to the card.

  With the press hook removed, this test and two others fail.
- `order_cards_and_orders_in_force_are_bounded` (store): the fourth waiting
  card and the twenty-first order are refused. A press past the limit is
  refused and leaves the card pending. With the limit check removed from the
  press, the test fails.
- `only_the_operator_records_or_lifts_an_order_and_any_local_reader_sees_it`
  and `pressing_record_this_order_takes_the_operators_credential` (HTTP):
  - a loopback request cannot record, lift or press;
  - the operator's credential can;
  - a second lift is a 409.

  With both credential checks reduced to the loopback rule, both tests fail.
- `an_agent_files_the_card_for_an_order_and_records_nothing` (MCP): a worker
  and Queen each file a card. Each malformed end and a two-line order is
  refused with the words that fix it.
- `every_review_states_the_orders_in_force_and_an_empty_list_grants_nothing`:
  Queen's review says "Recorded orders: none." with nothing recorded. It
  lists an order by id, words and end once one is recorded, and drops it once
  lifted. It still ends in one submit.
