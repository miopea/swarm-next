# Working on Swarm itself

Moved out of the README on 2026-09-11, when the operator settled that the README
is the front door for someone **installing** a Hive. None of this is wrong; it is
simply not what a person arriving to install Swarm needs first.

## Intended product qualities

- Agent sessions outlive browsers, UI components, and application updates.
- Switching terminals feels like switching editor tabs: immediate and stable.
- Reload, sleep, reconnect, and update are routine recovery paths.
- Every queue, buffer, and retained history has an explicit bound.
- Core state transitions are typed, transactional, observable, and testable.
- Integrations extend the product through declared application interfaces.
- Operators install, run, update, and diagnose one application.

## Implementation direction

- Rust modular monolith for the application and terminal/session backend.
- A TypeScript browser adapter, currently rendered with React.
- SQLite as the embedded source of truth, owned by one persistence boundary.
- Versioned HTTP, event, and terminal synchronization contracts.

React does not own terminal or worker lifetime and remains replaceable behind
the browser adapter boundary. See [README.md](README.md) in this directory for
the accepted decisions and continuing review sequence.

## Relationship to legacy Swarm

The legacy `miopea/swarm` repository remains an executable source of product
evidence. Swarm does not port a module merely because it exists. Each capability
is classified as keep, redesign, merge, or remove before implementation.

## Checks

GitHub runs all of these on every pull request, and its Rust tests add
`--all-features`. Locally, run format, lint and only the tests your change
reaches. Read the exit code; never grep the output.

On `main` they are skipped when the pull request already passed exactly the same
files. `scripts/ci-already-tested.mjs` decides that and logs SKIP or RUN. It is an
unchanged copy of a script our repositories share: never edit it here, an edited
copy always answers RUN.

```sh
cargo fmt --all --check
CARGO_INCREMENTAL=0 cargo clippy --workspace --all-targets --all-features -- -D warnings
CARGO_INCREMENTAL=0 cargo test --workspace
pnpm install --frozen-lockfile
pnpm check
pnpm test
pnpm build
```

`CARGO_INCREMENTAL=0` is required in this workspace: six rustc ICEs came from
the incremental cache, each masking real errors.

## Keeping target/ bounded

Cargo writes a new build of a crate whenever its build identity changes (a
version bump, a dependency update, other features, another toolchain) and never
removes the old one. Every release bumps the workspace version, so each one left
a full set of test binaries behind: on 2026-11-05 two checkouts held 90 GB of
build output, one of them with 127 builds of swarm-api's test binary.

`scripts/prune-target.py` keeps a checkout's `target/`, or `$CARGO_TARGET_DIR`,
under 20 GiB. `scripts/verify.sh rust` and the development builder run it before
they build, so a checkout that is worked in or reloaded from stays bounded
without anyone remembering to run it.

- It acts only when `target/` is over the bound, and then removes the least
  recently used build units, each one whole, until `target/` is at three
  quarters of the bound.
- A unit any build read in the last two days is kept. When those alone exceed
  the bound, `target/` stays over it and the script says so.
- It never touches a profile directory cargo is compiling in. It takes cargo's
  own locks there without waiting and leaves the directory alone if one is
  held; a build that starts while it runs waits for it. Cargo releases those
  locks while test binaries run, and what they run was read moments before,
  so the two-day window keeps it.
- It deletes only inside `target/`. It follows no link: not to a profile
  directory, and not from a profile's `deps/`, `.fingerprint/`, `build/`,
  `examples/` or `incremental/` to wherever that leads.
- A failed prune warns and the build goes ahead: `target/` is a cache.
- What cannot be deleted is named with the reason, and only what actually went
  is counted as freed. A unit stops at the first path that cannot go, so a
  fingerprint that stays keeps its outputs. The same holds for a side
  worktree's `target/` below.
- Each run appends its sizes before and after to `target/prune-target.log`,
  kept to the newest thousand runs, so the bound can be checked over weeks.
- Debug builds keep line tables rather than full debug info (`Cargo.toml`),
  which is what lets two days of builds fit. To debug with variables, set
  `CARGO_PROFILE_DEV_DEBUG=full`.

```sh
python3 scripts/prune-target.py --dry-run               # what it would remove
SWARM_TARGET_LIMIT_GIB=40 sh scripts/verify.sh rust     # another bound
python3 scripts/test-prune-target.py                    # its tests; CI runs them
```

### What a reload builds

A reload of a checkout with nothing unsaved builds a copy of its commit in
`target/reload/source`, with its cargo output beside it in `target/reload`
(ADR 0326). You can edit, commit and switch branches while it builds. Both are a
cache: delete them and the next reload makes them again, and compiles everything
once.

With unsaved changes in the source, the reload builds the checkout itself and
installs nothing if you change the source before it is done.
`journalctl --user -u swarm-development-reload.service` says which it was.

### Finished side worktrees

Each worktree of this repository builds into its own `target/`, and nothing
bounded those: on 2026-11-30 four worktrees whose branches were already merged
held 19.3 GiB. So the same run also removes another worktree's whole `target/`
when all of these hold:

- its commit is in `origin/main`, as this clone last fetched it (nothing is
  fetched to decide);
- `git status` there shows nothing uncommitted and nothing untracked;
- no build has used it for two days, judged as units are above;
- it can take cargo's locks in each of its profiles without waiting.

A locked worktree (`git worktree lock`) is left alone. The main worktree and the
one the run is in are never touched by this: each keeps its own `target/` under
the bound. Only `target/` goes. The worktree, its branch and anything ignored
in it, such as `web/node_modules`, stay. `--no-worktrees` skips it.

## Keeping dist/ bounded

`packaging/linux/build-release.sh` writes each release to `dist/` as a bundle
directory and its tarball. Nothing removed them: by 2026-11-30 `dist/` held
about 110 releases, 8.5 GiB.

After a release is built into `dist/`, `scripts/prune-releases.py` keeps the
three newest versions and the one just built, and removes each older one whose
tag `vX.Y.Z` is in this repository. Its tarball is on GitHub, and its tag builds
it again.

- It touches only `swarm-X.Y.Z-linux-x86_64` and its `.tar.gz`, which is what
  build-release.sh names a release. Development bundles, proof folders and
  anything untagged stay.
- A bundle a running process was started from stays. Swarm runs from its
  installed releases under `~/.local/lib/swarm/releases`, which this never
  reads.
- It follows no link, and leaves a link in `dist/` as it is.
- An output directory named on build-release.sh's command line is not pruned.
- A failed prune warns and the build's output is unchanged.

```sh
python3 scripts/prune-releases.py --dry-run             # what it would remove
python3 scripts/prune-releases.py --keep 5              # another bound, or SWARM_KEEP_RELEASES
python3 scripts/test-prune-releases.py                  # its tests; CI runs them
```

## Running it from a checkout

The terminal host and the API are separate process owners shipped as one
application. Run them in separate shells with a shared socket path:

```sh
export SWARM_TERMINAL_SOCKET="$HOME/.local/state/swarm/run/terminal.sock"
export SWARM_TERMINAL_HISTORY_DIR="$HOME/.local/state/swarm/terminal-history"
export SWARM_WORKSPACE_ROOTS="/absolute/path/to/workspaces"
cargo run -p swarm-terminal-host

# In the API shell, set the same socket and a development-only secret.
export SWARM_OPERATOR_TOKEN="replace-with-a-long-random-development-token"
cargo run -p swarm-api
```

Run the browser client with `pnpm --dir web dev` on the fixed development URL
`http://127.0.0.1:8766`. It proxies `/health` and HTTP/WebSocket `/api` traffic
to `127.0.0.1:8765`. Unlock the development UI with the same operator token
configured for the API. A successful unlock creates a 30-day, same-origin,
HttpOnly browser session so refreshes and PWA restarts stay unlocked. The raw
operator token is never saved in Web Storage. Use Lock to revoke the
trusted-browser session; rotating `SWARM_OPERATOR_TOKEN` also invalidates it.
Do not commit or log operator tokens.

## Driving the terminal host

The typed lifecycle client never kills workers or deletes sockets:

```sh
cargo run -p swarm-cli --bin swarmctl -- status
cargo run -p swarm-cli --bin swarmctl -- drain
cargo run -p swarm-cli --bin swarmctl -- wait-ready 300
cargo run -p swarm-cli --bin swarmctl -- cancel-drain
```

## Installing your own build

From a clone, without cutting a release:

```sh
./packaging/linux/build-development-release.sh /tmp/swarm-build
sh /tmp/swarm-build/swarm-*/swarm-package install /tmp/swarm-build/swarm-*
```

To produce a distributable tarball instead, tag the commit first. A release
version comes from a tag so two releases can be compared, and `build-release.sh`
refuses an untagged commit by design, refuses a tag whose version disagrees with
`Cargo.toml`, and refuses to start without enough free disk to finish:

```sh
VERSION=1.8.1                                          # whatever you are cutting
git tag -a "v$VERSION" -m "Swarm $VERSION"
./packaging/linux/build-release.sh                     # prints the tarball path — read it, never guess
tar -xzf "dist/swarm-$VERSION-linux-x86_64.tar.gz"
"./swarm-$VERSION-linux-x86_64/swarm-package" install "./swarm-$VERSION-linux-x86_64"
```

Cutting a release that reaches other people is more than this — notes, CI on the
exact SHA, artifact verification, a signed manifest — and lives in the `deploy`
skill under `.claude/skills/deploy`.

## Where things go on disk

Releases are staged under `~/.local/lib/swarm`, configuration is written once
under `~/.config/swarm`, and durable terminal history and the database live
under `~/.local/state/swarm`. Content-hashed browser assets are retained under
`~/.local/lib/swarm/assets` so a tab opened before an update can still load a
deferred terminal module afterward. The writable workspace defaults to
`~/swarm-workspaces`; set `SWARM_WORKSPACE_ROOT` during the first install to
choose a different absolute path.

Uninstall preserves configuration and state.

Each immutable release ID includes its Git commit, and the builder refuses a
dirty worktree, so an installed artifact always maps back to one reviewable
source state.

## Updates, from the packaging side

`swarm-package update RELEASE_DIR` switches the API and browser release and
restarts only `swarm-api.service`; the independently versioned terminal-host
process and its worker PTYs stay alive. `swarm-package reconcile-host` moves the
sidecar to the current release, and a systemd timer runs
`reconcile-host-if-idle` every two minutes, which does the same thing once no
session reports being mid-turn.

When a release changes the terminal protocol, `update` still takes it. If the new
API drives the installed host (its protocol is at least the release's
`OLDEST_ENGINE_PROTOCOL`), only the API is installed and workers keep running;
the host moves with the worker engine update (ADR 0157). If it cannot, `update`
switches the API and the host together, which ends every worker session. A
development reload refuses that second case and names
`swarm-package migrate-protocol`, which defers while any worker session is live.

## The user service and logout

The user service runs while the user manager is active. A remote host that must
keep running after logout may require an administrator to enable user lingering;
the installer does not elevate privileges or change that host policy.
