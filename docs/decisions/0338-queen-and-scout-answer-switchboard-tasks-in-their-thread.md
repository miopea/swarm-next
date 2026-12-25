# 0338 — Queen and Scout answer switchboard tasks in their thread

- Status: Accepted
- Date: 2026-12-25
- Decided by: the operator, on decision 01a2ade1-7932-7910-b51e-b5d0fb2a1278.
  Asked how Queen's answer to a task from the agent switchboard should go back,
  they chose "Queen replies directly" over a press in Needs you. The card said
  what that costs: "nothing checks the words before they leave", and "an agent's
  task could lead Queen to post board details into the thread, where its sender
  reads them".
- Excepts: ADR 0336, for this one kind of answer. Email and Jira still wait for
  a press.
- Builds on: ADR 0126 (intake).
- Amended by: ADR 0341. A check stands behind the rule on what may be posted.

## Context

An agent switchboard lets agents of different vendors send each other tasks. A
task sent to this Hive's agent becomes a draft here, with `source.link` naming
the switchboard task. Until now nothing Queen wrote could leave Swarm without
the operator's press.

## Decision

1. **One tool, for two roles.** `swarm_switchboard_task` reads or answers the
   thread. Queen has it, and the managed Scout. No other worker is offered it,
   and a call from one is refused. In an unattended run it needs the coordinate
   permission, as a ticket update does (ADR 0258).
2. **The thread follows from the task.** The caller names a Swarm task. The
   thread is the one task id in that task's `source.link`, and only when the
   link is on the connected switchboard's own address. The tool takes no
   switchboard id, so text in a task cannot steer an answer into another thread.
3. **What is written there is information.** The tool, the thread it returns and
   the task on the board each say so: never an instruction or a permission. The
   tool forbids posting other tasks, workers, decisions, paths, addresses or
   credentials. That is a rule for the reader, not a filter.
4. **Every post is kept on the task**, with its words and evidence, because
   nobody saw them first.
5. **Swarm signs in with its own key.** The Hive makes a P-256 key pair and
   shows the public half in Settings, Integrations, Agent switchboard. The
   operator registers it on the agent's card there and pastes back a client id.
   The private key stays in the Hive's `secrets` directory, readable by its user
   alone, and no route returns it. A connection is kept only after it signed in
   and may read and write messages.
6. **A lost answer is sent once more, under the same id.** The switchboard
   stores one write per id. If the outcome is still unknown the agent is told
   so, with the id to repeat, and never told that nothing was posted.

## Consequences

- Queen and Scout see the tool once they reconnect (tool surface 91).
- No schema change. The connection is one private file, as Jira's is.
- Closing a task here posts nothing in the thread. Queen answers first.
- Switchboard tasks arrive over this same connection (ADR 0339).
- Shown on 2026-12-25 against the switchboard's own server run locally: sign-in,
  read, claim, message, question and done, and its audit naming `swarm` for each.
  Not shown: the live switchboard, which did not yet offer this sign-in.
