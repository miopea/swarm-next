# 0254 — Queen's GO hands a Review to its worker until it reports

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, at a worker's prompt on the evening of
  2026-12-11: "Build it now". Their words on what it is for: when Queen is
  done with something, it should go back to the worker.
- Amended by: ADR 0269 (a GO is one case of a message that needs an answer, and
  the stalled-work alarm follows it only since then).
- Amends: ADR 0241 (what wakes Queen is what her run covers).
- Builds on: ADR 0203 (Queen's GO allows one exact command), ADR 0224 (her
  GO on a pull request is a review), ADR 0154 (a Review takes no hold).

## Context

A Review is Queen's to judge. When she approves it, she sends its worker a
GO naming the exact command that merges it (ADR 0203). Nothing then remains
for her until the worker reports, yet the Review still named her: on her
list, in what wakes her, in her two-hour limit, and in the "reviewed work
without evidence" alarm. She cannot hold a Review (ADR 0154), so every run
she finished in that window came back incomplete.

Since 12:25Z on 2026-12-11, 109 of her 369 incomplete runs had an approved
Review whose merge had not run yet. The worker merged and reported a few
minutes later in nearly every case.

What happens after the merge is different. Every worker whose GO ran today
reported the merge to Queen within minutes. Many of those tasks then sat in
Review for hours with no answer from her: work merged by squash, with
"Still to do" steps that wait on another worker's task. The move there is
hers (ADR 0226 leaves squash-merged work in Review for her). This decision
does not move it.

Measured over 770 GOs since 2026-12-04:
- 652 ran. The worker messaged Queen between the GO and the merge in 85 of
  them.
- 118 never ran. The worker messaged her after the GO in 102 of those,
  mostly because the head moved or the plan changed.

## Decision

1. **Queen's GO on a Review hands its next move to the worker,** like a
   review she hands back. It counts when her message names an exact
   command (ADR 0203), went to the task's current worker, was sent since
   the task last entered Review and since the worker last answered a
   return, and was not withdrawn before delivery.
2. **The worker's next message to her on the task hands it back,** whatever
   it says: the merge done, the head moved, or a question. Her GO then no
   longer counts, so the report is hers to act on.
3. **One reading.** The rule is a hold in `task_waits.rs`, read with the
   returned-review hold everywhere that hold was: the next move the board
   shows and her run reads, what wakes her, her limit, and the
   reviewed-without-evidence alarm.

## Alternatives considered

- **Until the task leaves Review.** It would also take merged work off her
  list. But a worker cannot move a Review to Awaiting release or close it,
  so squash-merged work with nothing left would stall on the worker.
- **Until the GO's command runs.** A GO the worker never runs, because the
  head moved, would stay the worker's while the worker waits for her new
  GO.

## Consequences

- Approving work no longer leaves an item she cannot settle. Her run can
  finish covered between the GO and the worker's report.
- The stalled-work alarm follows a worker who sits on a GO.
- A worker that messages her before merging ("checks still running") hands
  the Review back early. She then has nothing to do until the merge report
  arrives. On today's numbers, that happens for about one GO in eight.
- On this Hive's database at 23:45Z, the hold moves none of the 29 open
  Reviews: every one whose GO ran had been reported. It changes the minutes
  between a GO and its report, which is where the 109 runs were.
- Replayed over the 369 incomplete runs since 12:25Z, 7 would have finished
  covered by this alone, 53 by ADR 0253 alone, and 61 by the two together.
  The rest left work that is hers by every reading: drafts, unrouted Ready
  work, Awaiting release, and reported Reviews. Ownership is now right;
  what she does with her list is the remaining question.
- Reading the whole board's next moves costs about 1 ms more (11.5 ms
  against 9.2 ms over 6,066 tasks).

## Not addressed

- A GO with no exact command, in prose only, records nothing and hands
  nothing over.
- Merged work that waits in Review on another worker's task (the 147 runs).
  Its move is Queen's: link the task it waits on, return it, or move it on.
  Why she leaves it is a separate question.
- Her guidance on how a Review leaves her list does not name the GO yet.
  That text lives in the worker engine, and the reply to her GO already
  says the next move went to the worker.
