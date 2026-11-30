---
name: report-a-finding
description: Makes a reported finding checkable by its reader, and rules out the ways a session's own view fakes an absence. Use before you write that something is done, missing, broken, unreachable or does not exist, in a handoff, note, amendment or decision; before you report that a tool, record, capability or worker is not there; and when another session reports seeing something you cannot.
user-invocable: true
---

# Reporting a finding

## A claim carries its instrument

Once written, an inference and a measurement are the same words. So attach
what you measured with: the command, the run id, the commit, the full
decision id, the count and when you read it. A reader can re-run that, which
no "verified" label allows.

It costs almost nothing, because you already ran the thing. A claim that
needs an identifier cannot be written from habit, and an inference is a claim
written from habit. In a paragraph where the measured claims carry ids, the
bare sentence stands out as the inference it is.

This is necessary, not sufficient. A claim can carry its instrument and still
be wrong. The instrument only lets the reader find out.

## A hidden thing and a missing thing look the same

From inside a session, a tool you were not given and a tool that does not
exist are indistinguishable. Before you report that something does not
exist, rule out each way your own view is narrower than the Hive:

1. **Role.** Queen has tools a worker is never given, and a worker's reads
   are scoped to its own tasks and requests. When a reply says which scope it
   searched, read that before reading an empty answer as none.
2. **Launch.** Swarm starts each Claude session with `--strict-mcp-config`:
   servers configured in the repository or the account do not load, only
   Swarm's and any a loaded plugin brings. Swarm's skills reach only sessions
   Swarm started.
3. **Time.** Your brief is the one your session connected with, and your
   skills the ones it started with. A newer build may serve tools your list
   does not have yet.

Saying which role you measured from is not enough on its own. A session that
disclosed its role correctly still reported a missing tool wrongly, because
its launch had hidden it. Each axis is separate.

## A zero needs a negative control

An empty result proves nothing until you know the search could have found
something. Run it against cases whose answer you know: a name that must be
found, and an invented one that must not. One probe returned zero because it
searched for `"name":"` in output that wrote `"name": "`, and that zero
looked exactly like an empty server.

## A narrow failure is not a category

Two commands failing is not a capability being unreachable. One worker
reported a setting could not be written after two commands failed; a third
command was the write path. Another reported a history unreadable remotely;
a tool that read its database directly worked over the same connection.

A probe can show that something exists. It cannot show that nothing does.
Report what you tried and what it returned, not that it cannot be done.

## When another session sees what you cannot

Two sessions on one machine can see different surfaces and both be right.
Before deciding which of you is mistaken, compare what each was launched
with: its role, its MCP config, and when it started.

## Check the thing you claim

A running process is not a registered worker, and a configured worker is not
a running one. A list that names something is not evidence that it exists
now. Check the thing itself. If you cannot, say you could not check: that is
a different claim from "it is not there".
