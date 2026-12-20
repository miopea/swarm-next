# ADR 0329: An answer that says it is done parks nothing

Status: Accepted, 2026-12-19. Amends ADR 0106.

When the operator presses an option marked as theirs to carry out, the task
parks as theirs (ADR 0106). It no longer does when the option says the thing is
already done. The task goes back to its worker at once.

## The operator was asked twice

A card asked the operator to run a command. They ran it and pressed "I ran the
command". The card's author had marked that option as the operator's to carry
out, so Swarm parked the task and showed it again under the same title. They
answered it a second time, 48 seconds later, as if the step were still open.

Read on one Hive, from October to 2026-12-19:
- 167 answers were on a marked option. 66 of them say the thing is done; in
  the last 14 days, 30 of 53.
- At least 24 of the 66 were cleared a second time, half within 50 seconds.

The mark means "answering this leaves them owing it". Authors read it as "this
one is the operator's action", and mark both "I will run it" and "I ran it".

## Decided when the button is pressed

`swarm_domain::answer_says_done` reads the pressed label. It is done when it
starts by saying so ("Done", "I ran", "I have signed in", "Signed in", "Both
released"), and no word in it leaves something to come ("will", "later",
"yet", "still").

Against the 621 different labels marked on that Hive it reads 131 as done, 64
of them pressed. None of the 131 leaves the operator anything. It misses three
that do say done, such as "File is in place"; those park, as before.

⚠️ THE TWO MISTAKES COST DIFFERENT THINGS. A miss costs one more press. A false
"done" hands the work to a worker that cannot do it and hides the operator's
step, which is what ADR 0106 ended. So the rule leaves out words that read both
ways: "I read it", "Published apps only".

**No authority moves.** The wording can only leave a park out, and a card's
author could always do that by not marking the option. Nothing a worker writes
can park its own work.

## Not chosen

- **Refuse such a label when the card is filed.** The author would have to file
  the card again, the operator would wait for it, and a wrong refusal would
  block an honest option. Nothing is gained, since the press can settle it.
- **Guidance only.** The tool now says to leave such an option unmarked, but it
  already said what the mark is for, and 66 options were marked anyway.

## Consequences

- The note the operator adds is not read for this. If they press "I ran it" and
  write that half is left for tomorrow, the task goes back to its worker, who
  reads the note and blocks on them.
- Parks made before this stay until they are cleared.

**Validation.** `an_answer_that_says_it_is_done_is_read_as_done` and
`an_answer_that_leaves_something_to_do_is_not_read_as_done` hold the wording.
`an_answer_that_says_it_is_already_done_parks_nothing` presses both kinds on a
real card: the first leaves the task Active with its worker and nothing under
Parked, the second parks it.
