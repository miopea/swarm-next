# 0348 — Any worker can change a draft that waits

- Status: Accepted
- Date: 2026-12-29
- Asked for by: the operator: "You don't seem to be able to update emails or Jira
  tickets. Let's build it so you can. Otherwise, I have to just dismiss it, and
  then you issue a new one."
- Amends: ADR 0177 and ADR 0336, where only a draft's author could replace it.

## Context

The operator asks whichever worker they are talking to. That worker could change
only its own outgoing drafts and the Jira replies of its own tasks, and nobody
could replace a waiting email reply: the second one was refused.

## Decision

1. **A draft that waits in Needs you can be changed in place by any worker** the
   operator asks, with the tool that wrote it. The first draft of a task's reply
   is still its own worker's to write.
2. **Workers can read every waiting draft**, with its words, in
   `swarm_list_outgoing_drafts`.
3. **The press is unchanged.** Nothing goes out without it, and a draft that is
   being sent cannot be changed.
4. **Switchboard drafts stay with their author**, because what may go there is
   checked against who wrote it.

## Consequences

- An outgoing draft or Jira reply now names the worker that changed it last, and
  that worker is the one that can read what became of an outgoing one.
- What the operator was typing in an open outgoing or Jira card is replaced by
  the new draft. An email reply open for editing keeps what they typed.
- What was already sent or posted is not changed by any of this.
- No schema change.
