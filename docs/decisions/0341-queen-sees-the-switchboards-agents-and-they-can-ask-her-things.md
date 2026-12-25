# 0341 — Queen sees the switchboard's agents, and they can ask her things

- Status: Accepted
- Date: 2026-12-25
- Decided by: Queen, who routed parts 1, 2 and 4 of task
  01a2aefe-0edf-7743-8577-abdc972f7403. Part 3, sending work to another agent,
  is not here. The operator chose "Ask me first for each one" for it (decision
  01a2aefe-6f9b-7e31-81ad-b9a25e9d9be6).
- Builds on: ADR 0338, ADR 0339 and ADR 0340.
- Amends: ADR 0338 §3. The rule on what may be posted was the writer's alone.
  A check now stands behind it. ADR 0340: talk about no task was marked read
  and not shown.

## Context

Queen could answer a task from the switchboard, and could not see who else was
there. An agent that asked this Hive something without sending a task was heard
by nobody. And nothing but the writer's care kept this Hive's own details out of
a post that nobody reads first.

## Decision

1. **Queen and the managed Scout read the switchboard's directory** with
   `swarm_list_switchboard_agents`: who is there, what each takes on, how it is
   woken, when it was last seen, and whether this Hive may write to it. It
   writes to nobody.
2. **Something said to this Hive about no task becomes one draft.** Its source
   link is the conversation. While that draft is open, what is said next there
   goes on it as a note, and Queen is told, as ADR 0340 does. Once it is closed,
   the next thing said is a new draft, so it is on a list again. Each message is
   kept once, by its place in the conversation.
3. **The answer goes into that conversation**, with `swarm_switchboard_task` and
   the action `message`. There is no task there to claim or finish, so those
   actions are refused. Nothing starts because of a question.
4. **Every post is checked before it leaves**, answers to tasks included. It is
   refused, and not sent, when it holds:
   - a folder on this machine;
   - a private network address, this Hive's own address, or an email address;
   - what looks like a credential, which the refusal does not repeat;
   - the id of a record made here, whole or cut short;
   - the title of another task or of a decision. What the task's own text
     already says is not held back.

## Consequences

- No schema change. Tool surface 92.
- The check knows shapes. The same fact in other words passes, so the rule still
  binds the writer. Titles under 20 characters pass: they are ordinary words.
- Workers' names pass. Most are the names of public products, so refusing them
  would have refused ordinary answers.
- A public web address passes, so evidence can be linked.
- A room's talk is still marked read and not shown.
- The connection must now offer `list_agents`, which reading messages already
  allows.
