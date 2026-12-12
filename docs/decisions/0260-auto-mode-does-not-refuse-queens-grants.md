# 0260 — Auto mode does not refuse Queen's grants

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator, who confirmed the Queen scope spec
  (`docs/specs/queen-scope.md`) as written on 2026-12-11. Its section "Auto
  mode" says: Queen's grant and hand-off tools get an allow rule, Swarm's own
  checks still decide, and nothing else of hers is loosened. This ADR builds
  part 6 of its "To build" list.
- Builds on: ADR 0158 and ADR 0203 (which cards are Queen's to grant), ADR 0243
  and ADR 0257 (handing a card on).

## Context

Claude's auto mode asks a classifier before most tool calls. It refused some of
Queen's grants, so cards that were hers waited or went to the operator.

Measured in the managed Queen's own sessions on one Hive, over the 30 days
before this ADR:

| Her call | Calls | Refused by the classifier |
| --- | --- | --- |
| Grant a command card | 1,326 | 37 |
| Hand a card to the operator | 1,030 | 0 |
| Message a worker | 9,994 | 33 |

The refused grants were mostly staging and production deploys and slot swaps of
reviewed work, which ADR 0203 gives her.

## Decision

1. **Two exact allow rules.** While the operator lets Queen grant command cards
   (ADR 0158), her settings file lists `swarm_grant_command` and
   `swarm_hand_command_to_operator` under `permissions.allow`, named under the
   server name her config uses. Claude settles such a rule before the classifier
   is asked.
2. **Only for her, and only while that setting is on.** The rules are written
   when her session starts. With the setting off, or for any worker, none is.
3. **Nothing else.** Her messages to workers, and everything else she does,
   still go to the classifier.

## Choices

- **An exact tool rule and not a rule in words.** ADR 0131 and ADR 0146 added
  sentences that the classifier reads. It can still refuse after reading one.
  Here the spec wants Swarm's checks to decide, so the classifier is not asked.
- **No worker engine build.** The spec expected one. The engine has merged
  `permissions.allow` from this file since workers got system access levels, so
  the app alone carries the change.

## Consequences

- **The classifier no longer reads any grant, right or wrong.** A worker's run
  of a granted command already skips it (ADR 0129). What stands between a card
  and its command is now Queen's review and Swarm's checks: the operator's
  reasons, the pinned script, the one run, and the card's task and session.
  Those checks are unchanged.
- It takes effect when Queen's session next starts. A running session keeps the
  rules it started with. If the setting is turned off while she runs, the rule
  stays until her next start, but Swarm refuses the grant itself at once.
- Her messages that carry a go can still be refused by the classifier. That was
  33 messages in 30 days, and the spec leaves it as it is.
- The hand-off basis `auto_mode_refused` (ADR 0243) stays, for a session that
  has not restarted yet.

## Tests

`agent.rs`: the two rules are in Queen's file only while the setting is on, under
the server name her config uses; turning it off removes them at the next start;
a worker never gets them. The existing tests cover the file's other writers.

Probed with Claude Code 2.1.346 in auto mode, against a stand-in server whose
tools only write a log line. Each figure is how long Claude took to decide the
permission:

| Call | Without the rule | With the rule |
| --- | --- | --- |
| Grant | 3,780 ms and 2,569 ms | 1 ms and 1 ms |
| Message a worker | not run | 2,948 ms, so still classified |

The classifier allowed the stand-in grant without the rule too, so the probe
shows that it is no longer asked, and not a refusal turned into a pass.
