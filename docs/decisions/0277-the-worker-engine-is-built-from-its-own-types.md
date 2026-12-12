# 0277 — The worker engine is built from types of its own

- Status: Accepted
- Date: 2026-12-12
- Decided by: the builder, on the operator's words the same day: "We have a
  pending worker update. What pending tasks would change the workers again? I am
  trying to minimize worker reloads if I can."
- Builds on: ADR 0156 (a waiting engine update applies itself while every
  worker rests).

## Context

Applying a worker engine update stops every worker once. Swarm offers one when
the engine's build id differs from the running engine's. That id covers every
workspace crate the engine links, as cargo names them.

The engine linked `swarm-domain`, for session and conversation ids, terminal
control, captured interviews, provider kinds and permission prompts. The board's
rules live in the same crate. So a change to how Queen's reviews are counted, or
to which Ready work goes first, gave a new engine build.

Measured on 2026-12-12 over the changes merged since the running engine was
built: 10 gave a new build, and 1 of them changed what the engine does. The
operator could not tell the two kinds apart.

The id has also failed the other way. Until 2026-09-02 it left `swarm-domain`
out by name, and for four releases a real change there went unnoticed.

## Decision

1. What the worker engine and the app both use is a crate of its own,
   `swarm-engine-types`. `swarm-terminal` and `swarm-terminal-host` use it and no
   longer link `swarm-domain`.
2. `swarm-domain` passes everything in it on, so the app's other crates import as
   before.
3. Only what the engine's own crates use belongs in it. A rule that needs a board
   type stays in `swarm-domain` as a function: whether a captured interview
   answers a card, and whether a provider may be automated at night.
4. The build id's script does not change. Cargo still names the crates, and the
   compiler keeps the engine from using a board rule unseen.

## Alternatives not chosen

- **Leaving files out of the id by a list.** That is the 2026-09-02 fault again:
  a file missing from the list leaves workers on old code, and nothing says so.
- **An id from the built engine itself.** It would be exact, but the id is
  compiled into that engine and into the app, and it is compared across machines
  whose builds differ.
- **Telling the operator which updates matter.** Somebody would have to judge
  each one, and an update that changes nothing need not be offered at all.

## Consequences

- A change to a board rule no longer offers a worker engine update, nor restarts
  the time the waiting one has waited.
- The split itself changes the id once. It ships in the same update as ADR 0275
  and ADR 0276, so it costs no restart of its own.
- A comment or a test inside the three engine crates still changes the id. That
  errs on the safe side, and there were none in the ten measured.
- Crate dependencies that only the board's rules need, for signing and hashing,
  no longer count either.

## Evidence

- `test-worker-engine-build-id.sh`: an edit in `swarm-engine-types` or
  `swarm-terminal` changes the id, and one in `swarm-domain`,
  `swarm-persistence` or `swarm-api` does not.
- Of the ten changes measured, the files of nine are outside the three crates
  after the split.
- The moved modules' tests moved with them, with none left out.
