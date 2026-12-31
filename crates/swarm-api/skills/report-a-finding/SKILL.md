---
name: report-a-finding
description: Makes a reported finding checkable by its reader, and rules out the ways a session's own view fakes an absence. Use before writing that something is done, missing, broken, unreachable or does not exist; before reporting that a tool, record, capability or worker is not there; and when another session sees something you cannot.
user-invocable: true
---

# Reporting a finding

## A claim carries its instrument

Attach what you measured with: the command, run id, commit, full decision id,
the count and when you read it. Written down, an inference and a measurement
read the same, and only the identifier lets a reader re-run it. A cited claim
can still be wrong; the citation lets the reader find out.

## A hidden thing and a missing thing look the same

Before reporting that something does not exist, rule out each way your view
is narrower than the Hive. The axes are separate: naming one is not enough.

1. **Role.** Queen has tools a worker is never given, and a worker's reads
   are scoped to its own tasks and requests. Read which scope a reply says it
   searched before taking an empty answer as none.
2. **Launch.** Swarm starts Claude with `--strict-mcp-config`: only Swarm's
   server, those a loaded plugin brings and, where it is on, Claude in Chrome
   load. The ones added with `claude mcp add` load only in a worker the
   operator set to load them; a repository's `.mcp.json` and the account's
   never do. Swarm's skills reach only sessions Swarm started.
3. **Time.** Your brief and skills are the ones your session started with. A
   newer build may serve tools your list does not have yet.

## A zero needs a negative control

An empty result proves nothing until the search could have found something.
Run it on known cases: a name that must be found, and an invented one that
must not.

## A narrow failure is not a category

A few failed commands do not make a capability unreachable. A probe can show
that something exists, never that nothing does. Report what you tried and
what it returned, not that it cannot be done.

## When another session sees what you cannot

Both may be right. Compare what each was launched with (its role, its MCP
config, when it started) before deciding which is mistaken.

## Check the thing you claim

A running process is not a registered worker, a configured worker is not a
running one, and a list that names something does not show it exists now.
Check the thing itself, or say you could not: that is a different claim from
"it is not there".

The cases behind these rules: README.md in this skill's folder.
