# 0354 — Approving a release covers its undo, and an order card shows both wordings

- Status: Accepted
- Date: 2026-12-30
- Decided by: the operator, on 2026-12-30:
  - "If I approve a release, you can automatically approve teh undo if it is
    necessary, I don't need to approve that after approving the release/merge".
    They then recorded it as an order, with its limits: only going back to what
    was live just before; a new fix or a database restore is not an undo.
  - Of the card that records an order: "You can summarize in a way that works
    for AI and show me what i said and what you are saving as the order".
- Amends: ADR 0158 and ADR 0243 (what Queen may hand to the operator), ADR 0247
  (what an order card says).
- Builds on: ADR 0129 (a grant runs one exact command once), ADR 0259 (broken
  work is undone first).

## Context

A worker about to release files two command cards: the release, and the way back
from it, held ready. On 2026-12-30 the operator ordered that production needs
their card. Queen then handed them both cards each time, citing that ruling: five
undo cards between 19:17Z and 22:39Z that day.

Nothing in Swarm knew that the second card was the undo of the first. It was
only in the title.

An order card quoted the operator as the agent typed it and saved those words
as the order. Asked to approve one with typing slips in it, the operator
answered with what to change. That recorded nothing, as it should, but the card
told them to record the order on the board, where there is no form for it.

## Decision

1. **An undo names its release.** A command card may carry `undo_of`: the full
   id of the command card that asks to run the release. Swarm files it only when
   that card:
   - asks to run a command, in this Hive;
   - was filed by the same worker on the same task;
   - is still waiting, or was granted;
   - is not itself an undo, and has no other undo waiting or already run.
2. **The undo is Queen's.** It follows ADR 0203 like any card that names none
   of the operator's reasons. A ruling is no basis for handing it on: approving
   the release answered that. Any other basis still is, so a card that restores a
   database or carries a new fix goes to the operator.
3. **It runs only after its release has run.** Queen can grant it as soon as she
   has read it, before the operator has answered the release. The grant does
   nothing until the release's own grant has been spent. If the release is
   refused, its undo can never run.
4. **It goes back one release.** The grant also stops once a newer release of
   the same repository has run, unless that one was itself undone. A newer
   release is one that filed an undo of its own, which is how Swarm knows it is
   a release.
5. **An order card shows both wordings.** `swarm_file_order_card` takes `said`,
   what the operator typed, beside `order`, the wording to save. The card shows
   the two apart on its face, without opening anything, and the press saves the
   second. The card says that an answer asking for a change records nothing and
   brings a new card.

## What Swarm checks, and what Queen does

Swarm checks who filed both cards, on which task, that the release ran, and that
nothing newer has. It cannot tell from a command's text that it only goes back
to what was live before. Queen reads that before she grants, as she does for
every card.

## What still reaches the operator

- An undo with no `undo_of`, handed on under their ruling. That includes one from
  a worker whose session began before this change, and one for a release the
  operator approved some other way than on a command card.
- An undo whose worker names one of their four reasons.
- An undo Queen hands on because it does more than go back.
- An undo Queen has not answered at her limit (ADR 0249).
- Every command card, while "Queen grants command cards" is off.

## Rejected

- **Granting the undo with the release, with nobody reading it.** A worker could
  then have any command approved by calling it an undo.
- **Holding the undo back until the release is approved.** Queen would have to
  come back for it, and the release would be live with no way back until she did.
- **Making it an order kind, as "no spare workers" is (ADR 0250).** The operator
  asked for it built into the app. An undo is also no wider than what they
  approved.
- **Refusing an order card with no `said`.** A running session holds the older
  tool until it restarts, and an order it could not file would bind nothing.

## Consequences

- Schema 288 adds `undo_cards`, and `said` on `operator_order_cards`. Tool
  surface revision 99. The worker engine is unchanged.
- A repository that ships two separate apps can find an undo held by a newer
  release of the other one. The worker then asks for it as an ordinary card.

## Not proven

- That Queen reads an undo card closely enough. Her grants are recorded as hers.
- How many undo cards still reach the operator, until workers restart onto the
  new tool.
