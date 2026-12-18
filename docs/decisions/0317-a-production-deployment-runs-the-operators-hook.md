# 0317 — A production deployment runs the operator's hook

- Status: Accepted
- Date: 2026-12-18
- Asked for by: the operator, on 2026-12-18 at about 15:57Z, looking at an
  outside tracker that still said "being built" for work already in
  production: "We can have swarm do it". The operator then chose, from two
  questions, a hook script Swarm runs over Swarm calling the tracker itself,
  and moving items even when that emails someone, with the tracker's reports
  left to the person who triages them.
- Relates to: ADR 0213 (which deployments complete a task), ADR 0216 (what
  names production).

## Context

A team checks finished design work in a tracker outside Swarm. Each item
there names the Swarm tasks filed for it, and it reads "being built" until
someone sets it "ready to check", which tells the person checking it to look.
Nothing set it when the work shipped. On 2026-12-18 the tracker held 41 items
at "being built", 15 of them naming a task, and another session found 46 such
items with no open work behind them. The board lagged by however long it took
a person, or an agent's polled job, to notice.

Swarm knows the moment work ships: the worker records the production
deployment on the task, and a whole-task record completes it (ADR 0213).

The tracker is one organization's own application. Its address, its key and
its rules belong to that organization, and this repository is public.

## Decision

1. **The operator names a program for a folder.** A JSON file beside
   swarm.env, `deployment-hooks.json`, or the file `SWARM_DEPLOYMENT_HOOKS_FILE`
   names, lists hooks. Each hook has a name, a folder, a program and the
   program's SHA-256. It is read again on every pass. Without the file, no
   hook runs. The contract is in docs/deployment-hooks.md.

2. **A whole-task production deployment queues one run.** The run is queued
   in the transaction that writes the deployment row: a record that delivers
   the whole task and whose environment names production (ADR 0216). A part,
   staging, a development build or a release tag queues none. The same record
   made again finds its run already queued. Deployments recorded before this
   step queue nothing.

3. **A pass every 30 seconds runs what is queued.** The hook whose folder
   holds the task's folder runs in the task's folder. A task under no hook's
   folder is passed by without a word. The pass runs at most five hooks and
   starts none once it has run a minute, and each run is stopped after a
   minute.

4. **A hook gets only what it needs.** Its environment is cleared, then
   given `PATH`, `HOME`, the database path and the run's own variables: the
   task, its folder, the deployment, and the try number. The API's tokens do
   not reach it, so a hook fetches any key it needs itself. A program whose
   SHA-256 is not the one configured does not run.

5. **What the hook prints goes on the task.** Exit 0 with output writes one
   history line by Swarm naming the hook. Exit 0 with no output writes
   nothing. A failure is tried again after a minute and after five more, and
   the third failure says on the task that Swarm stopped. A program that does
   not match its digest, or a task folder that is gone, is said on the task at
   once and not tried again. A run the API left running is claimed again ten
   minutes later, so hooks must make each write only when it is still needed.

6. **A hooks file that cannot be used holds every run.** A file that is
   unreadable, malformed or names a bad hook stops the pass before it claims
   anything, and says so in the API's log. The runs wait until the file is
   fixed, and nothing is lost to a typo.

## Consequences

- The tracker's hook is the organization's own script, kept with its
  configuration outside this repository. It reads the tracker's items, moves
  an item to "ready to check" when every task it names is done, and prints
  what it moved. Reports stay with the person who triages them: the hook
  prints which ones are tied to the task, and does not set them.
- A worker on the same machine can edit the hooks file, as it can edit
  swarm.env. A hook gains it nothing: the hook runs without the API's
  secrets, and the worker could run the program itself.
- Schema 276 adds `deployment_hook_runs`. It is the 14th background service.
  No agent tool changes. No change to the worker engine build.

## What it was weighed against

- **Swarm calling the tracker itself.** Simpler to watch, but it puts one
  organization's API and key into a public product. The operator chose the
  hook.
- **Polling the tracker from an agent.** That is what ran until this step, on
  command cards. It lags by the polling interval and costs an agent's turns.
- **Scanning deployments with a cursor instead of a queue.** It needs a
  starting point and loses a run to a crash between the deployment and the
  scan. A row queued with the deployment does neither.
- **Passing the API's environment through.** Every integration's token would
  reach a script that writes to production.

## Removal condition

None.

## Check

Over 7 days of a development Hive with a hook set: `deployment_hook_runs`
rows created after the deployment. Pass when every row is `done` or
`no_hook`, or `failed` with a history line saying why, and none is still
`queued` or `running` an hour after its deployment. An unseen case is
dropped.
