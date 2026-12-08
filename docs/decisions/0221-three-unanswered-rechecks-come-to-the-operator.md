# 0221 — Three unanswered Rechecks come to the operator

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in an interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decision 7). They chose
  "after 3 rechecks" for when a silence off the board becomes theirs.

## Context

A wait on someone off the board (ADR 0119, kind `outside`) comes back by
itself at its Recheck time. The worker looks, finds no answer, and blocks
again with a new Recheck. Nothing counted those returns. A vendor, a
reviewer or a carrier could stay silent for weeks while the task cycled
between Blocked and its worker, and the operator, who is the one person
able to chase them, never heard about it. ADR 0219 gave these waits their
own tab, Waiting on others, which shows who and when, but not for how long
nobody has answered.

## Decision

1. **A Recheck is unanswered when the worker blocks again on the same party
   and the same need.** The two are compared after folding case, collapsing
   spacing and dropping a closing full stop. Any other change is a different
   wait and starts the count again.

   Exact, not fuzzy, on purpose. On this Hive, 46 of 145 consecutive
   re-blocks on the same party kept the need word for word. The other 99
   changed it because the work moved: a new measurement window, the next
   step of a runbook, a narrower question. Treating those as silence would
   raise items on work that is progressing.

2. **The third raises one Needs you item**, on the block that made it. It
   says who has not answered, what for, in how many Rechecks, and how long
   since the first of those blocks. It appears on the operator wait card
   beside operator actions, and counts in the badge as one of them does.

3. **Each later block of the same wait carries it**, with its count going
   up, until the operator clears it. While the task is back with its worker
   for a Recheck the item is not listed, since the worker, not the operator,
   is the one looking.

4. **Done says "I chased them".** The item clears, the history says so, and
   the task keeps waiting for its next Recheck. The count starts again from
   that block: its Recheck came after Done, so it counts as the first.

5. **An answer is what the party said.** The item clears with the answer
   kept on it, and the task comes back to its worker now, with the answer in
   the note it returns with, as an answered operator action does (ADR 0196).

6. **The item goes when the task leaves the wait**: another wait, another
   state, or removal. It is listed only while its task is Blocked on the
   block that carries it.

7. **Stored apart from the wait.** Schema 248 adds `silent_rechecks`, one row
   per block that carries an item, keyed to that block's wait and deleted
   with it. `task_waits` keeps its own rules: `done_at` and `answer` stay
   reserved to operator actions and Queen. The table starts empty. A run
   already under way counts from its next block, which reads the waits
   before it, so on this Hive one task, two unanswered Rechecks in, raises
   its item on its next identical block.

## Consequences

- The operator learns of a silence once, with what they need to chase it,
  and is not asked again until three more Rechecks find nothing after Done.
- A worker that rewords the need each time keeps the item from rising. That
  is the price of not alarming on moving work.
- The item is not pushed to the operator's devices, because no operator
  wait is: the push feed (`needs_you_subjects`) lists every other Needs you
  source but not these, while the badge counts them. That gap predates this
  decision and covers operator actions too; closing it is a separate change.

## Not done

- Pushing operator waits, silent or not (see above).
- Waits on Queen, on a task or on a date. Only a party off the board can be
  silent in this sense; the others have an owner on the board or a date.
