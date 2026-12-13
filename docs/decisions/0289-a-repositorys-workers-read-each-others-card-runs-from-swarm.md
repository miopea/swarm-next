# 0289 — A repository's workers read each other's card runs from Swarm

- Status: Accepted; amended by ADR 0294 (a run is over when its call comes
  back with its command ended)
- Date: 2026-12-13
- Decided by: the operator, on 2026-12-13. Watching three workers share one
  repository, they said a rule that has each worker wait for the others'
  replies "leaves each relying on the others".
- Amends: ADR 0129. A spent grant is now also the start of a run Swarm
  watches.

## Context

Workers that share a repository also share its production. Before running a
command card that writes there, the workers of one repository agreed among
themselves to wait until every other worker said directly that no write of
theirs was running. Each proves its own write by reading production before and
after, and another write in that window spoils the reading. Separate checkouts
do not separate production.

The rule depends on replies a worker may not be able to give. Swarm delivers a
message to a busy worker only when its turn ends, and a sleeping worker never
answers. On 2026-12-13 one worker held a granted card for 9 minutes while
another ran its own write in one long turn. Two messages to that busy worker
waited undelivered for about 20 minutes.

Swarm already knew when each card's command started. A grant is spent as its
command starts, and the spend is recorded with the session (ADR 0129).
Nothing recorded the end. The end of the tool call is not the end of the run,
because a command can be moved to the background mid-run and its call then
returns while the command goes on.

## Decision

**A spent grant is a run, and Swarm records when it saw the run over.** Each
supervisor pass looks at every live worker. A run counts as over when that look
finds its worker resting with nothing in the background, the test the worker
engine update uses before it stops a worker. Only a look taken after the run
started counts: the pass notes the time before it looks, and only a run that
started before then can be judged by that look. The time recorded is when the
look ended, so it is never earlier than the run's real end. A run also ends when the session it ran in
ends.

**A worker reads its repository's runs when it reads a command card.** Reading
a command card with `swarm_list_decisions` and its id also returns the card
runs of the last day by the workers of the reader's repository, the reader's
own included. They come in two lists: runs Swarm has not seen over, and runs
it saw over in the last hour, each with its worker, task, start and the time
it was seen over. A worker about to run its card reads that list instead of
asking the others.

## Consequences

- No worker waits for another's reply to learn whether a card of theirs is
  running. A sleeping worker's runs ended with its session.
- A run counts as possibly running until its worker rests. That is longer
  than the command, when the worker carries on in the same turn. The list errs
  towards "may still be running", never towards "over".
- The read is on the decision read, which every worker session already has,
  so no session needs a restart to use it. A new tool would have been out of
  reach of every running session until it restarted.

## What it does not cover

- A write run any other way than a command card, such as one a worker's own
  permissions allow. The list says it holds card runs only.
- A script that detaches itself from its shell, which outlives a worker that
  rests with nothing in the background.
- Holding one worker's card while another's runs. Swarm reports; the workers'
  own rule decides.

## What it was weighed against

- **Reporting the end from the worker's permission hook**, when the tool call
  returns. That would be sooner, but it changes the worker engine, and a
  command moved to the background would read as over while it still ran.
- **A tool of its own.** Every running session lists its tools once, so a new
  tool would have been out of reach until each session restarted.
- **Holding a second card while one runs.** That would end the waiting, but it
  is a rule for every repository. Nobody asked for it, and the workers' own
  rule already holds.

## Removal condition

When the worker engine reports a granted command's own end, including one in
the background, that end replaces the resting look.
