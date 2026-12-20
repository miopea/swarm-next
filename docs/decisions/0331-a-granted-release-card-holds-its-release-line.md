# ADR 0331: A granted release card holds its release line

Status: Accepted, 2026-12-20. Builds on ADR 0180 (merged work waiting for a
release), ADR 0252 (a spare worker's releases go to the main worker) and ADR
0296 (a card that can still run).

While a granted command card on merged work can still run, Swarm treats that
repository's release as in hand. It does not remind whoever releases the work,
and it does not nudge them while they rest.

## The main worker was told twice to release what it could not

A spare worker merged two of its tasks and filed one card to release them.
Queen granted it. The worker was awake and about to run it, waiting only for a
CI re-run on main.

The main worker releases a spare's work (ADR 0252), so Swarm sent it two
messages, each saying nothing recorded held the release:
- the resting nudge, after five minutes with nothing Active;
- the ADR 0180 reminder, 21 minutes later.

A grant runs only in the session that asked for it, so the main worker could do
nothing. It spent two turns telling Queen so, and could have filed a second card
for the same release.

Both paths count a card only while it is pending. A granted card that has not
run yet holds nothing in either.

## What holds now

`granted_card_holds_release!` holds the release of a task in Awaiting release
while a command card exists that:
- was granted less than a day ago. A day is `COMMAND_RUN_WINDOW_SECONDS`, how
  long Swarm watches a run;
- sits on work that waits in Awaiting release, either this task or one whose
  card a worker of this task's repository filed;
- can still run, or has run and is not yet read back. This is ADR 0296's
  `card_still_to_run!`, so a grant left in an ended session holds nothing.

One release ships everything merged on the repository's main, so one card holds
the whole line, not only the task it was filed on.

Both the resting nudge and the reminder read this. While it holds, Queen's row
for that merged work is not raised either, because the row and the reminder are
raised together. A card that is still pending already holds both.

The hold ends when the release has run and its worker has noted or moved the
card's task. If the release shipped, the tag closes the tasks. If it failed, the
reminder and the nudge come back.

## ADR 0252 is unchanged

The main worker still releases a spare's work, and is still the one reminded
when nothing holds it. ADR 0252 said the substitution does not depend on whether
the spare worker is held. That is about who receives a card the operator will
answer, and this does not touch it. It only adds a recorded hold.

## Not chosen

- **Send the reminder to the worker holding the grant.** It already knows, and
  its card is the release.
- **Count only the card's own task.** The nudge counts every task the main
  worker releases, so it would still have gone out for the sibling.
- **No age limit.** A worker session can last days. A grant nobody spent would
  then silence a repository's reminders until the session ended.

## Consequences

- A granted card on parked work that is not a release, such as a data fix, also
  holds the line, for at most a day or until it is read back. The grant still
  shows that a worker is about to act on that repository.
- The operator's "Release it" card (ADR 0281) is unchanged. It follows Queen's
  go and her record of what holds the work, not this.

**Validation.**
- `a_granted_release_card_that_can_still_run_holds_the_spares_whole_release_line`
  covers the reminder and Queen's row. A refused card holds nothing, and neither
  does a grant a day old. A granted one holds both of the spare's tasks. Once
  the card has run and been read back, the main worker gets one reminder for the
  line.
- `a_spares_granted_release_card_holds_the_main_workers_release_nudge` covers
  the resting nudge in the same three states.
- Removing each guard in turn fails at least one of these tests: the
  reminder's arm, the nudge's clause, the repository match, the day, and the
  card that can still run.
