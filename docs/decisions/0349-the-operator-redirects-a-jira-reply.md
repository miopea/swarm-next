# 0349 — The operator redirects a Jira reply before it is posted

- Status: Accepted
- Date: 2026-12-29
- Asked for by: the operator, looking at a finished ticket's card: "We need the
  ability to revise these before posting, this is technical, long and too
  detailed. It is fine for me to see it but I need to redirect like I do in an
  email."
- Amends: ADR 0120 (the resolution's card), ADR 0177 (the reply's card) and ADR
  0258 (what Queen may post).

## Context

The card for resolving a ticket showed the worker's handoff in the same box an
email draft has, so it read as what Jira would be sent. It is never posted, and
the reply that had been posted was not shown. A drafted Jira reply could be
edited by hand but not redirected, as an email could. And Queen had just posted
a reply of about 190 words as a plain fact.

## Decision

1. **A drafted Jira reply has "Ask Claude to change it"**, with Undo, working on
   the text on the screen. Nothing is saved or posted by it.
2. **The resolution's card shows the last reply as posted**, says resolving posts
   nothing more, and folds the worker's report under its name.
3. **A reply can be written from that card.** The operator says what it should
   say; it becomes a draft on its own card, to read, redirect and post.
4. **Replies are written short:** under 100 words, with no record numbers or
   account of how the systems work inside.
5. **Queen may post a reply of at most 100 words.** A longer one explains, and how
   much to explain is the operator's to decide.

## Consequences

- No schema change.
