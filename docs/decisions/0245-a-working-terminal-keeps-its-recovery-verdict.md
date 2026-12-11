# 0245 — A working terminal keeps its recovery verdict for the hour

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator's standing instruction to fix Queen rather than
  work around her, after Queen reported that her recovery assessments were
  refused every time.
- Amends: ADR 0105 (what a recovery verdict holds on).

## Context

Queen answers a stalled-work row with `swarm_record_recovery_assessment`. Her
verdict is fenced on two revisions: the task's evidence, and the worker's
terminal. ADR 0105 made the terminal revision a hash of the screen, byte for
byte, so that "a worker that writes one line … uncovers immediately and
returns to Queen". The write re-reads the terminal and refuses the verdict
when the hash differs from the one Queen read.

A working terminal redraws every second: its spinner, its timer, its output.
So between Queen's read and her write, seconds apart, a busy worker's hash
always changed. Measured on 2026-12-11:

- Every assessment on 11 rows was refused with "task, session or terminal
  evidence changed" through four reviews. Ten of the rows were on one
  worker's Review tasks while it worked on others. The eleventh was on a
  terminal that had just received Queen's message.
- The 16 assessments saved that day were on terminals whose screen did not
  change between her read and her write.
- Her runs finished Incomplete over those rows, and a run's finish re-reads
  the terminal the same way, so no verdict on a working terminal could ever
  cover one.

## Decision

The terminal revision depends on what the terminal is doing:

- **Resting, waiting on the operator, or unknown:** the screen, byte for
  byte, as before. One line written uncovers the verdict.
- **Working:** the fact that it is working, within the clock hour. The
  verdict is saved, and it covers its row while the terminal keeps working
  in that hour. When the terminal stops working, or the hour turns, the
  revision changes, the verdict uncovers, and the row is Queen's again.

The task-evidence revision is unchanged. Any activity on the task still
uncovers the verdict at once.

## Consequences

- Queen can record a verdict on a busy worker, and her run can finish
  Covered over it.
- A terminal hung in one tool call, which reads as working for ever, comes
  back to her every hour. ADR 0105 refused to let a frozen worker go quiet
  for that reason. The hour keeps that bound without refusing every verdict
  on a working terminal.
- A write in the last seconds of an hour can be refused or uncovered at
  once. She reads again, and the next verdict holds for the new hour.

## Evidence

- `a_working_terminal_keeps_its_verdict_for_the_hour_whatever_it_draws`:
  - a working terminal's revision is the same seconds later, over new bytes
    and a new sequence;
  - it differs in the next hour;
  - resting, waiting and unknown each differ from it and still follow the
    bytes.

  With the working branch disabled, the test fails at "seconds later, still
  working".
- `terminal_recovery_identity_changes_with_output_geometry_and_truncation`
  still holds for a resting terminal.
