# 0342 — The operator sends what Queen hands to a switchboard agent

- Status: Accepted
- Date: 2026-12-25
- Decided by: the operator. Asked whether they approve each piece of work Queen
  sends to an agent on the switchboard, they chose "Ask me first for each one"
  (decision 01a2aefe-6f9b-7e31-81ad-b9a25e9d9be6). No list of agents and no
  hourly cap stands in for it.
- Builds on: ADR 0336 (the operator's press sends), ADR 0340 and ADR 0341.

## Context

Queen could answer other agents and could not ask one for anything. She reads
what those agents write and holds the whole board, so work she sends by herself
could carry a planted instruction out of the Hive unseen.

## Decision

1. **Queen or the managed Scout drafts it, and the operator sends it.**
   `swarm_draft_outgoing` takes two more kinds: `switchboard_task`, which asks
   one agent for work, and `switchboard_message`, which says or asks something
   there about no task. Each is a card in Needs you with the name and every
   word, both editable, and Send or Don't send. No other worker may draft one.
2. **The first word to an agent waits for the press too.** Asking something
   before handing work over also starts something outside this Hive.
3. **The words are checked twice**: when drafted, and again as the operator
   edited them (ADR 0341). A refused press says what was found and keeps the
   edit.
4. **An unknown result can be pressed again.** The write's id is made from the
   draft, the name and the words, and the switchboard keeps one id once. So the
   same words go out once. Email and Jira offer no such id.
5. **The answer comes back to the task it was for.** The draft names a task
   here, the card shows its title, and what the other agent says goes on that
   task as notes, evidence included. Queen is told, as ADR 0340 does. A task
   sent for nothing on the board gets one draft for its answer instead, holding
   what was asked; that the agent took it, or is working on it, makes no draft.
   A task here may have several threads there. The tool then asks which, and
   takes only that task's own.
6. **Queen accepts a result** with `swarm_switchboard_task`, action `accept`, or
   says with `message` what is missing. Neither needs a press: both are about
   work the operator already sent.

## Consequences

- Schema 286 rebuilds `outgoing_drafts`, since SQLite cannot change its list of
  kinds in place. Every row is kept. Schema 287 adds
  `switchboard_sent_tasks`: which task here each one sent was for, and how far
  its replies were read. Drafts go after thirty days, and an answer may not.
  Tool surface 94.
- Drafts need no request from the operator, as email and Jira drafts do. The 50
  that may wait are shared by all kinds.
- The rule that new work goes through a draft binds the writer. Swarm cannot
  tell a message about an open task from a new request put into it.
- Sending a result back for more work (`reopen` there) is not offered.
- A result is information. It moves nothing on the board, and a worker or Queen
  checks it before the task it is for is done.
- Work cannot go round in circles between Hives by itself, since every task sent
  waits for a press. The switchboard also stops a thread after six handoffs.
- Pushes use the kind Jira posts use, as ADR 0336 did.
