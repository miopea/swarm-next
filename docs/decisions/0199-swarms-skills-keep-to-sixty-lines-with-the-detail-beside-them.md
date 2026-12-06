# 0199 — Swarm's skills keep to sixty lines, with the detail beside them

- Status: Accepted
- Date: 2026-12-05
- Decided by: the operator. On 2026-12-05 they set a budget for every shared
  skill a session loads: about 60 lines, counted at 80-column wrap. Detail
  moves to a README beside the skill, so nothing is lost. They asked that
  Swarm's own skills meet it through Swarm's release. Shown the cut for each
  skill, they chose "Build as drafted", including `coordinate` as an index.
  They also chose to drop the checkpoint's co-author limit.
- Amends: ADR 0191, whose plugin held one file per skill, and ADR 0192, whose
  `coordinate` skill carried Queen's procedures in its body.

## Context

A skill's body is read each time the skill loads, and its description is read
by every session it is offered to. The operator's shared configuration now
fails a skill over 60 lines, counted as its budget check counts them: a
200-character line counts as 3, and a blank line counts as none. Swarm's skills
are compiled into the API, so that check never sees them.

Measured on 1.29.1:
- `coordinate` was 151 lines as Queen receives it, because her ten procedures
  are written into it.
- `swarm-checkpoint` was 62.
- `report-a-finding` was 60.
- The others were 51 to 58.

Most of what pushed them up is incident stories and argument, which a session
does not need in order to follow the rule. `swarm-checkpoint` also still
pointed at `/check` and `/commit`, which the fleet has retired.

## Decision

- **Each skill keeps to 60 lines** as its session receives it, counted as the
  operator's budget counts them. A test fails any skill over that.
- **A `README.md` is written beside each `SKILL.md`** in the worker's `swarm`
  plugin. It holds the stories and reasons the skill no longer carries. Each
  skill names its README in its last line. A session reads the README only
  when it opens it.
- **`coordinate` is an index.** It names each of Queen's procedures and when
  to read it. Its README holds the procedures, written from the same text each
  review's prompt carries, so the two still cannot drift. A test fails if a
  procedure has no index line.
- **Every rule, tool name and Swarm-specific fact stays in the skill.** The
  descriptions were cut to their purpose and trigger phrases. A worker's five
  went from 1,802 to 1,456 characters.
- **`swarm-checkpoint` validates with `/verify`** and commits in the project's
  own conventions. It no longer limits co-author lines, so checkpoint commits
  follow Claude Code's attribution rule like any other commit.

## Alternatives considered

- **Keep `coordinate` whole.** It is used rarely, so its size costs little.
  Rejected: the budget is the same for every skill. The index costs Queen one
  more read when she uses it.
- **Cut the procedures themselves.** They are also each review's prompt, so
  cutting them changes how Queen reviews. That is its own piece of work, not a
  skill budget.

## Consequences

- A skill reaches a worker at its next start, as before (ADR 0191), and the
  change ships with the API alone.
- A detail that only a README holds is read only when a session opens it. A
  rule that must hold every time belongs in the skill.

## Revisit when

- Claude Code loads a skill's other files by itself, or offers a way to
  attach detail that a session reads only on demand.
