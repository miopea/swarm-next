# 0335 — An answer to a wait carries screenshots

- Status: Accepted
- Date: 2026-12-22
- Asked for by: the operator: "when I get a todo card and answer something else
  I should be able to paste in an image".
- Amends: ADR 0196, whose "Not covered" left screenshots out of an answer to a
  wait. Builds on ADR 0174, whose limits, file store and retention this uses.

## Context

A decision card takes up to four screenshots with its answer. A to-do card, a
task blocked with "Waiting on: operator", took text only: an image pasted into
"Answer instead" did nothing. Images were stored against a request, and a wait
has none.

## Decision

1. **The same box.** "Answer instead", and "Answer for them" on a wait nobody
   answered (ADR 0221), take a pasted or attached screenshot with the same
   preview, Remove and limits as a decision's answer. Words are still needed,
   as there. A failed send keeps the words and the screenshots.
2. **Kept by task and block.** `task_wait_images` (schema 282) holds the task,
   the block the answer cleared, and what ADR 0174 holds for a request's image.
   The rows are written in the transaction that records the answer. The files
   go in the same private directory, and the 512 images and 512 MiB count both
   kinds together. The sweep of files nothing records reads both tables.
3. **Ninety days from the answer.** An answer closes its wait, so an image's age
   is the answer's. Older ones go when the next image is sent, as in ADR 0174.
4. **The worker is told where it reads the answer.** The brief, and the refusal
   that tells an answer nobody was told (ADR 0327), say how many there are and
   to open them with `swarm_read_decision_image` and the task's id. The history
   line says they came with it.
5. **One tool.** `swarm_read_decision_image` takes `decision_id` or `task_id`,
   exactly one. By `task_id` it answers a worker holding the task, and Queen.

An answer without screenshots is the same request, record and text as before.

## Consequences

- A worker already running sees the tool's new argument after it restarts.
- A Hive put back to a release before this one no longer knows these images. It
  removes their files with the next image it writes. The answers stay.
- Not built: showing the operator the screenshots again after sending. The card
  goes once it is answered, and the task's history says how many went.
