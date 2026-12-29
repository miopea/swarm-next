# 0346 — A notice is one line until it is opened

- Status: Accepted
- Date: 2026-12-29
- Decided by: the operator, on the first morning notice after ADR 0345: "The
  notice page is still just a wall of text."
- Amends: ADR 0209 (how the page shows a notice, and what marks it read), ADR
  0256, ADR 0303 (what each held release's line says) and ADR 0345.

## Context

The page printed every notice whole, as typed, one after another. That
morning's was 9,285 characters. Seven held releases took most of it, five of
them waiting for one card, each repeating the card and a reason of several
sentences.

## Decision

1. **A notice is a title, one line and a time until it is opened.** The line
   names its sections, or gives its first sentence. Notices sit under the day
   they were posted, after any problem that is not fixed.
2. **Opening a notice marks it read.** A problem that is not over keeps a Mark
   read button instead: reading one can end it (ADR 0345), which would move it
   down the page while it is being read.
3. **An open notice is laid out.** Dashes and numbers become lists, and a line
   that is plainly a heading becomes one. Anything else keeps its words and its
   line breaks. Text only: no notice can add markup of its own.
   A long notice opens as its headings, with only its short parts open. A list
   shows three items and a long line is cut, each with the rest one press away
   (the operator, later the same day: "The long wall of text still makes it not
   very useful").
4. **The morning notice has named sections and short lines.** A line quotes at
   most 90 characters of a title and 160 of what somebody wrote. Queen's counts
   are one sentence, and each of Queen's lists holds five items.
5. **Releases waiting for the same thing share a line**, naming the first
   three. One on its own still gives its reason, and one held to a date is
   always on its own, because a date outlives the reason for it (ADR 0303).

## Consequences

- The reasons of releases that share a line are on their tasks only.
- Older notices are laid out too, by the same rules, but keep their length.
- No schema change and no change to `swarm_post_notice`.
