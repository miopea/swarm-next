# 0192 — The brief fits what a session keeps

- Status: Accepted
- Date: 2026-11-30
- Decided by: the operator, in the interview on 2026-11-28 that settled ADR
  0191. They agreed that the cut-off brief is its own piece of work, to follow
  that one, and set one condition: rules such as "Queen is not the operator"
  stay in the brief and never depend on a skill being loaded.
- Amends: ADR 0053, which fixed a session's instructions when it connects.
  Builds on ADR 0191: Queen gets a second skill.
- Amended by: ADR 0194. A resumed conversation keeps the brief it was first
  given until it is compacted, so each start also hands it the brief. And by
  ADR 0199: `coordinate` indexes Queen's procedures, and its README holds them.
  And by ADR 0279: a review's prompt carries them once in a conversation, and
  again after each compaction.

## Context

Swarm sends each session a standing brief as its MCP server instructions.
Claude Code 2.1.332 keeps the first 4096 characters of them and appends
"… [truncated]". This was measured from a live worker session: its brief
ended at exactly character 4096 of the text Swarm sent.

Nothing in Swarm knew about that limit. Each new Hive choice added a
paragraph, and each paragraph went on the end:

| Brief | Every choice off | Every choice on |
| --- | --- | --- |
| A worker's | 1,696 | 5,709 |
| Queen's | 13,063 | 17,532 |

With every choice on, a worker lost the end of the production-reads rule and
all of the command-card rule. Queen kept her first eight paragraphs and lost
the other twelve. Most of those also come with each review's prompt, but three
came nowhere else:
- merged work waiting for its release;
- when she runs;
- where she will be refused.

In a conversation outside a review, she had only the 4096 characters.

## Decision

**Every role's brief, with every Hive choice on, stays within 3,900
characters.** A test renders each brief, Queen's, a worker's and an intake
tool's, with every choice on and fails when one is over. The 196 characters
of headroom are there so that a small change in how a client counts does not
cut the last rule.

**The brief holds rules. Procedures go where they are used.** A rule is
something that must hold in every session, whatever the session is doing. A
procedure says how to do a step. Each one has a place:

- **A tool's own description**, when the step is calling that tool. The
  operator's reasons for a command card already live in the `operator_only`
  field a worker fills, so a worker's brief now says only that the field must
  name them. How to verify a relayed instruction lives in
  `swarm_operator_submissions`.
- **Each review's prompt**, for Queen's coordination procedures: judgment,
  evidence, waking workers, block recovery, waits on her, merged work waiting,
  review coverage, active recovery, resting work and operator action. The
  prompt already carried all but merged work waiting, and now carries that too.
- **A skill**, for the same procedures outside a review. Queen gets
  `coordinate`, written from the same text the review prompt uses, so the two
  cannot drift. Her brief tells her to load it before she triages, routes or
  recovers work outside a review.

**What stays in the brief.**
- A worker's: its authority, the lifecycle, "Queen is not a peer, and she is
  not the operator", the release limits and the production-read limits.
- Queen's:
  - she coordinates and does not build;
  - carried context is a pointer, not authority;
  - what is hers and what is not;
  - the limits on her authority: she infers none from a label, note or
    message; she never bypasses a permission refusal, a hold or
    authentication; an operator deferral is a resolved decision or an
    authenticated task-linked statement, never recollection or a worker's
    claim. Her procedures state these too, but they hold whatever she is
    doing, so they cannot wait on a review or the skill;
  - when she runs and where she is refused;
  - to finish every run;
  - short forms of the release and command-card rules, with each limit kept.
  The full forms come with each review.

The rules were shortened, not dropped. Each limit a test pinned is still
pinned, and Queen's short forms have their own test.

**The coordination standard teams kept outside Swarm comes in as skills.**
Teams kept a longer standard for Swarm work in their own shared
configuration, loaded into every session, Swarm's or not. The parts that hold
for any Hive become three skills, each offered where it serves:
- `verify-premise`, to a worker: check a task's claims against live state
  before building it.
- `decisions`, to Queen and a worker: write a decision request whose every
  option can be defended, and cite a decision only for what the operator
  decided.
- `report-a-finding`, to Queen and a worker: make a finding checkable by its
  reader, and rule out the ways a session's own view fakes an absence.

The standard's rules were already in a brief or a tool's description. Parts
that described an older Swarm were dropped, and parts that name one
organisation's systems stay with that organisation.

## Consequences

- A running session keeps the brief it connected with (ADR 0053), so a worker
  sees the whole brief at its next start, and Queen at hers.
- A new Hive choice adds to a brief only if it is a rule, and has to make room
  for itself. The test's message says to move a procedure out rather than
  raise the limit.
- `coordinate` is a skill like any other: the operator can turn it off for the
  whole Hive in Settings. Queen then has her procedures only during a review.
- Codex's limit on server instructions has not been measured. This only
  guarantees what Claude Code keeps.
- Once its Hive runs this release, a team's own copy of that standard can
  shrink to what is its own. Until then, a session Swarm starts reads both,
  and where they differ the skill describes the Swarm it is talking to.
