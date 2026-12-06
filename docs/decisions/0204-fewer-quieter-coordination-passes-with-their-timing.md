# 0204 — Fewer, quieter coordination passes, with their timing

- Status: Accepted
- Date: 2026-12-06
- Decided by: the operator, on 2026-12-06, in the performance deep dive. Asked
  which changes to build, they chose "Fewer, quieter passes" with the others.
- Amends:
  - ADR 0016. Decision answers and clarification questions follow its rule for
    briefings: claiming one and handing it back after a hold publish nothing.
  - ADR 0138. A call that may have changed something still has delivery
    attempted before it is answered. It no longer runs a pass of its own when
    a pass that began after its change has already finished.
  - ADR 0140. The supervisor's interval counts from the end of its last pass,
    and a pass it is woken for runs no sooner than five seconds after the last.
  - ADR 0063. Server timing of coordination passes joins the browser timings
    in the dogfood panel.

## Context

Measured read-only on this Hive on 2026-12-06, under 16 live sessions:

- Coordination ran back to back. Over 15 minutes, the gaps between passes
  were p10 1.0 s, p50 3.7 s and p90 19.9 s, against the supervisor's
  30-second interval. Passes come from three places:
  - the supervisor's tick;
  - the end of each pacing cooldown (ADR 0140), staggered across sessions;
  - every call that may have changed something (ADR 0016, ADR 0138), about
    230 recorded writes an hour.
- `decisions_changed` fired 143 to 813 times an hour, against 10 to 25
  decisions created or resolved. Every pass claimed an answer held behind a
  busy worker and handed it back, and each step published. Each event makes
  every open page reload the roster, sessions, workers, board and decisions.
- The log carried about 1,100 hold lines an hour: "task outcome is held" 399,
  "decision delivery is held" 310, "Queen automation is held" 280, "waiting
  for a fresh resting prompt" 107. Each repeated the same hold on every pass.
- Swarm recorded no timing for a pass, so its cost could only be inferred.

## Decision

1. **A call's delivery pass stands down when a later pass has covered it.**
   A caller takes a ticket after its change commits, then waits for the
   delivery lock. If a pass that began after the ticket has run to its end, it
   read the store after the change, so the caller returns. A pass that stopped
   early covers nobody. Calls queued behind one pass share the next. Nothing
   waits on a timer, and a lone call still runs its own pass.
2. **The supervisor paces itself.** Its 30-second interval restarts at the end
   of every pass, whatever ran it. A pass it is woken for, by a clarification
   or a cooldown's end, waits until five seconds after the last one. The wake
   is not lost: the pass reads everything due.
3. **A hold is logged once per reason.** Each held delivery is logged when it
   starts being held and when its reason changes. A delivery that goes clears
   its record. The record keeps at most 512 subjects and forgets them all when
   full, so a hold still waiting is logged once more.
4. **A held answer or question publishes nothing.** As for briefings (ADR
   0016), claiming a decision's answer or a clarification for one write and
   handing it back after a hold change nothing a page shows. Delivery, a failed
   attempt, uncertainty and crash recovery each still publish. A page that
   happens to reload during the claim may show "Sending now" until the next
   event, as a briefing's page already can.
5. **Passes are timed.** Each supervisor pass is recorded under why it ran
   (tick, wakeup or deadline), and each delivery after a change as ran or
   covered. The last 2,048 passes are kept in memory, and
   `GET /api/v1/runtime/coordination-passes` summarises the last hour by kind:
   - passes that ran;
   - passes covered by a later one;
   - nearest-rank p50 and p90, the maximum, and the total time.
   The dogfood panel shows them. A restart starts the record empty, and the
   panel says so rather than reading it as quiet.

## Consequences

- Fewer passes under load, and fewer log lines and page reloads, with no
  delivery waiting on a timer that it did not wait on before, except a woken
  supervisor pass, by at most five seconds.
- The cost of a pass is now measured rather than inferred. If supervisor
  passes woken by cooldowns dominate, the next step is to have a cooldown's
  end run only the delivery, not the whole supervision. That is not done here.
- No schema change, no domain change, and no change to the worker engine.
- Measured after release, over an hour at comparable load:
  - `decisions_changed` near the number of decisions created, resolved,
    delivered or failed;
  - hold lines near the number of distinct holds;
  - pass timings visible by kind in the dogfood panel.
  It is wrong if `decisions_changed` stays in the hundreds an hour, or the
  supervisor's passes stay seconds apart.
