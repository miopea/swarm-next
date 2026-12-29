# 0347 — A ticket is done when its fix is live

- Status: Accepted
- Date: 2026-12-29
- Decided by: the operator, shown a card offering "Post reply and resolve" beside
  a reply that said the fix was not in place yet: "until we're deployed nothing
  is done". They approved the four steps below.
- Amends: ADR 0120 (when a resolution is offered), ADR 0177 (what the reply's
  card offers) and ADR 0227 (what a Split line is for).

## Context

A worker investigated a support ticket, found the cause and filed the fix as
tasks of its own. Its task had built nothing, so it closed seconds after its
handoff, and a closed task offers to resolve its ticket. Nothing linked the fix
to the ticket, so nobody would have told the requester once it was live.

The release step had the opposite gap, which ADR 0120 recorded: it closed a
ticket's own task without telling the ticket, so its resolution was never
offered at all.

## Decision

1. **The work a ticket led to is linked to its task,** as split links. They are
   the tasks its handoff named, open tasks filed since that name the ticket or
   its task, and what any of those were split into. A task that answers another
   ticket belongs to that one.
2. **While any of it is open, the ticket cannot be resolved from Swarm.** Merged
   and waiting for a release is open. The reply can still be posted, and its card
   lists the open tasks. The operator completing the task themselves is still
   their word that it is done.
3. **When the last of it closes, Swarm drafts a second reply** from the ticket,
   the earlier reply and each task's report, and the card offers to post it and
   resolve. The operator posts it. After three failed tries, or ten minutes, the
   ticket is offered without one.
4. **A project that resolves tickets by itself waits too,** and then resolves
   without asking and without a reply, as before.
5. **A release that closes a ticket's task resolves or offers its ticket** like
   any other completion.

## Consequences

- Naming a ticket in an unrelated open task holds it. The card shows which task.
- Finished work with no deployment counts as live: a task that built code only
  finishes once it is released.
- Queen may not post a "done" reply while the fix is open.
- No schema change.
