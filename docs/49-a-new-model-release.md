# A new model release: what Swarm still needs to tell it

Swarm steers the model its workers and Queen run with text and with refusals.
Some of that was written for an older model, and a newer one can do worse for
carrying it. Anthropic's "Unhobbling agent harnesses" (December 8, 2026) makes
that case. This is the review to run when the model changes, and the result of
running it once.

Run it when the Claude model a worker or Queen runs changes. Who runs it each
time is an open question for the operator: see "Who reviews what Swarm tells a
new model" in [the open questions](09-open-questions.md).

## What it covers

Five places steer the model:

| Place | Where it lives | Its limit |
| --- | --- | --- |
| Each role's standing brief | `standing_brief` in `crates/swarm-api/src/agent.rs` | 3,900 characters of the 4,096 a session keeps (ADR 0192) |
| Queen's procedures | the `*_GUIDANCE` and `*_BRIEF` texts in `agent.rs`, sent once per conversation (ADR 0279) | none |
| Tool descriptions | each `tool(...)` in `agent.rs`, read when the tool loads | none |
| The `swarm` plugin's skills | `crates/swarm-api/skills/*/SKILL.md` | 60 lines each (ADR 0199) |
| Refusals that teach | a refusal from the server or the grant mod whose message says what to do instead | none |

These stay whatever the model does, because they limit what an agent may do,
not how well it works:

- who may approve, merge, release or deploy;
- what only the operator's own credential can change;
- the merge check (ADR 0179);
- the timed no on a prompt nobody answers (ADR 0275).

The brief's rules that the operator said must never depend on a skill, such as
"Queen is not the operator", also stay (ADR 0192).

## The review

For each item in the five places:

1. **What was it added for?** Read its comment and its ADR's Context. An item
   that names no reason is a candidate to cut.
2. **What does it cost?** In characters:
   - the brief, on every session;
   - Queen's procedures, once per conversation;
   - a tool's text, each time the tool loads;
   - a skill, when it is used.

   A refusal costs nothing until it fires.
3. **Does the new model still need it?** Name the number that shows the
   behaviour it steers, and read it for the last 7 days. Examples: refused calls
   of that kind, Queen's runs that end unfinished, or tasks that show the
   mistake the rule names.
4. **Decide:**
   - **Keep** it while the behaviour is still seen.
   - **Trial** its removal when the behaviour is not seen. Write down the
     number before, read it again after at least 3 days, and say up front what
     rise undoes the change. The Check on ADR 0279 has this form.
   - **Cut** it once a trial shows it is not needed.
5. **Ask the operator before cutting.** Send the trials on one card. Nothing is
   removed without their answer, as with the audit of December 11.

## First run: Claude Opus 5.5, December 12, 2026

The audit of December 11 already ran Anthropic's prompt and harness audits over
the briefs, the skills and Queen's prompt. The operator approved all four groups
it found, live on 2026-12-12:

- ADR numbers and shouting capitals are out of briefs, procedures and tool text;
- Queen's review prompt names its outcomes and its authority;
- prompts no longer ask for a full local test run;
- Queen's procedures come once per conversation.

This run starts after those.

| Place | Measured | Verdict |
| --- | --- | --- |
| Standing briefs | Within 3,900 characters per role, held by a test | Keep: the authority rules ADR 0192 requires |
| Queen's procedures | 25 texts, 28,357 characters, once per conversation since 18:41Z | Measure first: the Check on ADR 0279 reads her refused calls and unfinished runs on December 15. Cut nothing before it reports |
| Tool descriptions | 72 tools. The 71 written as one string total 49,661 characters, the largest `swarm_list_coordination_attention` at 2,331. `swarm_transition_task` is built from parts, about 7,500 characters | Trial candidate: `swarm_transition_task`. Its number is refused transitions per 100, by reason, before and after |
| Skills | 6 skills, 30 to 55 lines, 1,720 to 2,506 characters | Keep: each loads only when it matches, and all are within their limit |
| Refusals that teach | Not counted: Swarm does not record refusals by kind | Gap: until it does, the next run cannot tell which refusals still fire |

Nothing was cut in this run. The one trial candidate and the gap go to the
operator with the open question.
