# ADR 0067: Task messages have durable delivery ownership

Status: Accepted implementation decision under QUEEN-01 and QUEUE-01.

Amended by ADR 0271: a message still waiting is also delivered when its
recipient reads it in the task's history, and is then not typed.

Amended by ADR 0305: a message a busy Claude worker's terminal cannot take is
held by the engine and handed to the worker after its next batch of tool
calls. A message held behind other Active work is named there in one line,
and still typed at the break.

## Decision

Keep immutable task-message history separate from its delivery lifecycle. A
message and its outbox row are committed together. At most 4,096 unresolved
deliveries may be admitted; overflow refuses the new transaction without losing
older work. Each pass claims at most 16 messages, recording a unique claim and
the exact live recipient session before any terminal submission.
Only one batch per terminal may be in flight. Selection gives each recipient a
turn before filling additional slots, retains that recipient's message order,
and rotates equally positioned recipients by prior claim count rather than time.

Queued, dispatching, delivered, uncertain, rejected, cancelled, and resolved are
distinct states. A claim completion must match both its identity and session.
Only a definitive pre-write deferral returns it to queued. Transport ambiguity
and interrupted claims become uncertain, never automatic retries. Rejection is
visible for Queen's inspection rather than an endless retry loop. Terminal
acknowledgement does not prove provider comprehension or task completion.

Queen owns reconciliation. She may explicitly resolve an uncertain or rejected
delivery after retrieving its durable content, or authorize one retry with a
recorded reason and acknowledgement of duplicate risk. Resolution is not a
fabricated terminal acknowledgement. The command is fenced by the observed
claim ID. No elapsed-time threshold promotes this to Needs You; Queen escalates
only when she cannot move the work within existing authority.
Uncertain and rejected message deliveries contribute to the existing conductor's
actionable count and bounded fingerprint (at most 64 delivery identities, never
their text). A changed claim is new evidence even at the same timestamp. Settled
deliveries disappear from that input. Existing enablement, active-run, engagement,
and autonomy gates remain in force; reconciliation requires coordination authority
during an unattended run. The per-run brief names this recovery responsibility.
Committed non-deferred delivery results wake control-feed waiters once per batch;
an unchanged queue or ordinary deferral does not manufacture a refresh event.
At the beginning of an exclusively owned dispatcher pass, remaining dispatching
claims are abandoned by the previous owner and become uncertain transactionally
with a feed event. This also recovers a cancelled pass or failed result save
without restarting the API. The owner lock, not a timeout, proves the earlier
pass is no longer submitting. Recovery failure prevents new submissions.

Superseding a linked review request cancels only its queued delivery, in the
same transaction as the ownership change. Ordinary task questions are not
assignment-bound review requests. A claimed request may already be in flight;
preserve that uncertainty rather than claiming cancellation recalled bytes.
An old queued request never becomes eligible again when an assignment returns.
An explicitly correlated answer retrieved from history also cancels the queued
question in its transaction; answering before terminal delivery must not cause
the same question to arrive later.

Schema 134 backfills delivered history as delivered and remaining old messages
as queued: the old implementation did not record ambiguous attempts, so their
historical delivery cannot be reconstructed. API startup, not arbitrary age,
recovers interrupted claims. Existing terminal protocol and independent worker
lifetimes remain unchanged.

## Acceptance

### Recovery keeps delivery evidence beside current terminal observations

The bounded active-work recovery view includes the latest Queen request to the
exact task/worker pair, with message ID, delivery state and delivery session.
At most one message is selected for each of the existing 32 observation candidates;
message bodies are not copied into this projection. No recorded message and an
unavailable storage observation remain distinct. A delivered message on an ended
session is not pending transport, but provider history may retain it. Queen must
inspect the actual exchange and progress before asking for same-task continuation;
neither a delivery receipt nor a resting terminal proves work resumed. This
projection cannot authorize replay, clear a blocker or bypass guarded delivery.

Queen's recovery response may also include the last 1,600 rendered characters
of the exact current terminal for an unchanged Active task. This uses the same
already bounded host snapshot, not provider-history files or another polling
loop. Only positively resting terminals without visible background work qualify.
The current session and operator engagement are rechecked after observation;
an engaged terminal or visible unsent input is excluded. Other workers cannot
call this Queen-only tool. The excerpt is untrusted worker output, not verified
operator authorship, permission, a complete conversation or completion evidence.
It is not included in general diagnostics, telemetry or control-room events.
This honors the operator's shared worker/Queen context policy while allowing
Queen to spot a final question that was never recorded on the task. Resolving
that question still requires current task history and source-verified decisions.

The same observation exposes a tri-state `prompt_has_unsent_input` value. True
means preserve unsent input, false includes an empty prompt or a dimmed provider
suggestion, and null means the current resting session could not be verified.
The existing style-aware provider parser supplies this fact; stripped rendered
text cannot establish operator input or approval. This adds no terminal read or
delivery permission. Both prompt evidence and the optional excerpt use one
fresh profile check after the bounded snapshot observation.
The plain-text transcript ends before that same lowest provider prompt: the
current composer, wrapped suggestions and footer are excluded. Historical
submitted prompts remain. This prevents loss of terminal styling from turning
a suggested next message into apparent operator direction or worker progress.
The response identifies whether this composer boundary was found; absence is
not proof of a submitted instruction. Normal delivery guards remain unchanged.

The unsent-input guard examines all rows up to the provider's styled input-box
rule, not only the prompt's first physical row. Without a recognized box it
also follows physical wrap continuations. Suggestions remain excluded by cell
styling across these rows; ordinary typed text on any examined row holds
delivery. A bright typed line of rule characters cannot masquerade as the muted
provider border, and status text beyond the border cannot manufacture a draft.
Unboxed non-wrapped multiline layouts without a recognized provider boundary
remain a provider-validation limitation, not a claim of universal CLI support.

### Workers can read their own finished evidence

Task history uses the existing stable-worker ownership check also used by
finished-work evidence reads. Queen may read any task; a worker may read a task
whose durable assigned worker is itself, including after completion or replacement
of its process session. The bounded history read must not depend on membership
in a capped current-session work list. This grants no mutation, routing, review
approval or unrelated-task access. Reassignment to another worker changes that
ownership; this is not a new historical-participant access policy. Regression
tests cover completion, session replacement and denial of unrelated history.
The complete MCP history response includes activity, evidence, messages and the
returned review request. Every read uses that same durable ownership boundary;
an adapter-level regression must exercise the assembled response, not only the
activity service. The first live check exposed the two remaining current-session
filters on evidence and messages even after activity access had been corrected.

### A busy provider is not an unanswered question

Initial delivery observations distinguish Active, AwaitingOperator and Unknown.
Only AwaitingOperator records the open-question refusal; an unsent draft retains
its separate hold. Working and unknown states keep delivery queued without
inventing a question. Queen's preliminary readiness check follows the same rule.

Observed Active work clears earlier prompt refusals for that delivery subject,
without completing or cancelling the queued delivery. Unknown state does not
prove an older observed question resolved, so it neither creates a new question
warning nor clears the previous observation. Queues presents these records as
last unresolved observations, not proof of current state. Provider-question
classification still does not itself authorize a Needs You escalation.

### Terminal observation is not optional

Before any coordination input, the host must return a full snapshot of the exact
requested, running session. Delta-only output, a stopped process, a mismatched
identity or an unexpected response is a pre-write rejection, not evidence of an
empty prompt. Host errors retain their cause. A subsequent valid observation can
establish readiness; rejection never fabricates acknowledgement or starts a
delivery cooldown.

Recovery of an already-rendered unsent message also requires its exact marker
to belong after the latest prompt marker. A matching marker in older transcript
output cannot authorize Enter on the operator's current draft.

### Task-aware delivery holds

Task-message envelopes must not contradict the existing same-task recovery
contract by labelling every request a question rather than an instruction.
Continuation means only already-authorized work within its recorded gates;
the message does not alter assignment, lifecycle, scope or authority. Receipt
and acknowledgement remain distinct from execution and completion. Worker
reports go to Queen; Queen acts through her routing, review and decision tools,
not through a wrapper telling her to message herself. This presentation repair
does not implement the recovery-accountability obligations in ADR 0082.

Queue selection leaves a worker's cross-task messages queued while that worker
owns another Active task. A question about that same Active task remains eligible,
so continuing current work is not blocked behind an unrelated question. Queen's
inbox is exempt from this worker-task restriction because coordination is her job.

Immediately before contacting each terminal, the dispatcher rechecks every
group member's exact claim, current recipient/session, supersession, operator
engagement and unrelated Active work. Any held member defers the group without
writing, preserving the selected group's order. A failed evidence read rejects
the delivery for Queen reconciliation, not optimistic submission. These normal
holds do not create operator attention or a timer-based escalation.

**Addendum, 2026-10-15: a hold says what holds it.** The hold stays as decided.
What changed is that it now says why. Queen's four messages to RCG Networks, on
a blocked task and a review task, waited a day behind its Active SOA Phase A2b.
The surfaces that showed them then told Queen to reconcile a failed delivery,
and she wrote that she did not know why it had not landed.

- Every read of a message carries `held_behind`, which names the recipient's
  other Active task while that task holds a queued message.
- Queen's attention rows carry `held_behind` and the recipient's name.
- `swarm_message_worker` answers `queued_behind_active_task` at send time.
- The operator's Delivery paused card says which task the message is waiting
  for, and says that resending will not speed it up.

One SQL fragment states the hold for display. A test pins it to the
dispatcher's own selection: a message it names is exactly one the dispatcher
will not claim. Delivering through the hold, for example to a worker idle at
its prompt, would be a product change this addendum does not make.

**Addendum, 2026-10-18: a message that can never arrive is cancelled.** Four
messages to the removed My RCG worker, on tasks closed in September, sat queued
for six weeks and showed in Queues as live work. A message on a closed task to a
live worker would have been claimed and delivered. Each claim pass now first
cancels queued messages to a worker whose recipient was removed, or whose task
was completed, abandoned or removed, and records the reason. Claims already in
flight keep their own outcome, and the message stays in history. Messages to
Queen are not cancelled, because a worker's late report on finished work is
something she must still see.

This durable preflight is not a reservation held across asynchronous terminal
observation and input. The engine still owns live input/engagement protection.
An atomic task-admission fence across that interval remains open; passing these
tests does not prove that all cross-task races are eliminated.

Queen's send path also enforces recipient admission transactionally. Ordinary
task questions require the task's current assignee. The explicit
`scout_second_opinion` purpose is admitted only for the protected managed Scout
while Scout has an open session, no current operator engagement, and no Active
assignment. Refusal inserts no message. This prevents Queen guidance from
silently turning an arbitrary peer into a reviewer; the existing guarded
delivery preflight still rechecks changing work and engagement immediately
before terminal contact.

Verify transactional admission and rollback, bounded exclusive claims, session
and claim fencing, deferral, uncertain writes and restart recovery, explicit
Queen reconciliation, supersession without erased history, readable Queues
exceptions, and failure injection through the actual delivery adapter. Persistence
tests alone do not establish live provider receipt or complete this capability.
