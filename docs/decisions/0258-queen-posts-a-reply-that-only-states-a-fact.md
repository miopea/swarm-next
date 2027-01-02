# 0258 — Queen posts a reply that only states a fact

- Status: Superseded by ADR 0364
- Date: 2026-12-12
- Decided by: the operator, who confirmed the Queen scope spec
  (`docs/specs/queen-scope.md`) as written on 2026-12-11, and then ruled on the
  one thing it left open. Asked whether Queen may post these on unattended
  runs, they chose "Yes, facts only". The option's words were the asker's; they
  said a wrongly worded reply would reach the person before the operator saw
  it.
- Amends: ADR 0177 (nothing posts a drafted reply but the operator's press),
  and the autonomy policy's refusal of everything outside this Hive during an
  unattended run, for this one action.
- Builds on: ADR 0120 (the operator confirms a resolution), ADR 0158 (a setting
  that lets Queen act), ADR 0257 (Queen names what she relies on).

## Context

The spec lets Queen approve "factual status updates on a ticket: done,
deployed, or needs information", and keeps any message that commits, refuses or
apologises with the operator.

A worker already drafts the reply and the operator posts it from Needs you (ADR
0177). So the text exists, and what waits is the press. Queen has no way to make
it: her only tool that reaches a ticket is a comment in her own words, which
every unattended run refuses.

## Decision

1. **Off until the operator turns it on.** A Hive setting, "Queen posts ticket
   updates", under Authority. It needs the operator's own credential, because
   what it permits reaches people outside the Hive.
2. **She posts a worker's draft, unedited.** `swarm_list_ticket_replies` lists
   the drafts nobody has posted. `swarm_post_ticket_update` posts one, naming
   its kind, the draft she read, and what she checked. If the worker has drafted
   again since she read it, the post is refused.
3. **Swarm checks the fact** in the same write that queues the reply:
   - `done` needs the task completed;
   - `deployed` needs a deployment recorded on the task that names production
     (ADR 0216's reading of an environment);
   - `needs_information` needs the task still open and a question in the reply.
4. **Queen judges the wording.** Swarm cannot tell a promise or an apology from
   a fact, so it does not pretend to. Each review's prompt says what stays with
   the operator: a date or further work promised, a refusal, an apology, cost
   or blame, another person's name, or anything the evidence does not show.
5. **Unattended runs may do it.** The action counts as coordinating, so a Hive
   whose level is advice only still refuses it. A Jira comment in her own words
   stays refused in every unattended run.
6. **The operator keeps the card.** Every draft stays in Needs you, and the card
   says when Queen could post it. Once the operator has pressed, the reply is
   theirs, even if Jira refuses it. A reply of hers that Jira refuses goes back
   to their card.
7. **She resolves nothing they were asked about.** A resolution held for the
   operator (ADR 0120) stays held. A completion that was already going to Jira
   and waited only for this reply goes with it, as it does after their press.
8. **It is on the record.** Each post is in the task's activity as Queen's, with
   its kind and what she checked, and the daily summary (ADR 0256) counts the
   ones Jira took.

## Choices

- **A draft, not her own words.** The worker knows the work, and a draft is
  something the operator can also see before it goes.
- **The kind is hers to name.** Swarm could pick one that fits, but then nobody
  would have said what the reply claims.
- **No new wake.** A waiting draft does not start a review. She reads the drafts
  in the reviews she already gets, at least every fifteen minutes while other
  work of hers waits. On a Hive with nothing else for her, the draft waits for
  the operator, as it did before.

## Consequences

- A person who raised a ticket can hear that it is done at night.
- They may also read a badly worded reply before the operator does. That is the
  cost the operator accepted. The draft's author and Queen are the two who read
  it first.
- A reply can be true in kind and wrong in detail: Swarm checks that a
  production deployment is recorded, not that the reply describes it.
- Two tables (schema 257): the setting, and the replies Queen posted. A session
  connected before the change lacks both tools until it reconnects.
- The worker engine does not change.

## Tests

`queen_ticket_updates.rs`:

- `done` is refused, and nothing queued, until the task completes; then the
  worker's words are queued, the held resolution stays held, and the record
  names Queen and what she checked;
- `deployed` is refused on a staging record and taken on a production one;
- `needs_information` is refused with no question, and on closed work;
- a worker, an empty check, a reply drafted again, and the setting off are each
  refused, and nothing is queued;
- a reply the operator pressed stays theirs after Jira refuses it;
- the list and the operator's card give the same kinds.

`agent.rs`: in an unattended run, through the tools themselves, the post is
refused while the setting is off and sent when it is on, and a comment in
Queen's own words is refused either way. A worker is refused both times.

`daily_notices.rs`: the summary counts a reply Jira took and not one it refused.
