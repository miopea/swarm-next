# 0336 — A worker writes what the operator asks to send

- Status: Accepted
- Date: 2026-12-24
- Asked for by: the operator: "when I ask to send an email or post ot Jira our
  integrations don't allow that directly, it would e great I could ask that in a
  terminal when there is a need". Asked what happens before it goes out: "it can
  go to needs you with option to send or draft". Asked what it covers, they
  chose all four kinds below: "All get a final needs you approval step".
- Builds on: ADR 0121 (Outlook drafts) and ADR 0177 (the press posts).

## Context

Swarm could already send mail and comment in Jira. Its tools could not be used
on request: an email reply needed a finished, deployed task that came in by
email, and a comment needed a ticket linked to the worker's task. Swarm also
cannot verify words typed straight into a terminal, so a worker saying "the
operator told me to send it" proves nothing.

## Decision

1. **One tool, which sends nothing.** `swarm_draft_outgoing` records a draft of
   one of four kinds:
   - `email`: a new email to plain addresses, with a subject;
   - `email_reply`: an answer to the newest email of the worker's own task, in
     any state;
   - `jira_comment`: a comment on any ticket, by key;
   - `jira_issue`: a new ticket in a project, assigned to a person when the
     operator names one (added the same day, when they asked for "a jira ticket
     for Vicky"). Swarm looks the name up among the people Jira lets the
     operator's account assign there. A name that fits nobody or several is
     refused with the names found, so the worker asks instead of guessing. The
     card shows who it is, and can leave it unassigned.

   The worker can replace its own draft until it is pressed.
2. **One card each in Needs you**, counted and pushed. It shows who or what it
   goes to and every word, all editable. A new email shows the mailbox it
   leaves from, with a choice when several are linked. Email offers Send, Save
   as Outlook draft and Don't send. Jira offers Post comment or Create ticket,
   and Don't post.
3. **The press is the only thing that sends, and it sends once.** It keeps the
   operator's edit and marks the draft `sending` before anything leaves the
   Hive. A press names the revision it was shown, so a second press, a second
   page or a draft rewritten meanwhile is refused.
4. **An unknown result is not retried.** No answer, a server error or a restart
   mid-send leaves the card saying it may have gone out and where to look.
   Swarm never sends it again by itself.
5. **A refusal says why.** Jira's own reason is shown, since a project can
   require a field only Jira can name. A mailbox that never let Swarm write
   mail offers ADR 0121's reconnect, with the edits kept.
6. **Kept thirty days.** Schema 283 adds `outgoing_drafts`. A finished draft's
   words go once it is thirty days old and another is written. A reply sent this
   way is noted on its task.

## Consequences

- Pushes reuse the email reply and Jira resolution kinds, as ADR 0177 did.
- A worker sees the tool once it reconnects (tool surface 90).
- The worker is not told what the operator did with a draft, but can read it:
  `swarm_list_outgoing_drafts` gives its own drafts, what became of each, and
  the ticket Jira answered with (schema 284). Added the same day, when the
  operator asked "Did the Jira ticket work?" and the worker could not name it.
- A reply this way does not close the reply owed on a finished email task.
- Not built: attachments, Jira fields beyond project, type, title,
  description and assignee, and answering an email Swarm never imported.
- Not proven by the tests, which stand in for Microsoft and Jira: a real send.
