# 0205 — Merged work nobody released raises a card to the operator

- Status: Accepted; amended by ADR 0230 (its answer covers every task it names),
  ADR 0280 (the card says what held work waits for) and ADR 0281 (Queen has a
  day instead of the hour in point 1, what she records holds the card off, and
  a recorded task takes it down)
- Date: 2026-12-06
- Decided by: the operator, on 2026-12-06, in three answers:
  - in chat, looking at many tasks in Awaiting release, they asked for a card
    to be raised to them rather than the work "sitting in silence";
  - on a card, "Should merged work ever release without a go?": they chose
    "No, the card is the floor";
  - on a card, "What should the card's buttons do?": they chose "Release it
    only".
- Amends:
  - ADR 0180, point 7. The row still never tells the operator, but an hour past
    the same threshold Swarm files the operator a card.
  - ADR 0181. A pending release card holds Queen's row for its whole release
    line, not only for the task it hangs off.

## Context

ADR 0180 tells Queen when merged work has waited past its threshold, and
reminds whoever releases it once. It never tells the operator: Queen decides.

On 2026-12-06 Queen's turns were starved, and her runs waited up to 84
minutes. 34 tasks sat in Awaiting release, the oldest for 159 hours, and the
operator saw none of it until they read the roster.

Nothing ships without a go. Merged work releases on Queen's go (ADR 0131,
ADR 0141) or the operator's. The operator kept it that way. They asked for a
floor: when the go does not come, they get a card instead of silence.

## Decision

1. **The same threshold, and one more hour.** A release line is due a card
   when its merged work has waited past ADR 0180's threshold by one more hour,
   on ADR 0181's clock:
   - 30 minutes after the merge when unfinished work waits on it, or past the
     repository's 90th percentile (a day while unmeasured);
   - the wait starts again at the operator's latest answer to a card linked to
     the task, so an answered card does not raise another at once.

   Queen's row and the releaser's reminder come at the threshold. The hour is
   theirs to release it first.
2. **One card per release line.** A release line is a workspace (ADR 0180),
   because one release carries every merged task in it. The card hangs off the
   task that has waited longest among those due. It names:
   - every merged task waiting in that line, longest first, five by name;
   - for each, its title, merge commit, how long it has waited, and the note
     written when it was parked, which is where what holds a release is
     recorded. With no note, it says nothing recorded holds it but a go;
   - merged work in the line whose own pending card already waits on the
     operator. That work is counted as carried by a release here, not named
     again (ADR 0181);
   - who releases it, and whether Queen named them;
   - which threshold it passed.

   Native work held for a store build is named from its park note. Swarm stores
   no fact that work waits for a store build, so it does not assume one.
3. **One button: Release it.** It is the operator's go for that release, as
   Queen's would be (ADR 0131). The card is filed for the worker who releases
   the line: they are its requesting worker, and every word on it is Swarm's,
   as in ADR 0130. So the operator's answer reaches them the ordinary way, and
   they read it with `swarm_list_decisions` as the operator's ruling. It covers
   the repository's own release script or deploy workflow. A production slot
   swap, a migration, or a change to production data still asks with its own
   command card.

   The card has no command, so it is never Queen's to grant (ADR 0158,
   ADR 0203). It is the operator's, counted in Needs you and pushed like any
   other card.

   It is not the releaser's question, so the roster does not show them
   waiting on the operator while it is pending. They are not blocked on it:
   Queen's go still releases the work.
4. **It holds Queen's row for the whole line.** While it is pending, no row is
   raised and no reminder sent for any merged work in that workspace, and a
   row already raised clears. One SQL rule decides this for the pass that
   raises a row and for the rule that keeps a row live. Queen's go still
   releases the work meanwhile.
5. **Only Swarm takes it down.** It goes when the task it hangs off leaves
   Awaiting release: released, moved back, removed, or parked again as a new
   stay. Swarm withdraws it in the coordinator pass, with a reason that says
   so. A worker or Queen asking to withdraw it is refused with
   `release_card_is_swarms`: the card is the operator's floor, and no agent
   takes it down early.
6. **A full inbox defers it.** When the Hive's pending decisions are at their
   limit, nothing is written, and the next pass files it.

## What this does not do

- It releases nothing and moves no task.
- It does not see CI on the merge or Queen's go. Neither is a stored fact.
- It has no Hold button. The operator chose "Release it only": the card stays
  until the work releases or Queen gives the go.
- It does not release merged work with no go at all, per repository or in a
  window. The operator chose the card as the floor.

## Consequences

- Schema 240: `release_wait_cards`, one row per card Swarm filed, naming its
  task, stay and workspace.
- `TaskStoreError::ReleaseCardIsSwarms`, served as 409
  `release_card_is_swarms`.
- Queen's brief says what the card is, that it holds her row, and that her go
  still releases the work.
- No domain, tool or engine change. The card reaches the releaser through the
  existing decision-answer delivery.

## Evidence

Persistence tests on a real SQLite store:

- the card is due an hour past each trigger, and not before;
- it is the operator's, filed for the releaser, with one Release it button
  and no command, and it names each waiting task with its park note;
- a named releaser is who the card is for, and the roster does not show them
  waiting on the operator;
- while it is pending, Queen's row for the line is neither live nor raised
  again, work merged into the line afterwards raises no row, and no second
  card is filed;
- it is withdrawn when its work completes or is parked again, once;
- neither the releaser nor Queen can withdraw it;
- Release it resolves as the operator's answer, and the wait starts again from
  it;
- work on another operator card is carried, not named;
- a full inbox writes nothing, and the next pass files it;
- a stay that moved on after the read files nothing.

Each piece removed in turn fails its test.

## Not proven

- No Hive has filed one yet. The first live check is merged work on this Hive
  past its threshold and the hour.
