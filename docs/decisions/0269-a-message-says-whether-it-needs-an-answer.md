# 0269 — A message says whether it needs an answer

- Status: Accepted
- Date: 2026-12-12
- Follows: the operator's direction of 2026-12-11, that a task's status be
  honest about what it is, and that the points where a task changes hands
  cause less friction. The design is this ADR's.
- Amends:
  - ADR 0135: a message on a Review hands nothing back unless it says that it
    needs an answer;
  - ADR 0254: her GO is now one case of such a message, and the stalled-work
    alarm follows a GO, which that ADR said it did and it did not.

## Context

A Review is Queen's to judge. Two things gave it to its worker: a review she
handed back, and her GO. A plain message did not, whatever it asked. So when she
asked a worker to read something back, the board and her own run still named her
for as long as the worker owed the answer, and no record of hers could cover it.

Measured on one Hive over the 7 days to 2026-12-12:

| | |
| --- | --- |
| Plain messages Queen sent on a Review | 562 |
| Ended by the worker's answer | 281 |
| Ended by the task leaving Review | 149 |
| Ended by another message from her | 130 |
| Time those Reviews named her meanwhile | 217 hours; the middle one 5 minutes |

41 of those messages were read in full. About three quarters asked the worker for
something. The rest were news, such as a card that had run.

The reply to each of them already told her that the task was still hers and which
tool hands it back (ADR 0135). It is read after the message is sent, and it
changed nothing.

**A worker silent on her GO was followed by nothing.** ADR 0254 handed an approved
Review to its worker and said that the stalled-work alarm follows one who sits on
it. The alarm read only reviews she had handed back. On 2026-12-12 a worker ran
the merge its GO allowed and never reported it. The Review named that worker for
more than four hours and nothing was raised.

**Ready work was not part of this.** The same report counted 134 Ready tasks left
on her list. It was one task, counted once in each run, with no worker and not
shared. That move was hers.

## Decision

1. **`swarm_message_worker` takes `needs_answer`.** True when the worker owes
   something after reading the message: an answer, a read-back, a record or
   another step. False for news, thanks, or an answer that asks for nothing.
2. **On a task in Review she must say.** A message to its own worker without it
   is refused, nothing is recorded, and the refusal gives both meanings.
   Elsewhere it is optional, because other states already name who moves.
3. **True hands the next move to the worker until its next message to her on the
   task,** whatever that says. This is the rule ADR 0254 gave her GO, and a GO
   always needs an answer: its report. It ends too when the task is handed in
   again, goes to another worker, or she withdraws the message before delivery.
4. **False leaves the move where it was.** News sent after a question does not
   take the question back.
5. **The worker is told with the message** that its next message on the task
   counts as the answer, so a progress note does not hand the task back early.
6. **The stalled-work alarm follows every Review its worker owes:** one handed
   back, a GO, and a question. For a GO or a question it waits 30 minutes from
   when the message arrived. Merges wait for checks that run elsewhere, and
   workers are told not to watch them. A message that has not arrived raises
   nothing here. A new message is a new observation.
7. **Her limit on a Review starts at the worker's answer,** not at her question.

The flag is stored on the message. One hold reads it wherever the returned-review
hold and the GO hold were read: the next move the board shows, what wakes her,
what her run must cover, her limit, and the alarm on reviewed work without
evidence. GOs already sent are marked by the schema step.

## Alternatives considered

- **Every message hands the task over.** A quarter are news. A worker told "the
  card ran" owes nothing, so the Review would stay with it and nobody would move
  it.
- **Assume an answer is needed, or is not, when she does not say.** The first
  leaves news with the worker. The second is what there was before.
- **Read it from the words.** A question mark, or "please", is a guess about
  somebody's meaning, made where she can simply be asked.
- **Tell her to use `swarm_return_reviewed_work`.** It is right when work or
  evidence is missing, and stays for that. It also needs an answer that names the
  exact request. 39 of the 212 answers given that way in the week came after the
  worker had already written a plain message that did not count.

## Consequences

- Each message on a Review costs her one more argument. A session of hers that
  connected before this is refused once and told what to add.
- Most of the Reviews she has asked about leave her list while the worker owes the
  answer. How many of her runs then finish complete is measured after it runs, not
  claimed here.
- Over 7 days, 115 of 872 GOs took longer than 30 minutes to be answered. The
  alarm is raised for such a worker only while it is resting, so the number of
  alarms is at most that, about 16 a day.
- A worker that writes "checks still running" still hands the task back early.
- A review handed back is still answered only by a reply that names it.
- Awaiting release work past its limit is not changed. A hold covers it.
- On a copy of one Hive's database the step took 0.13 seconds over 27,405
  messages. It gave the same 8 Reviews to their workers as before. Reading the
  whole board's next moves took no longer. The alarm then named the silent worker
  above.
