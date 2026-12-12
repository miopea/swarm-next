# Open product questions

## Who reviews what Swarm tells a new model — December 12, 2026

[A new model release](49-a-new-model-release.md) is the review to run when the
Claude model a worker or Queen runs changes. It lists what in Swarm steers the
model, asks of each whether the new model still needs it, and sends any cut to
the operator first.

Open: who runs it each time? Two ways, and either could be wrong:

- **A standing duty of Queen's.** She sees each release as it reaches the Hive.
  The cost is one more procedure in her runs, which this same review is meant
  to keep short.
- **A task filed for each release,** for Swarm's own worker. Nothing is added to
  Queen's runs. The cost is that someone has to notice the release and file it.

Neither would be right if releases come too often for a review each, or so
rarely that the review is forgotten. Then the review would belong on a fixed
date instead.

## When a change Swarm makes to itself is accepted — December 12, 2026

Swarm has nothing that changes its own rules, prompts or playbooks, and
`docs/10-m0-evidence-review.md` keeps it that way. Two rows of the capability
inventory stay open: standing improvement loops and playbook synthesis.

Open: should either be built? If one is, these conditions hold from its first
version. The operator asked for the first five, and the last two come from the
same source:

1. **The pass rate on known-good cases never goes down.** A change that lowers it
   is rejected, however much faster or cheaper it is.
2. **Noise is measured first.** The same cases run with no change at all, and a
   gain counts only when it is larger than what varies by itself.
3. **Old and new run several times each, in turn,** so that a slow hour does not
   count against one of them. Two runs each are too few.
4. **Nothing from the test is written into the change,** such as the case's own
   item, address or answer.
5. **It also passes similar cases it never saw.**
6. **It cannot edit the cases or what grades them.** A bad case is reported, not
   changed.
7. **A person approves the merge.**

They come from Ramp, which has agents improve the scripts that drive a browser:
["Browser Automation as a Code Optimization
Problem"](https://builders.ramp.com/post/browser-automation-as-a-code-optimization-problem),
December 7, 2026. There, one unchanged script took 110 seconds on one run and 198
on the next, and a change that was 46% faster was dropped because one function
failed once in the last check. Those are Ramp's numbers. Swarm has not measured
its own.

## Whether the operator's own Start holds a spare worker — December 11, 2026

**Answered by the operator on 2026-12-11: their Start goes through.** On the
card that asked, they chose "Let my Start through". Nothing changes: ADR 0250
already lets the press through, and this records that it is meant to.

ADR 0250 holds every wake of a spare worker that Queen or Swarm makes while a
"no spare workers" order is in force. It does not hold the operator pressing
Start on a spare worker: the order is the operator's own, and the press is the
operator acting on that worker directly. The press makes one exception without
lifting the order, which keeps holding every other wake.

It settles the Start button only. Answering a card is a separate path: ADR 0252
holds that wake, on the operator's ruling. Autostart and the return after an
engine update are not presses and were not asked about. ADR 0250 does not hold
them.

## Whether the ARM test job is a required check — December 11, 2026

ADR 0242 runs the Rust tests on a GitHub ARM runner (`rust-arm64`) on every
pull request. It is not one of the checks main requires.

Open: should it be? Required, a change that breaks the ARM build cannot
merge. The cost is that every merge also waits on the ARM runner, and an ARM
runner outage holds every merge. Not chosen silently: the operator said it is
their call.

## A Check task returned early — December 8, 2026

ADR 0222 refuses a Check task's result before it is due, because a fix is
read once it has run as long as its Check line says. The operator can still
move a Scheduled Check task to Ready early, as with any Scheduled task. Its
worker then cannot hand in a result, and blocks it again until it is due.

Open: should the operator's early return let the result be handed in now?
Not chosen silently, because the spec says nothing either way, and allowing
it lets a check be read before its fix has run its time.

## The grant mod sends only commands that spell a merge — November 25, 2026

ADR 0190 has the grant mod look for "merge" as bash may spell it, with
quotes and escapes taken out, before it sends a gh or curl command to the
merge gate. A merge spelled only through an expansion whose text never
spells it, such as a brace list, a glob or a curl URL pattern
(`.../pulls/5/mer{ge,}`), is never sent, so it passes. So does a GraphQL
request read from a file that a separate command wrote.

Open: should the mod send every gh or curl command to the gate? That closes
both. The cost is that every gh and curl command waits on the gate, and the
gate refuses a GraphQL request read from a file or from standard input it
cannot see, even when nothing mentions a merge, as
`gh api graphql -F query=@q.graphql`. Not chosen silently, because it
changes which everyday commands a worker can run.

## A command card whose script holds a secret — November 22, 2026

ADR 0187 keeps the text of a command card's script for whoever answers it,
and keeps none when a line looks like a secret, saying which line and what
kind. The card is still filed, and Allow still works.

Open: should Swarm refuse to file such a card instead, telling the worker to
read the secret from 1Password when the script runs? Not chosen silently,
because it changes how every worker files a card, and the scan's patterns
will sometimes flag a script that holds no secret.

## A Hive that does not want GitHub's asks — November 11, 2026

ADR 0170 brings in GitHub review requests and issues assigned to the operator
on every Hive whose machine has a gh login. There is no switch. The operator
asked for it on their Hive. A member's Hive gets it too after updating, and
drafts start arriving there for the member's own review requests and issues.

It also leaves out review requests made to a team the operator belongs to,
because the ruling was "mine".

Open: should a Hive be able to turn this off, and should team review requests
count? Not chosen silently, because either changes what arrives on someone
else's board.

## A draft parked on the operator's word — November 4, 2026

ADR 0154 stops an operator deferral covering Review. It still covers Draft, as
ADR 0135 chose. A draft covered that way has the same blind spot the Review task
had:
- the board shows a park and a wait only for Blocked work, so it reads "Draft,
  Queen's move" with no reason;
- it is not on the operator's list;
- nothing brings it back when the operator acts.

Its way out is narrower than Review's. Since ADR 0152, a draft moves to Blocked
only behind an unfinished prerequisite or a pending decision. A resolved "later"
is neither. So it cannot be blocked on a named operator wait.

No draft carried an operator deferral when this was read on 2026-11-04, so
nothing is sitting in it now.

Open: should a draft waiting on the operator's word be able to block on a named
operator wait, or should the board show its deferral? Not chosen silently,
because either changes what Queen can do with drafts.

## Settlement and the answer still to come — November 3, 2026

Since ADR 0150, the coordinator does not settle nothing-built Review work while
a message to its worker is still on its way. It cannot wait for a message
nobody has sent yet. From 2026-10-20 to 2026-11-04, Queen sent 7 messages to 7
workers within an hour after the sweep had closed their tasks. All 7 were
cancelled unread. A worker's handoff that asks Queen to act, such as approving
a merge, does not hold settlement.

Deployment closes do not wait either. ADR 0066 keeps them closing over
reviewer holds as an earlier operator decision. In the same period, 28 of the
327 deployment closes cancelled 38 messages Queen had queued to the worker.

Open: should a handoff that asks Queen to act hold automatic settlement until
she answers, and should a deployment close wait for a message on its way to the
worker? Not chosen silently, because the first keeps finished work in Review
on every such handoff, and the second reverses an operator decision.

## Messages to a worker stopped on a rate limit — October 23, 2026

Since ADR 0123 Swarm knows when a Claude worker's turn died on an API error,
and the roster shows it Blocked with the cause. Routing still treats the
prompt as free, so coordination messages are typed into a worker that will do
nothing with them until its limit resets. Claude keeps them in the conversation
and carries on after the reset, so nothing is lost, but the stale-work flag can
also fire on a worker that is only waiting for a reset.

Open: should delivery hold for a rate limit or a refused login until the next
turn, and should the stale-work flag skip a worker whose turn failed? Not
chosen silently, because holding changes when work reaches a worker.

## Genuine recommendations versus no preference — September 11, 2026

Approved by the operator on September 11, 2026; implemented, tested and activated
on production dev and WSL as5439a9f8. Queen may explicitly report **No preference** when there is no
meaningful basis to favor an answer. Genuine recommendations remain highlighted.
This must not add a fake answer button, select an answer for the operator, or
change existing decisions retrospectively.

Live fictional decision
01a09071-fd93-7512-b348-ef3790b438bb says there is no basis to prefer A or B,
but the required suggested_action forced an alphabetical placeholder. Needs You
labels it Queen recommends. This is a
truthful recommendation contract change, not permission to omit needed options,
change operator answers, or grant authority. The demo also mentioned cancellation
only in details, not as a quick action; that branch was not exercised.

## External-wait presentation between Queen reviews — September 11, 2026

**Answered by the operator on 2026-09-18, in an interview run in the worker
session: show a checked external wait as a hold, with explicit Last checked
wording, instead of re-raising it to Queen every run.** Fresh evidence is still
required before any action. Built on 2026-12-12 (ADR 0267).

PROVENANCE, AND IT IS CHECKABLE THIS TIME. Decision
`01a0b73f-1263-7e73-9095-a0ef13c3dd9e` is resolved with `answered_how` of
`in_their_own_words`; the operator's words there are "/interview me in the
worker". That interview was then run in this session and the operator chose this
presentation, and separately chose to rescope the gated ticket (below).

⚠️ AN EARLIER VERSION OF THIS SECTION, COMMITTED AS 3361141f, CLAIMED THIS WAS
ALREADY ANSWERED AND IT WAS NOT. That text was written from a compacted summary
of a working session rather than from any record, and the words attributed to the
operator were verbatim the proposal below — a proposal promoted to a ruling by
the thing that wanted to act on it. Retained here as a warning rather than
erased: a recollection is not a record, and an answer belongs in this file only
with a decision id or a quotation that can be checked.

## What was measured before asking, because it changed the question

Review receipts on the live board, by disposition kind, with the repetition each
has accumulated:

| kind | receipts | total re-review passes | worst single task |
| --- | --- | --- | --- |
| `insufficient_evidence` | 79 | 1093 | 90 |
| `external_condition` | 8 | 177 | 86 |
| `operator_deferral` | 28 | 115 | 29 |

So the question this section has been holding open covers `external_condition` —
eight receipts, about 13% of the repetition. `insufficient_evidence` is 79% of
it and is untouched by this presentation change. The operator's answer to that:
clear this gate AND retarget the gated ticket at `insufficient_evidence`, which
is where the cost actually is.

## The mechanism, for whoever implements it

`queen_review.rs:766` honours a receipt with
`kind='operator_deferral' OR (kind='external_condition' AND run_id=?2)`. An
operator deferral therefore survives across runs and an external condition does
not — it is scoped to one run and re-raises on the next. That single clause is
the behaviour this answer changes.

ADR0082 currently returns a previous external condition to Queen's visible queue
immediately between review runs, even when its local evidence still matches.
Live Watchfaces rows show this despite a recent check. The accepted
presentation: keep these under Dependencies / holds with explicit Last checked
wording between runs; still require fresh evidence before action.
Missing/changed evidence and insufficient-evidence investigations remain Queen
work. This changes no task owner, permission, review coverage or execution rule.

⚠️ WHAT THE ANSWER DOES NOT DO. It settles PRESENTATION only. It grants no
permission to act on stale evidence, moves no external wait out of Queen's
ownership, and does not alter ADR0082's rule on when fresh evidence is required
— a hold shown under Dependencies is still a hold.

## Keeper management authority — September 10, 2026

Resolved: the operator approved joining as consent to Apiary-wide Keeper
management while retaining the local task system. Swarm shared tasks form the
baseline; Jira is optional and no Jira project is required. See doc98 and the
superseding decision in ADR0097. Individual machine/terminal capabilities and
persistent transport still need explicit design; do not infer arbitrary remote
commands or treat transport as authorization. The Apiary tab must show current
capabilities, missing setup/actions, optional enhancements and Keeper-owned waits.

## Native answer correlation — September 10, 2026

The native AskUser callbacks observed in isolated Claude sessions carry a
provider invocation ID and question snapshot, but no Swarm decision ID. Final
result verification and private exact-ID source binding are now implemented
locally; the application has no approved invocation-to-decision assignment path.

Resolved by the operator: Queen may explicitly link a verified terminal answer
to a pending Needs You decision using both full immutable IDs and an exact full
question/options match, with an audit record. Ambiguous applicability stays open.
This is not semantic matching or a worker-authored operator claim. Human-origin
and final-result verification remain prerequisites; linking cannot grant new
permission or bypass existing resolution validation. Per-link operator approval
is not required inside this exact approved boundary.

This question concerns who may establish applicability, not whether stored
source text itself proves human authorship. Do not activate reconciliation while
the provenance, audit and end-to-end resolution implementation remains incomplete.

## Pending narrow maturity proposals — September 9, 2026

These do not reopen the approved interview. Responses have been requested in the
operator task; no approval is inferred while the operator is away.

- May Queen attach an existing authenticated composer submission to a task as
  evidence for a deferral? Proposed boundary: audited exact-ID link only when the
  original words clearly cover that task, with ambiguity unresolved. This grants
  no new authority, claims no delivery, and does not automatically answer Needs You.
  Direct terminal/AskUser correlation remains separate implementation work.
- Whether to proceed with the proposed opt-in Claude background-agent prototype
  for native execution evidence. It is not permission to replace current workers'
  interactive execution mode or to treat a Stop hook as proof of quiescence.
  ADR 0085's automatic-maintenance requirements remain unchanged.

The BFG Admin attachment route is a contract-coordination question, not a request
to approve customer sending. BFG Admin owns sending and its operator approval.

## BFG Admin integration follow-up — 2026-09-06

The operator approved the integration scope in section 1 of the maturity plan.
The full forwarded requirement is now received: prevent duplicate ingestion and
reply loops, show failures/retries, and test with fictional messages. No product
clarification remains from the truncated message. BFG Admin owns contract
evolution; its worker confirmed the authoritative operator-conversations-v1 and
fleet-feedback-onboarding documents. Coordinate attachment/source-link schema
additions and non-email reply channels before implementation. Do not invent a
generic ingress or bypass operator-only triage authorization. These are integration
contract gaps, not a reopening of the completed original interview.

Resolved by operator: all Hives submit to the same shared support source, with
email as the only required contact identity. No BFG account or access to private
customer Hives is required. The central source provides Admin's privileged
conversation resource; Admin owns triage and operator-approved responses. Preserve
additional sender identity where supplied, without fabricating unavailable fields.
Submission and diagnostic sharing remain explicit. Public submission does not
authorize reading other conversations or private diagnostic bundles.

Status: **Original dogfooding set closed 2026-08-22; maturity reconciliation resolved 2026-09-03**

## Daily-driver maturity reconciliation — 2026-09-03

The new maturity interview is complete. Its scope and phase candidates are in
[the maturity plan](45-daily-driver-maturity-plan.md). Final reconciliations with
prior decisions/current behavior are resolved as follows:

1. **Resolved:** safe conversation recovery first, then provider-native
   `--continue`, then a clearly identified fresh session as the final fallback.
   The operator can use the provider's resume command from that session. Mandatory
   confirmation before starting fresh is not required by the final answer.
2. **Resolved:** reliable machine-checkable completion evidence needs no mandatory
   Queen pass. Queen handles exceptions, conflicting evidence, and judgment;
   unsupported worker self-approval is not verification.
3. **Resolved:** no blanket twelve-hour blocked escalation. Queen elevates when
   she cannot move the work and needs the operator, not when a timer expires.
   Age belongs in Queues/diagnostics; resolved issues do not need operator attention.

Delivery order and implementation/commit authorization follow full-scope review.
These questions do not reopen the resolved original dogfooding answers below.

The primary operator accepted the recommendations below on 2026-08-10. The
remaining questions should be answered by side-by-side dogfooding rather than
by rebuilding legacy behavior in advance.

## Resolved for implementation

1. **First provider: Claude Code.** It exercises the current primary Swarm
   workflow. Codex follows after the terminal/session contract passes recovery
   and soak tests. Its adapter now preserves the provider boundary: Codex owns
   its thread identifier and recovers the latest cwd-scoped thread with
   `codex resume --last`; Swarm does not manufacture a Claude-style UUID.
2. **Terminal retention: time and byte bounds.** Use a small in-memory journal
   for fast resume plus bounded on-disk history with time and byte eviction.
   Set exact values from a representative output trace and soak test, not
   intuition.
3. **First usable milestone: terminal-first vertical slice.** Prove two-worker
   switching, browser reload, API restart survival, and bounded memory before
   introducing the task board.
4. **Organization shape: personal Hives with optional Apiary federation.** One
   operator owns one Hive and personal Queen. Keeper owns the Apiary; optional
   Stewards receive explicit Hive, project, and capability scopes.
5. **Membership: exclusive and non-migrating.** A Hive belongs to zero or one
   Apiary, leaves before joining another, and never moves shared tasks between
   Apiaries automatically. A safe sole-Hive collapse is explicit.
6. **Provider authority: one immutable backend per Apiary.** Jira-backed ships
   first and every Hive talks to Jira directly. Native later owns a complete
   provider-work protocol; backend conversion is rejected. Swarm-generated
   coordination tasks are distinct: Keeper is canonical and members poll its
   ordered feed in every Apiary.
7. **Team execution: distributed, not one shared Linux account.** Hives retain
   repositories, provider identity, terminals, and execution nodes. Apiary
   coordinates shared tasks and policy.
8. **Jira: project-scoped distributed synchronization.** Every Hive uses its
   operator Jira identity. Keeper promotes Apiary projects after readiness;
   Hives see and claim shared work without routine Keeper approval.
9. **Primary mobile surface: Android Chrome/Edge PWA.** Mobile includes the
   complete product workflow, provider-aware controls, long-form voice input,
   presence, and actionable push notifications.

## Defaults we can safely start with

- One local operator and one Hive. Apiary identity exists in the model but
  federation UI and distributed coordination follow the local dogfood slice.
- Tasks require title, workspace, state, and optional assignee; richer metadata
  waits for observed need.
- Live terminal sessions survive browser and API restarts. Worker profiles also
  recover Claude conversation context after stop, crash, or reboot: exact
  session identity for new profiles and workspace `--continue` for migrated
  profiles whose exact identity is not known.
- Provider-native permission policy owns tool approvals.
- No production history import in the first slice; legacy remains readable in
  the old application.
- Desktop and Android Chrome/Edge PWA are required dogfood surfaces. Desktop
  terminal recovery remains the first implementation gate.

## Answered by dogfooding

Answered by the primary operator on 2026-08-22, after running Swarm as the
daily driver and installing it on a second machine. These were deliberately not
answered in advance; each one is now answered from use rather than from
planning.

3. **Durable workers earn their place, and what they own is a repository.** A
   worker is a long-lived identity tied to one repository, carrying context
   across days and sessions. Provider-native subagents are within-session
   fan-out. They are different jobs and both stay — a subagent cannot be woken
   next week to continue what it was doing.

4. **No groups.** Thirty-one workers on the roster and search plus ordering has
   been enough. A grouping is a taxonomy to maintain and a second place for a
   worker to be filed wrongly, and neither organisation nor bulk action has
   been missed in practice.

5. **The coordination set is complete**: finding, blocker, handoff, decision,
   and task-state change. Nothing has been missing through heavy use. Worth
   holding to, because adding an event type is adding a way for two agents to
   talk to each other, which is precisely what Legacy got wrong.

6. **A recorded deployment is the whole verification policy.** It is a fact in a
   table rather than an opinion, which is why the coordinator can act on it
   without a model call. Anything beyond it — judging whether the work did what
   the task asked — is the noisy model judgment this question existed to avoid.
   Not even a deterministic second check for now.

7. **Live Jira synchronisation matters now.** The developers share a Jira board,
   so two Hives will contend for the same tickets, and the accepted Apiary
   ownership and claim model has something real to be validated against. This is
   the one answer here that implies work rather than closing something: it says
   the claim model is about to be exercised for the first time by people other
   than its author.

8. **Legacy is retired when every live workflow has run here first.** Jira
   intake, email replies and deployments all running on Swarm for a period with
   Legacy idle rather than merely available. Not a fixed window: idle-in-fact is
   the evidence, and a duration with Legacy still quietly serving something
   would not be.
