# 0355 — A worker loads other MCP servers when the operator allows it

- Status: Accepted
- Date: 2026-12-31
- Decided by: the operator, 2026-12-31. They added an MCP server to a
  repository the normal way and its worker could not see it. Told that Swarm
  hid it, they asked "Why would swarm hide MCP servers?". Offered loading every
  server they add, or a switch for each server, they answered: "This is a per
  worker setting to allow them to load non Swarm MCPs."
- Builds on: ADR 0132 (settings that need a worker restart say so).

## Context

Since 2026-08-17 every Claude worker starts with `--strict-mcp-config`: it loads
the servers its own config names and no others. The code gave two reasons. Other
servers could hide Swarm's tools after a resumed conversation, and they give an
unattended worker abilities the Hive did not grant. No decision recorded it, and
the operator had not been asked.

## Decision

1. **Each worker has a setting, "Load MCP servers besides Swarm's".** It is off
   until the operator turns it on, in that worker's own settings, beside the
   others that decide what it may do.
2. **On, it loads the servers the operator added with `claude mcp add`**, for
   its repository's folder and for everything. The folder's wins a shared name,
   as it does in Claude. Signing in is Claude's own `/mcp` step.
3. **The flag stays.** Swarm lists those servers in the worker's config before
   each start. So what comes from a repository's own `.mcp.json` or from the
   Claude account still stays out: neither is something the operator added here.
4. **Nothing can stand in for Swarm.** A server under one of Swarm's names, or
   one that is itself a bridge to Swarm, is left out.
5. **A worker that cannot be given them still starts**, with Swarm's tools
   alone, and is listed as needing a restart.
6. **It takes effect at the worker's next start**, and the left panel names the
   workers still behind (ADR 0132).

## Rejected

- **Dropping the flag for that worker.** It would bring in every connector on
  the Claude account. A repository's `.mcp.json` would also stop an unattended
  start on Claude's approval question.
- **Loading them for every worker.** A worker can run `claude mcp add` itself.
- **A switch for each server.** The operator chose the worker, not the server.

## Consequences

- An allowed worker can use every tool of a server the operator signed in to, as
  the operator. Swarm does not limit it to the ones that only read. Auto mode
  still judges each call.
- An allowed worker can also add a server itself, and loads it at its next start.
- A header or variable written into a server's entry is copied into the worker's
  config, which only the operator's account can read.
- Swarm's API reads Claude's config, so a Hive that gives it a different
  `CLAUDE_CONFIG_DIR` from the worker engine's would list the wrong servers. The
  units Swarm installs set neither (ADR 0048).
- Schema 289. The worker engine is unchanged.

## Not proven

- That Swarm's tools stay present after a resume with other servers loaded. The
  2026-08-17 fault predates several Claude releases and Swarm's own reconnect.
