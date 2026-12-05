# 0197 — Where Claude has no `/restart`, Swarm stops and starts a resting worker itself

- Status: Proposed. It changes how every Claude worker on an account without
  `/restart` moves onto a new Claude release, so it takes effect when it merges
  after review.
- Date: 2026-12-04
- Asked for by: the operator, on 2026-12-04, in the Swarm Next worker's
  terminal: "So apparently the /restart command is hit and miss based on the
  type of account. our worker update function needs to stop and restart a
  worker if /restart doesn't exist. same logic, idle worker, etc"
- Amends: ADR 0125, Decision 2 and the last paragraph of "The flag outranks
  the screen". ADR 0122's in-place path is unchanged.

## Context

ADR 0122 moves a Claude worker onto a newly installed Claude release by typing
`/restart` once the worker is at rest with nothing running in the background.
The process and its conversation carry on.

ADR 0125 found that Claude enables `/restart` per account, with a feature flag.
While Claude's cached copy of the flag reads `false`, or Swarm cannot read it
and a worker answers "Unknown command: /restart", Swarm types nothing. Those
workers wait for the operator's Restart, which stops them immediately, in the
middle of a turn or not.

So on an account without `/restart`:

- An installed Claude release reaches no worker by itself.
- The only way to move a worker is a button that interrupts whatever is
  running.

That is the "hit and miss" the operator saw across accounts.

There is a second gap. A flag Swarm can read is trusted over any screen (ADR
0125, 2026-10-27). Suppose a session answers "Unknown command" while the
cached flag reads `true`. A long-running process can hold an older copy of the
flag than the file. Then the session is asked once and left, and each press of
Restart asks it in place again, which cannot work.

Swarm cannot see an account's type, and should not guess it. It can see
Claude's cached flag, and what each session answers.

## Decision

1. Where `/restart` is off for the installed release, the provider update pass
   stops each Claude worker behind it and starts it again, instead of leaving
   it to Restart. "Off" means the flag reads `false`, or the release carries
   ADR 0125's backstop mark. Queen is never stopped this way. Where she has
   no `/restart`, she stays on the operator's Restart, as before, and the
   Updates view keeps asking the operator about her. Where Claude has
   `/restart`, it still reaches her in place (ADR 0122). If Swarm cannot read
   which profile is Queen, the pass stops nobody.
2. It waits for the same moment `/restart` waits for: at rest by Swarm's
   reading, with nothing running in the background. On top of that come the
   stop rules of the worker engine update (ADR 0156, 0163):
   - Nobody is at the worker's terminal. An engagement that cannot be read
     counts as one.
   - Presence policy admits the provider, and a start is admitted now, so the
     worker comes straight back.
   - The engine is neither draining nor waiting to be replaced. The engine
     update starts every worker again anyway.
   - Deliveries are held between the look and the stop.
   - A second look at the screen just before the stop shows the worker
     resting, with nothing typed in its prompt. A screen not read within two
     seconds is not resting.

   A resting worker that holds Active work is moved like any other. Its turn
   has ended, and that is also when an in-place `/restart` happens.
3. The stop is the Restart button's stop:
   - The worker's return is recorded first, so an interruption still brings
     it back.
   - A retained stop keeps the conversation.
   - The session ends with the reason `provider_update_restart`.
   - The same supervisor pass starts the worker again before it delivers
     anything.

   The worker keeps its identity and its tasks, which are assigned to the
   worker, not the session. Its conversation resumes as any revival resumes
   one.
4. One stop per worker per release, recorded before the stop, because a stop
   that fails partway may still have landed. A worker that comes back still
   behind is left to the operator. One stop per pass, so workers are never
   down together.
5. A session's own answer counts. Suppose Swarm asked a session in place, and
   the session now shows Claude's line "● Unknown command: /restart", which was
   not on its screen at the ask. That session takes the stop path once,
   whatever the flag says. A line already on screen at the ask says nothing
   about this ask: that is how 2.1.312 was marked from an old answer on
   2026-10-27. One session's answer does not change the release's verdict for
   other sessions. A refusal over Remote Control is not an unknown command: it
   keeps the one-ask rule, and Restart asks again.
6. Once a stopped worker is back on the release and resting, it is told once
   what happened, and that its scheduled jobs (CronCreate, `/loop`) ended with
   its process. Every stopped worker is told, not only one with Active work,
   because Swarm cannot list a session's scheduled jobs.
7. The Updates view counts these workers with the ones Swarm moves itself, so
   the notice asks the operator for nothing about them. Restart still stops
   them at once if pressed. A session that answered "Unknown command" is now
   stopped by Restart rather than asked again.
8. The pass never waits for the worker lifecycle lock. Restart holds that lock
   while it runs the pass, and the pass then stops nobody.

## Consequences

- A worker moved this way loses its scheduled jobs and anything only its
  process held. Whether those survive an in-place `/restart` has not been
  measured.
- The stop records live in memory, like ADR 0122's asks. An API restart
  forgets them. That costs at most one more stop for a worker that came back
  still behind, and one more notice.
- When the flag cannot be read, an old answer still on screen at an API start
  can mark a release (ADR 0125, 2026-10-27). That used to bring back only the
  button. Now it stops and starts the resting workers behind the release. They
  still land on the installed release at rest, so the cost is a process
  restart where an in-place move might have worked.
- A worker whose running release cannot be compared, such as one started
  through a launcher script, stays on Restart, as before. So does every Codex
  worker.
- Until a real worker on an account without `/restart` has been moved this
  way and watched, this is proven only against a fake engine.
