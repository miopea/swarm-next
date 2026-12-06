---
name: decisions
description: Writes decision requests whose every option can be defended, and cites a decision only for what the operator decided. Use before calling swarm_request_decision, when a task, brief or message you write offers a choice between options, and when you cite a decision as the source of a fact or a ruling.
user-invocable: true
allowed-tools:
  - mcp__{{SWARM_SERVER}}__swarm_list_decisions
---

# Decisions: options you can defend, rulings cited for what they decided

The operator acts on the options. A hedge in `reason` sits beside a button
and does not attach to it; when the two disagree, the button wins.

## Before you file

- **Test every option as you would a recommendation:** what does choosing it
  buy, and what does it cost? If you cannot answer for one, leave it off.
  Offering it "in case" is not neutral.
- **Put a condition with the option it qualifies:** in the button's label, or
  ask with `questions` and put it in that option's `option_descriptions`.
  Never only in `reason`.
- **Two options assert that the answer is one of them,** and both can assume
  something that has not happened. When unsure, say what would make neither
  right.
- **The same holds outside a card.** A task or brief that names alternatives
  says that neither may be right, and what would show it.

## After you file

A filed card cannot be edited.

- **Pending, with an option you can no longer defend:** withdraw it with
  `swarm_withdraw_decision`, saying what you established, and file a
  corrected one.
- **Answered on a premise that turned out false:** file the replacement, then
  record it with `swarm_supersede_decision`.

## Citing a decision

The facts a decision recites are what its author believed when asking, sealed
then. A task's facts can be amended; a decision's cannot.

- **Cite a decision for its ruling, never for the facts it recites.** If a
  recited fact matters, measure it now and cite the measurement.
- **Attribute the words correctly.** When the operator chose an offered
  option, its wording is the author's: write that they chose "<label>", not
  that they said it. Only an answer in their own words quotes them.
- **A recited fact that is false and would change the ruling** takes the
  supersede path above.

The cases behind these rules: README.md in this skill's folder.
