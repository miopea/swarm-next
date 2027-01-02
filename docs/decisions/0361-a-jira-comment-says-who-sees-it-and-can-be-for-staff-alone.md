# 0361 — A Jira comment says who sees it, and can be for staff alone

- Status: Accepted; amended by ADR 0364, which ends the exception in decision 2
  and holds every project to it
- Date: 2027-01-01
- Decided by: the operator, in the Swarm Next worker's terminal, 2027-01-01,
  after words meant for staff reached the person who had raised a ticket: "it
  posted without approval causing confusion and there is no way to add an
  internal response on the jira system". They had answered a card that asked
  whether to give staff the steps in Jira and did not say the requester would
  read them. Queen then posted the words.
- Amends: ADR 0177 and ADR 0336, whose comments said nothing about who reads
  them. Who may post, and the operator's press, stand.

## What Jira does

Read from real tickets on 2027-01-01:

- In a service desk project, an ordinary comment is shown to the person who
  raised the ticket. Every comment Swarm posted was an ordinary one.
- A staff-only note there carries the property `sd.public.comment` with
  `internal: true`, and reads back with `jsdPublic: false`.
- Other projects have no staff-only notes. Their comments also read back
  `jsdPublic: true`, so that field alone cannot say whether a requester sees a
  comment. The project's type can.

## Decision

1. **Swarm reads who sees a comment from the ticket's own project**, each time,
   because a ticket can move.
2. **Only the operator posts what the requester reads.** On a service desk
   ticket an agent posts staff-only notes and nothing else, and the same holds
   when Swarm cannot check. Words for the requester are drafted, and the
   operator's press on that draft posts them. An answer to a decision card is
   not that press. One exception stands, which the operator turned on: Queen's
   plain facts under ADR 0258. Every answer says who sees the comment.
3. **The operator sees it before they post**: on a drafted reply, a drafted
   comment and a task's Jira discussion. Where Jira has staff-only notes, each
   offers one. If Swarm cannot check, the page says to assume the person
   who raised the ticket sees it.
4. **A staff-only note is never posted as an ordinary comment.** Swarm checks
   the project again right before posting, and refuses where there are no such
   notes. If Jira's answer does not say the note was kept to staff, Swarm says
   the requester may see it. It does not delete the note.
5. **A staff-only note is not a reply.** The card that asks to resolve a ticket
   does not show one as the last reply, posting one does not resolve a ticket
   the operator holds, and the next reply Claude writes is not given its words.
   Comments read from Jira are marked.
6. **The history names who wrote a comment.** An agent's was recorded as the
   operator's.

## Consequences

- Schema 290 adds `staff_only` to the comment queue. Tool surface 101.
- A comment on a service desk ticket costs one more read of Jira, and a
  staff-only one two.
- People who work a ticket in Jira see its staff-only notes, including the
  person who raised it when they are one of them.
