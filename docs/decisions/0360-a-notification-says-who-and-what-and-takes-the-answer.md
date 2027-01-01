# 0360 — A notification says who and what, and takes the answer

- Status: Accepted
- Date: 2027-01-01
- Decided by: the operator, in the Swarm Next worker's terminal, 2027-01-01:
  "Right now, it just says 'The hive needs you' without any indication of which
  worker or even a summary of what is needed. Ideally, we can utilize features
  in phones that allow us to respond or even answer the need you without having
  to open the app." Asked how much to show, they chose "Worker and summary".
  Asked which cards may be answered there, they chose "Questions and commands",
  after reading that anyone holding the phone may be able to press the buttons.
- Amends: ADR 0019, whose payloads were content-free. Its presence rules,
  policy, bounds and endpoint allowlist stand.

## Decision

1. **A notification names the worker and what it needs.** A card gives its title
   and summary, or its question. Every other item in Needs you says what it is,
   with its task's title. It is worded when it is sent, not when it is queued.
2. **Some things never go in it:** a command or its script, evidence, risk,
   credentials, the text of an email, a Jira post or a message, and who one goes
   to. The text travels encrypted to the browser (ADR 0127).
3. **It offers what fits two buttons**, the most a browser shows:

   | Card | Buttons |
   | --- | --- |
   | One choice | The choice, and Reply |
   | Two choices | Both |
   | Three to six | Reply, by number or in words, and Open |
   | No choices | Reply, and Open |
   | A command | Allow, and Reply |
   | Several questions, pick-many, an order, an email or Jira send | Open |

   A choice too long for a button is written out in the text. A card about
   credentials takes no typed reply, so nobody types one there.
4. **The server decides what an answer means.** The press carries the card's own
   label, and one the card does not offer is refused. A command is allowed only
   by its button, never by typed words or a number. It then goes through the same
   path as the card, so a changed script is still refused (ADR 0187).
5. **It takes the operator's own sign-in**, not the trust a local process has, as
   recording an order does (ADR 0247). It is recorded with the surface
   `notification`.
6. **A question answered here is answered on its choices alone.** The card's
   explanation of each choice is not shown, and Open is there for it.
7. **The notification says what happened:** sent, not recorded and why, or not
   confirmed when the connection was lost. It never guesses.
8. **A tap opens that card**, not the top of Needs you.

## Consequences

- A name and a summary can show on a locked screen. The phone's own setting to
  hide notification content is what hides them, and Settings says so.
- Somebody holding the unlocked phone, or a locked one that allows it, can answer.
  The operator accepted this for commands too.
- iPhones and Firefox show no buttons for web notifications. There the text is
  richer and a tap opens the card.
- No migration.
