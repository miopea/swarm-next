# 0294 — A card run is over when its call comes back

- Status: Accepted; amended by ADR 0306 (a card run in the background is
  over when its task ends)
- Date: 2026-12-13
- Decided by: Swarm Next, on a task filed after a worker read the card runs
  list and found none of them over. No operator ruling was asked. The
  operator's rule from ADR 0289 stands; this changes how Swarm learns that a
  run has ended.
- Amends: ADR 0289, when a run counts as over.

## Context

ADR 0289 lists each command card's run to the workers of its repository. A
run counted as over only once Swarm saw its worker resting with nothing in
the background, or once its session ended. ADR 0289 set aside learning the
end from the worker's own hook, for two reasons. It changes the worker
engine. And a command moved to the background returns its call while it
still runs, so that run would read as over.

One worker read the list 30 seconds after the reload that shipped it. All
of its runs, about 35, were still listed as possibly running, because no
pass had looked yet. That reading said nothing about the rule. What the
database shows since then does:

- By 18:59Z on 2026-12-13, 103 of the 104 runs of the last day were settled.
  The ones from before the reload were settled too: 35 when Swarm saw their
  sessions had ended, and the rest at their workers' first rests, between
  18:05Z and 18:17Z.
- The 8 runs that started after the reload were settled 4 to 23 minutes
  after they started, a median of 10.6 minutes. Their workers were carrying
  on in the same turn. During those minutes, a peer about to run its own
  write read the run as possibly still running.

The background case can now be told apart. When a Bash call returns, its
result names a background task when the command was moved to one, by the
worker, by a timeout or by Claude.

## Decision

1. **The grant names the card.** When Swarm spends a command card's grant,
   its answer names that card. The engine passes the card on to the grant mod.
2. **The mod says when the call came back with its command ended.** Two cases
   count: the call's result names no background task, or the call ended in
   an error. The mod then tells Swarm through the engine's new
   `provider-run-over` command.
3. **Swarm records the run over at that moment.** Only the worker that ran
   the card can say so, only for a run that is still open, and never for a
   moment before the run started.
4. **Everything else keeps ADR 0289's rule.** That covers a call moved to the
   background, a call whose result the mod cannot read, a merge card, which
   the merge check spends, and a worker whose engine is older than this
   change. Those runs are over at the worker's next rest with nothing in the
   background, or when the session ends.
5. **The note on the list says which is which.**

## Consequences

- A run that finished in the foreground is listed as over within seconds,
  while its worker works on.
- The change is in the worker engine. It applies to a worker once the engine
  update has installed and that worker has restarted. Until then, the list
  behaves as before.
- The list can still say "may still be running" for a run that has ended. It
  never says "over" for a run Swarm can see still going.

## Not done

- A command that runs in the background is still seen over only at a rest.
  Its end comes as a notification in a later turn, which the mod does not
  watch.
- A script that detaches from its shell, as in ADR 0289.

## Evidence

- `a_card_run_is_over_when_its_worker_says_its_command_came_back` (store):
  only its own worker, never before it started, and only once.
- `a_card_run_is_over_when_its_call_comes_back_while_its_worker_works_on`
  (API): the grant names the run, a peer cannot end it, and the worker's own
  report ends it with no rest seen.
- `a_cards_grant_names_its_run_and_its_end_is_told_to_swarm` (engine): only
  an id passes through, and the report reaches the new endpoint.
- `the_grant_mod_tells_swarm_when_a_card_call_comes_back`: the real mod, in
  node. An ended, failed or interrupted call tells Swarm. A call sent to the
  background, one withheld by another hook, a grant that was no card's, and
  no grant at all tell nothing.
- The mod type-checks in strict mode against the engine's types.
- **Not proven:** no worker on this Hive runs the new engine yet.
