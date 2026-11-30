---
name: decisions
description: Writes decision requests whose every option can be defended on its own, and cites a decision only for what the operator decided. Use when you are about to call swarm_request_decision, when a task, brief or message you write offers its reader a choice between options, and when you cite or quote a decision as the source of a fact or a ruling.
user-invocable: true
allowed-tools:
  - mcp__{{SWARM_SERVER}}__swarm_list_decisions
---

# Decisions: options you can defend, rulings cited for what they decided

## A caveat in prose does not travel with the option it qualifies

The operator acts on the options. A hedge in `reason` sits beside a button;
it does not attach to it. When the two disagree the button wins, because the
button is what gets pressed.

In one case a card's reason said its author did not know whether a step had
to wait, and one of its buttons paused that step anyway. Pausing would have
given up a scheduled window and bought nothing. The hedge and the button
pointed opposite ways.

So an option offered without reasoning is worse than a recommendation
offered without reasoning. A recommendation shows its argument and invites a
counter-argument. An unreasoned option looks like a free choice the reader
is making, when it is a gap in the author's thinking.

## Before you file

- **Test every option as you would a recommendation:** what does choosing it
  buy, and what does it cost? If you cannot answer for one, leave it off.
  Offering it "in case" is not neutral.
- **Put a condition with the option it qualifies.** Write it into the
  button's label, or ask with `questions` and put it in that option's
  `option_descriptions`. Never only in `reason`.
- **A question with two options asserts the answer is one of them,** and
  that assertion can be false. Twice in one evening a two-option question was
  answered "neither": the thing both options assumed had not happened. When
  you are not sure, say what would make neither right.
- **The same holds outside a card.** A task or brief that names alternatives
  says that neither may be right, and what would show it. It is a premise to
  test, not a menu.

## After you file

A filed card cannot be edited, and what the operator presses is on the card.

- **Still pending, and an option is one you can no longer defend:** withdraw
  it with `swarm_withdraw_decision`, saying what you established, and file a
  corrected one.
- **Already answered on a premise that turned out false:** file the
  replacement, then record it with `swarm_supersede_decision`.

## Citing a decision

A decision records what the operator decided. The facts its summary recites
are what its author believed when asking, sealed in at that moment. A task's
facts can be amended; a decision's cannot. In one case a summary gave the
wrong year an account was created. The task carrying the same error was
amended. The decision still says it.

- **Cite a decision for its ruling, never for the facts it recites.** If a
  recited fact matters, measure it now and cite the measurement.
- **Attribute the words correctly.** When the operator chose an offered
  action, its wording is the author's: write that they chose "<label>", not
  that they said it. Only an answer in their own words quotes them.
- **A recited fact that turns out false and would change the ruling** is the
  supersede path above, not a footnote.
