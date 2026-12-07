# 0214 — Queen corrects a task's workspace

- Status: Accepted
- Date: 2026-12-07
- Decided by: the building worker, within the task's ask, for Queen's review.
  The ask offered two ways: let Queen correct a task's workspace, or let
  commit recording take a repository path. It left open which, and whether a
  workspace may change once work has started. The operator could already
  change it at any time: choosing a worker on a task points the task at that
  worker's workspace. So this adds no new behaviour for the operator.

## Context

A task's workspace says where its code lives. Two things read it:

- Commit recording reads a task's commits there first. Other configured
  workspaces are a fallback, and a commit found only in one of them is marked
  as found in another workspace, with no answer about the default branch.
- The release tag check reads the workspace the commits were recorded in.

Unheld Ready work also routes to the workers of its repository (ADR 0201).

A task filed against the wrong workspace kept it for its whole life. Queen had
no tool to change it. The operator's only route moved it as a side effect of
choosing a worker, and it recorded nothing beyond "Details updated".

In the case that raised this, a fork's fix was filed against another
repository's workspace. Its two commits came back missing. A second finding
changes what this can promise. When the commits were recorded, they were only
in a second clone of the fork that no worker is configured on. The fork's
configured checkout fetched them hours later. So the right workspace would
also have reported them missing at that moment.

## Decision

1. **Queen corrects the workspace, with a reason.** `swarm_correct_task_workspace`
   takes the task, the workspace and a reason of up to 1,000 characters. The
   task's history records the old workspace, the new one and the reason,
   attributed to Queen, as a details update.
2. **Only a configured workspace.** It must be a worker's workspace, exactly as
   `swarm_list_workers` shows it. A path no worker has would route to nobody
   and read nothing.
3. **Only the workspace moves.** The state stays, and so does the worker
   holding the task, because a worker may own work whose code lives elsewhere.
4. **Open tasks only.** Nothing reads a finished task's workspace again.
5. **Commit recording does not take a path.** A path would let a worker choose
   where its own evidence is checked. The task's workspace stays the one place
   a worker's commits are read first, and the board says where that is.

## Consequences

- After a correction, the worker records its commits again. That replaces
  each verdict, and the report's workspace, which the tag check reads.
- Commits made in a clone that no worker is configured on are still missing
  until a configured checkout holds them. Record them again after they are
  fetched or pushed there.
- The operator's worker picker still moves the workspace without a reason. It
  is left as it is.
- A correction counts as acting on the task, as every details update does.
