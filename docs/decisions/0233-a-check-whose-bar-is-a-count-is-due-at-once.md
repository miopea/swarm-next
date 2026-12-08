# 0233 — A Check whose bar is a count is due at once

- Status: Accepted
- Date: 2026-12-08
- Decided by: the operator, in the second interview on 2026-12-08
  (`docs/specs/blocked-scheduled-and-checks.md`, decision 12). Asked whether
  a Check should be handed in before its window closes, they chose "Only
  when its bar is a count".
- Amends: ADR 0222, decision 3, and ADR 0232. A Check still waits for its
  deployment. The time it waits after that may now be none.
- Amended by: ADR 0235. The restatement is no longer the only way in early:
  a fail needs no line, and an operator's call cites their card.

## Context

A Check task comes back After its deployment, and a result handed in before
then is refused (ADR 0222). That suits a bar over a span of traffic, such as
"p90 under 10 min over the day". Its numbers do not exist until the day has
run.

It does not suit a bar read at one moment, such as "0 such tasks". That
count reads the same at the deployment as it does a day later. Its Check
still sat in Scheduled for the day, when the work it waited for could be
done at once.

The After line could not say otherwise. It took an hour to thirty days, and
the table enforced the same range. One open Check had a count for its bar
and a day for its After, and nothing could make it due sooner.

## Decision

1. **A Check line may say "at once".**
   - "After: at once from the <development|production> deployment" files a
     Check that is due when that deployment is recorded.
   - Until then it waits Blocked, like any Check. The coordination pass then
     hands it back Ready, within 30 seconds of the record.
   - It still names its deployment. These are refused, with the form:
     "After: at once" alone, "at once" with a time as well, and "once"
     without "at".
   - "0 hours" is still out of range. A count is said in words.
2. **An open Check whose bar is a count is handed in early by restating its
   After.** Its worker moves it to Review with its result and "After: at
   once from the <its> deployment".
   - The deployment must be recorded first. A fix is not read where it is
     not live.
   - It must be the deployment the Check was filed with. Naming another is
     refused, and the refusal names the right one.
   - It still quotes its bar as filed.
   - Swarm records it as if it had been filed at once: an After of 0, due at
     its deployment. The Check task notes that its worker restated it, and
     when it would otherwise have been due.
   - The refusal of an early hand-in says how to do this, and that it is
     only for a count.
3. **Schema 253 widens the After range** to 0, or an hour to thirty days. It
   is a rebuild of the table, and every row is kept.

## Rejected

- **One rule that finds count bars by reading them.** A bar is free text.
  "0 such tasks" and "fewer than 5 refusals an hour across the day" both
  carry numbers. No word list tells a count from a span without guessing,
  and a wrong guess hands in a span early.
- **A separate step to restate a Check before handing it in.** The worker
  who knows the bar is a count is the one handing it in. One move says both
  things, and the record shows both.
- **Correcting the open Check's row by hand.** It fixes one row, and leaves
  the next Check filed with a time and a count bar with no remedy.

## Consequences

- A worker can hand a Check in early by saying its bar is a count, and
  nothing checks that claim. It is on the record, though: the Check task's
  history says the After was restated, beside the bar it quotes.
- The Check line parser lives in swarm-domain, so this change moves the
  worker engine build id. Nothing in the engine reads a Check line, so the
  new engine build changes nothing a worker runs.
- The transition tool now teaches "at once", at tool surface revision 54.
  Its arguments did not change.

## Not proven

- Covered by tests in the domain and the store. Each test failed when its
  half of the change was taken out.
- Not yet seen live. The open answered-waits Check is to be handed in on
  this path after the reload that carries it.
