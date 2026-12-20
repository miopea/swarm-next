# ADR 0329: An answer that says it is done parks nothing

Status: Accepted, 2026-12-19. Amends ADR 0106, and the wording of ADR 0196.

When the operator presses an option marked as theirs to carry out, the task
parks as theirs (ADR 0106). It no longer does when the option says the thing is
already done. The task goes back to its worker at once, with the answer.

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
"yet", "waiting").

Of the 621 different labels marked on that Hive it reads 131 as done. 54 of
those were pressed, 64 times, and none of them left the operator anything. Two
of the rest, on one card, can be read either way ("I set it to Enabled now").
It misses three that do say done, such as "File is in place"; those park, as
before.

⚠️ THE TWO MISTAKES COST DIFFERENT THINGS. A miss costs one more press. A false
"done" hands the work to a worker that cannot do it and hides the operator's
step, which is what ADR 0106 ended. So the rule leaves out words that read both
ways: "I read it", "I decided to run it", "Published apps only".

**No authority moves.** The wording can only leave a park out, and a card's
author could always do that by not marking the option. Nothing a worker writes
can park its own work.

## The park and its Done in one press

Leaving the park out is not enough. The answer is typed to whoever filed the
card. 48 of the 64 answers were on a card somebody else filed, mostly Queen's,
and the worker heard of it only from the second press, which brought the task
back with the answer in its brief. Without that press the worker waits for
Queen to pass it on. In 30 days that took a median of five minutes, and over
half an hour for one in ten.

So on a card somebody else filed, a Ready or Active task goes the way Done sends
it, in the same press: Blocked, then Ready with the answer and the operator's
note in its brief, and started again if its worker is free.

The brief and the return note now only quote an answer. They used to add that it
came "instead of doing it" (ADR 0196), which contradicts "I ran the command".
They do not say "the operator did it" either: the rule is for a button somebody
worded, and it misread 3 of the 146 answers the operator had typed.

Nothing moves otherwise:
- on the worker's own card, because the answer is typed to that worker;
- in Review or Awaiting release, because the work is not the worker's to go on
  with, and Queen, who asked, has the answer.

## Not chosen

- **Refuse such a label when the card is filed.** The author would have to file
  the card again, the operator would wait for it, and a wrong refusal would
  block an honest option. Nothing is gained, since the press can settle it.
- **Guidance only.** The tool already said what the mark is for. It now says
  what happens to such an option, which no longer depends on the author.
- **The same for options nobody marked.** They go to the card's author, as they
  always have. Their wording was read too: it holds no label the rule gets
  wrong.

## Consequences

- The operator's note is not read for the rule. If they press "I ran it" and
  write that half is left for tomorrow, the task goes back to its worker, who
  reads the note in its brief and blocks on them.
- Work that another open card also holds stays Blocked until that one is
  answered, as it does after Done.
- Parks made before this stay until they are cleared.

**Validation.**
- `an_answer_that_says_it_is_done_is_read_as_done` and
  `an_answer_that_leaves_something_to_do_is_not_read_as_done` hold the wording.
- `an_answer_that_says_it_is_already_done_parks_nothing` presses both kinds: the
  first brings the task back Ready with nothing under Parked, the second parks.
- `an_answer_that_says_it_is_done_reaches_the_worker_in_its_brief` and
  `an_answer_that_says_it_is_done_takes_the_longest_note` hold the answer and
  the note.
- `an_answer_that_says_it_is_done_leaves_work_that_needs_no_telling` holds the
  worker's own card, Review and Awaiting release.
