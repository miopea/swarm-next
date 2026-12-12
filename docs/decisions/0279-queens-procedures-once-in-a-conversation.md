# 0279 — Queen's procedures, once in a conversation

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, on a card on 2026-12-12 after an audit of Swarm's
  prompts. The card promised: "She gets her 13 procedures at the start of a
  conversation and after each compaction, not in every review." It also
  promised a count of her refusals and unfinished reviews before and after,
  "and undo it if either rises".
- Amends:
  - ADR 0192, where a review's prompt carries her procedures;
  - ADR 0199, what the `coordinate` skill says about them.

## Context

Queen's procedures do not fit in her brief, so ADR 0192 put all 13 in every
review's prompt. They are about 11,800 characters. A conversation keeps what
it was told until Claude compacts it, so each repeat told her nothing new.

Measured on this Hive from 2026-12-11 00:00Z to 2026-12-12 17:30Z: 1,274
reviews carried 29.9 million characters of text. 1,122 of them, 88%, came
after another review in the same stretch between two compactions. Leaving the
procedures out of those takes 43% off the text of her reviews.

## Decision

1. **Swarm reads whether her conversation holds them.** Before a review it
   reads the end of her own conversation file, the 8 MiB it already reads for
   ADR 0208, from the newest line back. It leaves the procedures out only when
   all of this is true:
   - an earlier review there, newer than the last compaction, holds every one
     of the 13 word for word;
   - the last review she finished is there too, so the file is the
     conversation she is in and not one she left.
2. **Anything else gives them in full.** That covers a new conversation, a
   compaction, one Swarm has asked for and not yet seen end, procedures whose
   words changed, a file that cannot be read, a first review, and a provider
   other than Claude. A repeat costs text. A gap would leave her working
   without her rules. The compaction asked for is a measured case: after 5 of
   245 compactions, the next review had been written before it.
3. **A review without them says so.** One sentence says that an earlier review
   gave them in full and that they still hold. It names the `coordinate`
   skill's README, which is written from the same text, for when she cannot
   find them.
4. **Nothing else in a review changes.** The orders in force, the workers at a
   prompt, what the operator turned on and the review's own instructions are
   in every one, because each can change between two reviews.
5. **It is undone if it costs her rules.** The bar, over the three days after
   it is live: at most 5.1 refused calls in 100, and at most 15% of reviews
   unfinished. Those are the top of the range before it, with finishes left
   out that a fault of Swarm's own kept unfinished.

## Alternatives considered

- **Remember it in Swarm's database.** A record of what was sent says nothing
  about a compaction Claude made by itself, or a conversation the operator
  cleared. Her file shows both.
- **Give them when she connects, or after a compaction, with a hook.** A hook
  would add a path that runs inside her provider, and a missed run would show
  nowhere. Reading the file tells Swarm what she has.
- **Move them into the skill only.** She would have to load it in every
  conversation, and the operator's condition in ADR 0192 was that rules never
  depend on a skill being loaded.

## Consequences

- A compaction in the middle of a review takes them away until her next one,
  as it did before.
- If the operator rewinds her conversation past the review that carried them,
  the file still holds it, and the next review leaves them out. Its sentence
  names where they are written.
- Reading the file costs 8 MiB of disk reads for each review.
