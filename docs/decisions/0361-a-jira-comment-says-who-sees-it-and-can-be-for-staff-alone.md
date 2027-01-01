# 0361 — A Jira comment says who sees it, and can be for staff alone

- Status: Accepted
- Date: 2027-01-01
- Decided by: Queen, confirming the task filed after a comment written for staff
  was read by the person who had raised the ticket. Nothing in the tool, the
  drafted reply or the operator's card had said they would see it.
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
2. **An agent's comment on a service desk ticket is refused until it says who it
   is for**, with `staff_only` true or false. The same holds when Swarm cannot
   check. Elsewhere it may be left out. Every answer says who sees the comment.
3. **The operator sees it before they post**: on a drafted reply, a drafted
   comment and a task's Jira discussion. Where Jira has staff-only notes, the
   last two offer one. If Swarm cannot check, the page says to assume the person
   who raised the ticket sees it.
4. **A staff-only note is never posted as an ordinary comment.** Swarm checks
   the project again right before posting, and refuses where there are no such
   notes. If Jira's answer does not say the note was kept to staff, Swarm says
   the requester may see it. It does not delete the note.
5. **A staff-only note is not a reply.** The card that asks to resolve a ticket
   does not show one as the last reply. Comments read from Jira are marked.
6. A drafted reply (ADR 0177) is always for the person who raised the ticket, so
   it offers no such choice.

## Consequences

- Schema 290 adds `staff_only` to the comment queue. Tool surface 101.
- A comment on a service desk ticket costs one more read of Jira, and a
  staff-only one two.
- People who work a ticket in Jira see its staff-only notes, including the
  person who raised it when they are one of them.
