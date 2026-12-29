# 0209 — Read-later notices, outside Needs you

- Status: Accepted
- Date: 2026-12-07
- Decided by: the operator, 2026-12-06, in the speed work agreed with them:
  a notices page outside Needs you, a worker tool to post to it (title, body,
  task link), and notices the operator marks read with nothing waiting on
  them. First use: the translation proofing digest.
- Amended by: ADR 0345. A problem that is not over leads the page, and a new
  morning notice marks the earlier ones read.
- Amended by: ADR 0346. A notice is one line until opened, and opening it marks
  it read.
- Builds on: ADR 0091 (bounded private history), ADR 0127 (Needs you
  notifications).

## Context

Needs you holds what only the operator can clear, and its count is styled to
announce a wait. Some of what workers want the operator to see asks nothing
of them: a digest of values that ship as written unless flagged, a heads-up
that something already happened.

A worker with such a thing has two places to put it, and both are wrong:

- In Needs you, where it reads as a wait and inflates the one count the
  operator uses to see whether the fleet is waiting on them.
- On a task note, which the operator only sees by opening the task.

## Decision

1. **A worker tool posts a notice.** `swarm_post_notice` takes a title (one
   line, at most 120 characters), a plain-text body (at most 16,384 bytes,
   line breaks kept) and, optionally, a task the poster holds or finished.
   Every role has it. Text that does not fit is refused before anything is
   stored.
2. **Notices have their own page.** Notices sits in the primary navigation
   after Tasks. Its count is the number unread, drawn plainly, without Needs
   you's waiting style. The page lists the newest 100. Each notice shows
   its poster, its time and a link to its task, and an unread one says
   "Unread" in words as well as with its edge colour.
3. **The operator marks a notice read, and that is all.** Nothing waits on a
   notice. It never appears in Needs you, raises no notification, and moves
   no task. Marking read again changes nothing.
4. **Notices are bounded.** A notice is kept for 90 days, and at most 1,000
   are kept, oldest removed first.
5. **The count is polled.** The app reads the notices every 30 seconds while
   visible, as it reads the tunnel's status. A new kind on the control-room
   feed would mean rebuilding the event table's kind check, and a notice is
   never urgent.

## Consequences

- Schema 243 adds `notices`.
- The agent tool surface moves to revision 51. A session that connected
  before the update cannot post until it reconnects.
- Queen has to be told the proofing digest belongs here. The tool's
  description says what a notice is not: anything the operator must do,
  answer or choose goes to Needs you as before.
- Notices does not open in a window of its own.
- On a phone the navigation row holds six entries instead of five. It still
  fits one row at 320 pixels wide, with no label clipped.
