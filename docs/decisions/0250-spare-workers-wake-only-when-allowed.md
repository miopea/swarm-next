# 0250 — Spare workers wake only when every condition allows

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, in the Queen scope interview of 2026-12-11
  (`docs/specs/queen-scope.md`, "Spare workers" and "Usage"), and in their
  answers of the same evening: main workers are "The oldest worker of each
  repository", and "no spare workers" is "An order with a kind". This ADR
  builds the third of that spec's parts.
- Builds on: ADR 0247 (recorded orders), ADR 0244 (a queue head past its
  limit is Queen's), ADR 0238 (the plan's usage reading), ADR 0198 (the
  workers of one repository share its work), ADR 0038 (a wake for assigned
  work).
- Amended by: ADR 0273. While a spare worker's wake is held, its repository's
  queue stays with the live worker and is not on Queen's list.

## Context

A repository can have several workers. Each one runs on the operator's plan,
and the operator decides how much of the plan they spend. The spec says:

- main workers always run;
- Queen may wake a sleeping worker of a repository when its queue's head is
  past its limit;
- two things stop her: an order from the operator in force, or the plan's
  weekly window at about 70% used;
- above about 85%, spare workers stand down;
- the operator can change both numbers.

Nothing in Swarm knew which workers were spare. No order bound anything
mechanically: an order's words reached Queen and nothing else. The operator's
standing order of 2026-12-11, "I do not want to wake any other workers until
we know our system is actually functioning", was therefore kept only as long
as Queen kept it.

Measured on this Hive on 2026-12-11 at about 21:25Z:
- 34 workers belong to a repository. 4 are spare by the rule below, in 3
  repositories, all asleep.
- The plan's weekly window was 81% used, read 18 seconds earlier, with 141
  hours until it resets.
- One order was in force, recorded by card, with no kind.

## Decision

1. **A repository's oldest worker is its main worker.** Every later worker of
   the same repository is spare. Workers are compared by when they were made,
   then by id. Only workers that count towards a repository (ADR 0198's
   rule: a live, non-ephemeral worker with no system role) are compared, so
   archiving the main worker makes the next one main. A worker with no
   repository, or alone on its repository, is main. Spare is read from the
   roster each time and is not stored.

2. **An order can carry a kind.** The one kind is `no_spare_workers`. A card
   filed with it says, on the card, what pressing it makes Swarm do. Queen's
   list of orders in force says it beside the order's words. An order with no
   kind binds Queen as before and nothing else. The board's record route and
   `swarm_file_order_card` take the kind. Schema 255 adds a `kind` column to
   orders and order cards; every order recorded before it has none.

3. **A spare worker is woken only when all three hold,** read in this order,
   so a refusal names the first one that holds it:
   - no order of the kind `no_spare_workers` is in force;
   - its repository's queue head has waited Ready two hours, the same limit
     after which the head is Queen's to move (ADR 0244);
   - a trusted reading of the plan's weekly window is under the run limit,
     70% unless the operator sets another.

   A reading is trusted when a worker's status line gave it within the last
   hour and its window has not reset since. No reading, an older one, or one
   whose window has reset holds a spare worker asleep. It is the operator's
   money, so an unknown answer is no.

   The rule is `spare_wake` in `swarm-domain/src/spare_workers.rs`. The store
   reads its facts; the API holds the usage reading and decides.

4. **The hold sits on both wakes Swarm and Queen make.**
   - Queen's start (`swarm_start_worker`, and the wake that follows her grant
     of a command card) is refused with the reason, under the lifecycle lock
     where the Night Watch policy is already checked again. A running worker
     is not woken, so nothing holds it.
   - A wake for assigned work (ADR 0038) of a held spare worker stays queued.
     Each pass hands the claim the held workers, and the claim passes them
     over, so a held wake never stands in front of one Swarm will make: a pass
     claims only one. The start checks the hold again under the lifecycle
     lock, for an order recorded since the claim.
   - Each held wake is recorded as a standing coordinator refusal,
     `spare_wake_held`, saying why and naming the main worker the work could
     go to. The pass that stops holding it clears it.

5. **Above the stand-down limit, resting spare workers stand down.** On each
   supervisor pass, after the usage reading is refreshed, a trusted reading
   above the stand-down limit (85% unless the operator sets another) stands
   down every running spare worker that holds no Active work. This uses the
   same operation as the operator's Stop button, and records why. It is read
   again for each worker just before it is stopped. An unknown reading stops
   nobody.

6. **The two numbers are the operator's.** `GET /api/v1/runtime/spare-workers`
   reads them, and `PUT` sets them with the operator's own credential, because
   raising them spends more of the plan. Each is a whole percent from 1 to
   100, and the run limit is at most the stand-down limit. Settings has a
   Spare workers card for them.

## Alternatives considered

- **Mark each spare worker by hand.** Rejected by the operator in favour of
  the oldest-is-main rule, which needs nothing kept up to date.
- **A Settings switch for "no spare workers".** Rejected by the operator: an
  order already has an end and shows on the board, and a switch would be a
  second way to say the same thing.
- **Hold the wake after the claim.** Rejected: a pass claims one wake, the
  oldest, so a held wake at the front would block every wake behind it for as
  long as the hold lasted.
- **Treat an unknown reading as under the limit.** Rejected: it would spend
  the operator's money on a number nobody has.

## Consequences

- With the operator's current order re-recorded with this kind, no spare
  worker wakes until they lift it. Until then, at today's 81%, the usage
  limit alone holds every spare wake.
- Queen's start of a spare worker can now be refused. Her tool description
  says when, and the refusal says why.
- Work assigned to a held spare worker waits with a visible reason instead of
  silently.
- The tool surface moves to revision 59: `swarm_file_order_card` takes `kind`.
  A session holding the older list cannot file a kinded order.
- Schema 255. The rule lives in `swarm-domain`, so the worker engine build
  moves too, though nothing in the engine changes. A reload applies all of it.

## Not addressed here

- **The operator's own Start button is not held.** The order is the
  operator's, and pressing Start is the operator acting on a worker directly.
  The operator can overturn this reading (`docs/09-open-questions.md`).
- **Autostart and the return after an engine update are not held.** Autostart
  is the operator's own "keep running" choice for a worker; no worker has it
  set. A return restores a worker an update stopped while it ran.
- **An order does not stand running spare workers down.** The ruling holds
  wakes. A running spare worker finishes its work.
- The board's orders band, still to come since ADR 0247, will show the kind
  when it lands.
- The other parts of the spec: the daily notices (part 4), Queen's authority
  (part 5) and her auto-mode rule (part 6).
