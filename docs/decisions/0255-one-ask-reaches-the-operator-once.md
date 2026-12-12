# 0255 — One ask reaches the operator once

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, at a worker's prompt on 2026-12-12. They chose
  "One list, one per task": waits and cards in one list, sorted by urgency
  and how long the work has waited, a wait as an ordinary item with Done, and
  a second ask on the same task joining the first. Asked whether a wait
  should be a card type of its own or rank higher in the list, they said in
  their own words: "I'm trying to determine if the waiting on makes sense as
  a separate card type, or it should just have a higher priority in the
  list?" On the context a wait carries: "lots of those done tasks I had to
  send back because they didn't include enough instructions or context so
  this solves that".
- Amends: ADR 0119 (typed waits), ADR 0196 (answering a wait in your own
  words), ADR 0221 (a silence off the board reaches the operator).

## Context

A worker blocks a task with "Waiting on: operator" and a Needs line. The
task shows in Needs you under "Waiting on you", with Done. Cards are listed
below it.

The same ask often reached the operator twice. A worker blocked on the
operator, and then Queen filed a card on the same task asking for the same
thing. In the 7 days to 2026-12-12, 13 of 108 such tasks had a card too, 18
cards in all. All 18 were Queen's, and the wait came first in 16. The
operator answered the card, and the task still waited: answering a card
never cleared the wait, so they had to press Done as well.

The reverse order has been handled since 2026-10-21: a worker naming the
operator while a card on the task is pending waits on that card instead.

A wait also carried too little. Needs you showed only the Needs line. The
rest of what the worker wrote when it blocked, a median of about 500
characters over the 14 days to 2026-12-12, never reached the operator. Of
181 waits in that time, 36 were answered in words instead of done, one of
them "Give me a link to the instructions and I will do it".

## Decision

- **One list.** What a task waits on the operator to do is an item in the
  same list as the cards, not a block above them. What is already waiting
  when the page opens is ordered time-sensitive first, then by how long it
  has waited, oldest first. This also changes the first order of cards,
  which used to be newest first. What arrives while the page is open still
  goes to the bottom, so nothing being read moves.
- **A second ask joins the first.** While a card that reaches the operator
  is pending on a task waiting on them, the wait joins that card. With more
  than one, it joins the oldest. The card is the item, and it shows what the
  task waits for and what its worker wrote. Answering the card, by an
  action, by its questions or by dismissing it, clears the wait with what
  the operator did on it. The task goes back to its worker once, and its
  history names the card. A withdrawn card leaves the wait as its own item
  again.
- **A command card that is still Queen's to grant** reaches nobody yet, so
  no wait joins it. Once she hands it to the operator, it is joined like any
  other card.
- **A wait carries what its worker wrote.** The note the worker blocked
  with, without the lines that name the wait, goes with the item, up to
  2,000 characters, line breaks kept. The worker's tool now says that the
  note goes to the operator, and to put there where to go and the steps,
  with links.
- Queen's drafts and reviews past her limit (ADR 0249) owe the operator
  nothing to press, so they stay a notice above the list.

## Alternatives considered

- **Hide the wait while any card is pending on its task.** This was built
  first. A card on the same task about something else would hide the wait
  without a trace, and answering that card would clear it. Joining the wait
  to one named card, and showing it there, makes the merge visible and keeps
  the answer tied to the card that showed it.
- **A wait as a card type of its own.** A card is written by its asker and
  sealed; a wait is a task's state and clears with it. Making it a card
  would mean two records of one ask. An item in the same list gives the
  operator the same view without that.
- **Ask workers to stop blocking on the operator when Queen will file a
  card.** Queen filed the card in 16 of the 18 cases after the worker had
  blocked, so the duplicate is hers to make, and nothing tells her not to.
  Joining them works whatever order they come in.

## Consequences

- One ask, one item in Needs you, and one answer sends the task back.
- The Needs you count drops a wait that joined a card, since the card is
  already counted.
- An operator wait item has the same shape as a card: who asks, what for,
  the worker's instructions, then Done, Answer instead and Open the task.

## Not addressed

- Queen still files cards for what a worker has already asked. Telling her
  so, or stopping her, is a separate decision.
- A silent wait (ADR 0221) never joins a card: it is about someone off the
  board, and none of the measured duplicates were silent waits.
