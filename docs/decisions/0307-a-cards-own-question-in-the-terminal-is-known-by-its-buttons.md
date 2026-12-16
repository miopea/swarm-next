# 0307 — A card's own question in the terminal is known by its buttons

- Status: Accepted
- Date: 2026-12-16
- Decided by: the operator, answering a question in the worker's terminal on
  2026-12-16. They chose "Link them, and tell workers", whose description read:
  "A menu whose options exactly equal a pending card's buttons from that worker
  counts as the card's question. Answer either one and the other clears in
  seconds; no stale answer is typed in later; no red banner for it. Workers are
  also told the card is the question, so they stop asking twice."
- Amends:
  - ADR 0134, on what "the same question" means for a card of buttons.
  - ADR 0206, on which permission dialogs Needs you shows.

## Context

The operator reported two items in Needs you for one question from a worker.
One was the worker's approval card. The other was the red "Waiting for your
permission" banner for its `AskUserQuestion` dialog. Answering the card did not
close the dialog, so they answered the dialog in the terminal as well.

Swarm's own records for that worker, read the same evening:

- **It asked each thing twice.** It filed an approval card, then 12 to 16
  seconds later opened its own `AskUserQuestion` with different wording. On
  all six cards, the menu's options were the card's buttons, word for word.
- **Swarm never closed a menu.** ADR 0134 closes a menu when it asks one of the
  card's questions in the same words, and an approval card has no questions.
  Every answer in Needs you was logged as held at the worker's prompt, and no
  close line followed. The operator closed each menu by answering it.
- **Answering in the terminal did not settle the card either.** A terminal
  answer settles a card whose questions it matches, and this card had none. The
  worker withdrew the card by hand.
- **Answers arrived late.** A card's answer is held while a menu is open, then
  typed into the worker once it rests. One answer arrived 13 minutes after the
  operator gave it, four steps later.
- **Other workers do the same.** Over the 7 days to 2026-12-16, 36 cards were
  followed within 15 minutes by a terminal question from the same worker that
  matched no card: 20 from one worker, 8 from another, and 8 among four others.
  Some may have been unrelated questions.

## Decision

1. **A card of buttons with no questions is the same question as a Claude menu
   offering exactly those buttons.** The menu must ask one question, and offer
   the buttons in the card's order with nothing more than Claude's own "Type
   something" row. Its wording is not compared, because the card has none.
   - `ClaudeMenu::offers` reads the options from the screen. Each option's
     words must be exactly its label's; a label wrapped over two rows is read
     across them.
   - `native_interview_offers_actions` reads a captured answer: one question,
     one choice, the same labels in order.
   - Both read every doubt as no. That includes a label that only starts an
     option, an option more or fewer, another order, a menu of several
     questions, and the first option scrolled off the screen. The cost of a
     false no is the double ask this replaces.
2. **Answered in Needs you, the worker's menu is closed and the answer
   delivered.** This is ADR 0134's single Esc, now also for a card of buttons.
3. **Answered in the terminal, the card is resolved with the button chosen.**
   - The resolution surface is `verified_terminal`, as for a card of questions.
   - The delivery is recorded as delivered into that session. The worker
     already has the answer, so nothing is typed in later.
   - Only the requesting worker's own pending card, from its live session, and
     only with one of the card's buttons.
   - Text typed in place of a choice names no button. The card stays, with the
     notice that tells the operator to choose an option there or answer here.
   - A command card's grant and an order card's record are never resolved from
     a terminal. Each offers a single button and a terminal question offers at
     least two, so no captured answer matches one. Resolution refuses both
     anyway, because a grant must be pressed on the card.
4. **No banner for a card's own question.** A permission dialog that is the
   question of one of the worker's own pending cards is not shown in Needs you.
   The card is already there, and answering it closes the dialog.
5. **Workers are told the card is the question.** `swarm_request_decision`
   says not to also ask it with `AskUserQuestion`. This is wording only, at
   tool-surface revision 82.

## Consequences

- One ask shows once in Needs you, and answering it in either place clears the
  other within a delivery pass.
- A worker that asks a different question while its card is pending still gets
  the banner. That dialog is not the card's.
- Once the card is answered, its dialog is the worker's again, so the banner
  can show until Esc closes the dialog on the next delivery pass.
- The screen read stays narrow, as ADR 0134 argued. Exposing the host's hook
  observation to the API would replace it, at the next protocol change.

## Not done

- The free-text row's wording in the running Claude version was not read off a
  live screen. The repository's recorded screens show "Type something."; the
  installed build also holds "Type something else". The match takes any row
  starting "Type something". If Claude renames it, the screen match fails
  closed: the banner shows and the answer waits, as before. The terminal
  direction reads the captured answer and does not depend on it.

## Evidence

Tests:

- `a_menu_offering_exactly_a_cards_buttons_is_recognised` and
  `a_menu_offering_anything_but_exactly_a_cards_buttons_is_not_recognised`
  (terminal).
- `only_one_single_choice_question_offering_exactly_the_buttons_is_the_cards`
  (domain).
- `a_terminal_choice_resolves_only_the_askers_own_card_from_its_live_session`
  (persistence). It also covers the command and order cards.
- `a_button_chosen_at_an_approval_cards_own_terminal_question_resolves_it` and
  `a_terminal_answer_that_is_not_one_of_the_cards_buttons_resolves_nothing`
  (application).
- `an_approval_cards_own_menu_is_known_by_its_buttons_and_closed`,
  `a_dialog_that_is_the_workers_own_pending_cards_question_is_not_a_second_banner`
  and `a_look_shows_no_banner_for_a_cards_own_question` (API).

Each rule was removed in turn, and each removal failed its test:

- the button match in the Esc close;
- binding a captured answer by buttons;
- the owner, session and plain-card check at resolution, the command-card
  guard, and the order-card guard, one at a time;
- the banner skip;
- extra options allowed on screen;
- a typed answer accepted.
