# 0364 — Only the operator's press posts what others read in Jira

- Status: Accepted
- Date: 2027-01-02
- Decided by: the operator, in the Swarm Next worker's terminal: "Again. Why
  are items being posted without my approval. This is Jira." It was their
  second report in a day.
- Supersedes: ADR 0258. Queen no longer posts a drafted reply.
- Amends: ADR 0361, which kept ADR 0258 as an exception and let agents comment
  freely outside service desk projects.

## Context

ADR 0361 stopped agents posting what a requester reads, with one exception: the
"Queen posts ticket updates" setting. That setting was on. Queen posted a
worker's drafted reply as a "done" update three minutes after it was drafted,
while it waited in the operator's Needs you. She kept to the rules she was
given. The rules were wrong: the operator had been told twice that replies wait
for them.

Two other ways stayed open. In a project with no staff-only notes an agent's own
comment went straight to everyone there. And the routes behind the operator's
buttons took any request from this machine, so an agent could have pressed one
and been recorded as the operator.

## Decision

1. **An agent posts staff-only notes and nothing else,** in every project and at
   any hour. Where a project has no such notes, an agent posts nothing.
2. **Words other people read are drafted,** and only the operator's press on
   that draft posts them. There is no setting that changes this.
3. **The press takes the operator's own credential.** Posting a reply, posting a
   comment from a task, and sending any waiting draft no longer accept a request
   because it came from this machine, as ADR 0247 already has it for orders.
4. **Storage has no call that takes an agent's public words.** An agent's path
   can only queue a staff-only note, so a new tool cannot reopen this by
   mistake.
5. **The setting, its page, its review text and both of Queen's tools are
   gone.** She reads waiting drafts with the tool that lists every draft.

## Consequences

- A ticket fixed overnight is answered when the operator next presses. ADR 0258
  existed to avoid that wait, and the operator has chosen the wait.
- In a project that is not a service desk, an agent's progress comment waits for
  the operator too.
- The two tables of ADR 0258 stay, unread. What Queen posted is in each task's
  activity. Her daily summary no longer counts Jira updates.
- Replies still carry an always-empty `queen_may_post_as` for pages opened
  before this change. Owner: Swarm. It goes in the release after the one that
  carries this decision.
- Tool surface 102. No schema change. The worker engine does not change.
