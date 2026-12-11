---
name: deploy
description: Cuts and publishes a swarm-next release end to end — verify, bump, tag, build, GitHub release, sign and publish the manifest, confirm propagation. Use when the operator says "deploy", "ship it", "cut a release", or asks for a new version or tarball for the devs. Not for "commit" (commit and push only) or "reload" (rebuild this Hive locally, nothing published).
---

# Deploy — the full release, in order, with the reasons

The operator's vocabulary, settled 2026-08-26:

| Word | Means |
| --- | --- |
| **commit** | commit and push to main. Nothing else. |
| **reload** | rebuild this Hive from the checkout and restart. Local, nothing published. |
| **deploy** | everything below. A release that reaches people. |

Most changes are commit-and-reload. A version is cut occasionally, not at the
end of every change — so do not reach for this unless the word was used.

## The order matters, and here is why

`build-release.sh` **refuses an untagged commit**, and refuses a tag whose
version disagrees with `Cargo.toml`. That is a deliberate gate. It forces
verify → bump → tag → build, and you cannot shortcut it.

## 1. Verify — with CI's exact line

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo fmt --all --check
CARGO_INCREMENTAL=0 cargo clippy --workspace --all-targets --all-features --color never -- -D warnings
echo "clippy exit=$?"     # the ONLY thing that decides
CARGO_INCREMENTAL=0 cargo test --workspace --color never
```

**Read the exit code. Never grep the output.** On 2026-08-26 the check was
`grep -E "^error"` against cargo's *colourised* output — every line begins with
an ANSI escape, so the pattern matched nothing and reported success for hours.
Ten real findings shipped in 0.8.13, 0.8.14 and 0.8.15 behind it.

**Use CI's flags, not an approximation.** Local runs used `--all-targets` and
CI uses `--all-targets --all-features`. Different flags measure different code.

**Re-run after the last edit.** A clean run followed by one more commit is not a
clean release; that put a `too_many_lines` error on main.

`CARGO_INCREMENTAL=0` is required in this workspace — six rustc ICEs came from
the incremental cache, each masking real errors.

### And check CI — on the commit you are releasing, not on whatever main is

Local green and CI red means the two are measuring different things, and that
gap is exactly what shipped ten findings across three releases.

**CI CANNOT HAVE RUN ON WORK YOU HAVE NOT PUSHED.** 0.8.18 was cut with 33
commits unpushed: `origin/main` was 32 behind, its four checks were green, and
every one of them described work from hours earlier. Reading that as "CI is
green" is the same false green this file already warns about, arriving through
a different door — the answer was real, it was just to a different question.

So the order is **push, wait, check, THEN tag**. Push first (step 3 up to the
push, without the tag), then:

```bash
# The commit CI must have run on is the one you are about to tag.
HEAD_SHA=$(git rev-parse HEAD)
gh api repos/miopea/swarm-next/commits/main --jq '.sha'   # must equal HEAD_SHA
until [ "$(gh api repos/miopea/swarm-next/commits/main/check-runs \
           --jq '[.check_runs[] | select(.status != "completed")] | length')" = "0" ]; do
  sleep 20
done
gh api repos/miopea/swarm-next/commits/main/check-runs \
  --jq '.check_runs[] | "\(.name): \(.conclusion)"'
```

**Compare the sha before you believe the conclusions.** A green result from an
ancestor is not a green result for your release, and nothing in the output says
which commit it belongs to.

**Do not tag while `rust` is failing.** A pending run is not a failure — wait
for it, as the loop above does, or note plainly that you released without
waiting and why. A red one means your local check missed something; find out
what before adding a tag, because a tag is awkward to walk back.

## 2. Write the notes — this is the step that gets skipped

Add a section to `RELEASE_NOTES.md` for the version being cut:

```markdown
## X.Y.Z

### New features
- What a person can now do, in their words

### Fixes
- What stopped being broken, and what they will notice
```

`swarm-release notes` prefers this over the commit subjects, per release, and
falls back to generation for any version with no section. **Absent keeps
working** — a release that ships rough notes beats one that ships none.

**Write for the person running Swarm, not the person who wrote the code.** The
generated list is conventional-commit subjects, which is why 0.8.18 gave
operators 32 bullets, six of them schema migrations, and the operator asked for
"more human readable in future releases". Bullets may wrap; they are joined.

End a bullet with `(after the worker engine update)` when the change is
installed but not in effect until the engine swaps. The phrase is stripped and
becomes the flag, so it is not printed twice.

**The build prints which source each release used.** Read those lines:

```
swarm-release: 0.8.20 notes come from RELEASE_NOTES.md (4 entries)
swarm-release: 0.8.19 notes generated from commit subjects (32 entries); no RELEASE_NOTES.md section
```

Seeing "generated from commit subjects" for the version you are cutting means
your section heading does not match the version — notes written for 0.8.20 while
cutting 0.9.0 are silently ignored, and the output looks fine either way.

## 3. Check whether the terminal-host protocol moved

```bash
git diff v<previous>..HEAD -- crates/swarm-terminal/src/ipc.rs | grep PROTOCOL_VERSION
```

If `PROTOCOL_VERSION` changed, **say so in the release notes and the GitHub
release**, because a Hive installs it with a different command:

```bash
swarm-package migrate-protocol <bundle>     # NOT update
```

`update` refuses a protocol change on purpose — a host and an API speaking
different protocols is the failure that guard exists to prevent. The migration
drains the terminal host, defers if any worker session is live, and swaps the
API and the host together.

**Tell the operator their workers will be stopped.** A protocol migration is the
one install that cannot preserve running terminals, because both processes have
to move at once. Everything else in this file leaves workers alone.

On 2026-08-27 a protocol bump reached main without this step, every operator
reload died at the install guard for three hours, and the release was reverted
rather than migrated — the command existed the whole time and the error did not
name it.

### And whether the worker engine build moved

The protocol can stay put while the engine still changes. The previous
release's engine build id is in the manifest you are about to replace, so
compare it with HEAD's, before step 9 rewrites `releases.json`:

```bash
WAS=$(python3 -c "import json;print(json.load(open('releases.json'))['payload']['releases'][0]['worker_engine_build_id'])")
NOW=$(sh packaging/linux/worker-engine-build-id.sh .)
[ -n "$WAS" ] && [ -n "$NOW" ] || { echo "could not read an engine build id" >&2; exit 1; }
[ "$WAS" = "$NOW" ] && echo "same worker engine" || echo "NEW worker engine build: $WAS -> $NOW"
```

If it moved, the notes owe the operator two things:

- The opening paragraph says the release brings a new worker engine build,
  which applies by itself once every worker is resting, or from Settings with
  Apply worker engine update.
- Every change that lives in the engine ends with
  `(after the worker engine update)`, unless it also takes effect in the app.
  The engine is `swarm-terminal-host` and the workspace crates it depends on,
  the same list the script hashes. Each merge into main that changes them, or
  `Cargo.lock`, is one:

  ```bash
  ENGINE=$(cargo tree --locked --offline --color never -p swarm-terminal-host --edges normal --prefix none \
    | sed -n 's#^\(swarm-[a-z0-9-]*\) v.*#crates/\1#p' | sort -u)
  for merge in $(git rev-list --first-parent --merges --reverse "v<previous>..HEAD"); do
    git diff --quiet "$merge^1" "$merge" -- $ENGINE Cargo.lock || git log -1 --format='%h %s' "$merge"
  done
  ```

  Compare each merge with main before it, as this does. `git log --merges --
  <paths>` simplifies history and drops merges: it missed two of four when
  this was written. A `Cargo.lock` change may move a dependency only the app
  uses, so read each before marking it.

The id also moves with rustc or a dependency, with no change of ours behind
it. Then the opening paragraph still says so, and there is no bullet to mark.

Nothing else catches this. The manifest carries the id for Hives, so they
install correctly either way. What goes missing is the line telling a person
why their workers will restart, and which fixes wait until they do. #182 to #185
reached main without one, and the reminder lived only in messages.

## 4. Bump — then READ IT BACK

Edit `version` in the root `Cargo.toml` (eight crates share it), then let cargo
refresh the lock:

```bash
NEW=0.8.19
# Address the FIELD, not a line number. Anchored to the start of a line so it
# cannot touch a version inside a dependency table.
sed -i -E "0,/^version = \"[0-9]+\.[0-9]+\.[0-9]+\"$/s//version = \"$NEW\"/" Cargo.toml

# THE BUMP IS NOT DONE UNTIL IT IS READ BACK.
GOT=$(sed -n -E 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' Cargo.toml | head -1)
[ "$GOT" = "$NEW" ] || { echo "bump did not apply: Cargo.toml says $GOT" >&2; exit 1; }

CARGO_INCREMENTAL=0 cargo check --workspace --quiet
```

**A LINE-ADDRESSED `sed` MATCHES NOTHING AND SAYS NOTHING.** The previous
version of this step was `sed -i '15s/...'`, and the version line has moved
since it was written. During 0.8.18 it was run against line 14, changed
nothing, and reported success — caught only because `git diff --stat` came back
empty. A release then goes out carrying the PREVIOUS version number while every
log line says the bump worked.

That is the failure shape this repository keeps producing: a check that cannot
fail. Same as the reconcile that compares a symlink against itself, and the
schema tests that passed against empty databases. The guard is reading the
value back, not writing it more carefully.

Ask the operator for the version if it is anything other than a patch bump.
Patch is right almost always, and wrong exactly when it matters.

### If this release carries a schema migration, say the number out loud

```bash
git diff --unified=0 "v$(git tag --list 'v*' --sort=-v:refname | head -1 | tr -d v)"..HEAD \
  -- crates/swarm-persistence/src/lib.rs | grep -E '^\+const .*_SCHEMA_VERSION' || echo "none"
```

0.8.18 went out as a PATCH carrying migrations 96 through 102, one of which
rebuilds `worker_profiles` — the table seventeen others hold foreign keys into,
and one that had already failed once on the operator's real database. Nothing
in this procedure noticed, because a patch bump asks no questions.

If that command prints anything, tell the operator the range and the version
you intend, and get an explicit answer before tagging. This is not a versioning
policy — it is refusing to make the choice silently.

## 5. Commit, tag, push

```bash
git add Cargo.toml Cargo.lock
git commit -m "release: X.Y.Z"      # say what a Hive taking it gets
git tag -a vX.Y.Z -m "Swarm X.Y.Z"
git push origin main && git push origin vX.Y.Z
```

**Say in the message whether it carries a schema migration**, so an operator
correlating a problem afterwards can see at a glance whether their database
moved.

⚠️ DO NOT TELL THEM TO COPY `swarm.sqlite3` FIRST. This step used to say the
backup guard covered a reload from a checkout and not a tarball install, and
that an upgrading Hive migrated unprotected. That is FALSE and was corrected on
2026-09-20 by reading `packaging/linux/swarm-package` rather than trusting this
file.

`install_or_update()` calls `create_update_backup` (line 1570), and so does
`activate_protocol_migration()` (1958) — so `install`, `update` and
`migrate-protocol` are all covered. The capture happens BEFORE the new release
can migrate anything; its own comment says so, because a rollback has to tell
"the database is untouched" apart from "the database moved on and the release we
are rolling back to cannot read it". It PREFERS an API snapshot over a file
copy, since a copy of a database being written is not consistent, and falls back
to a copy so the repair never depends on the thing that is broken. Backups land
in `$state_root/backups` at 0700, are pruned, and `test-package-lifecycle.sh`
exercises the missing-backup failure path.

So the manual copy this file used to recommend was both unnecessary and WORSE
than what already runs. Recommending it also implied the installer was unsafe,
which would make an operator hesitate over the one path that is actually
protected.

The honest shape of the warning: name the migration range, say the pre-update
backup is automatic, and leave the operator nothing to do.

## 6. Build

```bash
eval "$(op-login)"
sh packaging/linux/build-release.sh      # prints the tarball path — read it, never guess
```

It then keeps `dist/` bounded: the three newest releases and this one stay, and
an older release goes only when its tag can rebuild it (docs/developing.md). It
says on stderr what it removed. The tarball this step printed is never one of
them.

### And the ARM build, which the tag started (ADR 0242)

WSL on a Windows ARM laptop is Linux/aarch64 and cannot run the Intel build
above. Pushing the tag in step 5 started `release-arm64.yml` on a GitHub ARM
runner. It only builds; signing stays here. Wait for it and download its
tarball:

```bash
RUN=$(gh run list --repo miopea/swarm-next --workflow release-arm64.yml --branch vX.Y.Z \
        --limit 1 --json databaseId --jq '.[0].databaseId')
[ -n "$RUN" ] || { echo "no ARM build ran for vX.Y.Z" >&2; exit 1; }
until [ "$(gh run view "$RUN" --repo miopea/swarm-next --json status --jq .status)" = completed ]; do
  sleep 30
done
gh run view "$RUN" --repo miopea/swarm-next --json conclusion --jq .conclusion   # must be success
ARM_DIR=$(mktemp -d)
gh run download "$RUN" --repo miopea/swarm-next --name swarm-linux-aarch64 --dir "$ARM_DIR"
T_ARM=$ARM_DIR/swarm-X.Y.Z-linux-aarch64.tar.gz
```

**A failed ARM build does not hold the Intel release.** Release the Intel build
alone, leave `releases-linux-aarch64.json` as it is (ARM Hives stay on the
release they have), take out of the notes any line that promises an ARM build,
and say so in the report. A run that failed at "The
feedback credential is set" needs the operator to set the repository secret
`SWARM_BUNDLED_FEEDBACK_TOKEN`; that is theirs to do, never this procedure's.
Re-run it for the tag with `gh workflow run release-arm64.yml -f tag=vX.Y.Z`.

## 7. Verify the ARTIFACT, not your working tree

The tarball is what a Hive installs. A fix present in your checkout and absent
from the artifact ships nothing.

```bash
T=dist/swarm-X.Y.Z-linux-x86_64.tar.gz
tar -xzOf $T swarm-X.Y.Z-linux-x86_64/VERSION
tar -xzOf $T --wildcards 'swarm-X.Y.Z-linux-x86_64/web/assets/index-*.js' | grep -c 'X\.Y\.Z'
```

The second one matters: without the version baked into the bundle, the
stale-page notice ships **inert** and looks fine.

The ARM tarball came from a runner, so check it is what it says:

```bash
tar -xzOf $T_ARM swarm-X.Y.Z-linux-aarch64/VERSION      # X.Y.Z
tar -xzOf $T_ARM swarm-X.Y.Z-linux-aarch64/PLATFORM     # linux-aarch64
tar -xzf $T_ARM -C "$ARM_DIR" swarm-X.Y.Z-linux-aarch64/bin/swarm-api
sh packaging/linux/elf-platform.sh "$ARM_DIR/swarm-X.Y.Z-linux-aarch64/bin/swarm-api"   # linux-aarch64
```

**Then check whatever this release exists to change.** 0.8.16 existed to ship two
systemd template lines; verifying them in the working tree would have proved
nothing. Extract the file from the tarball and look.

### If the release exists to add a guard, run the guard

0.8.16 shipped a packaging check and nothing confirmed the check itself ran. A
guard that has never fired is a guard nobody has tested.

```bash
sh -n packaging/linux/test-package-lifecycle.sh   # it parses
# and prove it BITES: break the thing it guards, confirm it fails, restore
```

An ablation is the only evidence a guard works. A guard that passes on correct
input has told you nothing.

## 8. GitHub release

```bash
gh release create vX.Y.Z $T $T_ARM --title "Swarm X.Y.Z" --notes "..."
```

Notes say what a Hive taking it gets, and name the migration if there is one.

## 9. Sign the manifest

The key lives in 1Password and exists on disk only for this command.
`/run/user/$UID` is tmpfs, so it never reaches a disk.

```bash
eval "$(op-login)"
umask 077
KEY=/run/user/$(id -u)/swarm-signing.key
op read --account my "op://BFG/Swarm release signing key/credential" > "$KEY"
sh packaging/linux/publish-release-manifest.sh "$KEY" \
  https://github.com/miopea/swarm-next/releases/download/vX.Y.Z \
  $T > releases.json
sh packaging/linux/publish-release-manifest.sh "$KEY" \
  https://github.com/miopea/swarm-next/releases/download/vX.Y.Z \
  $T_ARM > releases-linux-aarch64.json
rm -f "$KEY"
```

**One manifest per platform (ADR 0242).** Intel Hives read `releases.json`,
ARM Hives read `releases-linux-aarch64.json`, and an offer names no platform.
An ARM tarball in `releases.json` would be offered to every Intel Hive. Each run
says on stderr which file its output is ("publish it as …"): read that line,
and the script refuses tarballs of two platforms in one run.

### Which engines it is offered to — the release says, not you

The script lists each release under every engine protocol it drives, from the
bundle's `OLDEST_ENGINE_PROTOCOL` up to its `PROTOCOL`: the release's own
first, the oldest last. Nothing is typed. `SWARM_OFFER_PROTOCOL` is gone, and
the script refuses to run while it is set.

**Why the number still matters.** Through 1.18.3 a Hive installs a release by
itself only when the offer's protocol equals its running engine's (ADR 0167).
That code keeps the LAST of equal versions, so it reads the oldest entry: a
Hive on an engine on 17 sees no change and installs the app alone, with its
workers running. From 1.18.4 a Hive decides from the downloaded release, and the
number is only discovery.

**Why it is not left to the caller.** Offered under an engine it cannot drive,
a release reads to a Hive through 1.18.3 as an ordinary install, and would stop
every worker without the hold that exists to ask first. 1.18.4 had to be
published with the list typed by hand; leaving it off would have held the
release on every Hive on an engine on 17.

A Hive on 1.18.0 to 1.18.3 whose engine is already on the release's own
protocol also reads the oldest entry, and holds that release for one Install
press. Say so in the release notes while any such Hive exists.

A release that bumps the protocol without driving the old engine
(`OLDEST_ENGINE_PROTOCOL` equal to `PROTOCOL`) is listed under its own protocol
only. Hives discover it anyway and hold it for their operator, because
installing it migrates the engine and stops every worker.

Check the entries, in the order a Hive reads them:

```bash
python3 -c "import json;d=json.load(open('releases.json'));print([(r['version'],r['protocol']) for r in d['payload']['releases']])"
```

The base URL **must include the `/vX.Y.Z/` segment**. Omitting it is how 0.8.7
published a manifest pointing at a 404 and stranded a developer on a download
error.

The manifest states what is offered **now** — it rewrites the whole document from
the tarballs named, so a release is withdrawn by ceasing to list it.

## 10. Fetch the artifact through the manifest's own URL

```bash
for M in releases.json releases-linux-aarch64.json; do
  URL=$(python3 -c "import json,sys;print(json.load(open(sys.argv[1]))['payload']['releases'][0]['artifact_url'])" "$M")
  curl -sSL -o /tmp/dl.tar.gz -w "$M %{http_code}\n" "$URL"
  sha256sum /tmp/dl.tar.gz
  python3 -c "import json,sys;print(json.load(open(sys.argv[1]))['payload']['releases'][0]['artifact_sha256'])" "$M"
done
```

Expect 200 and identical hashes. This is the step that catches a manifest
pointing somewhere wrong, and it is the reason 0.8.7 cannot happen again.

## 11. Publish

```bash
git add releases.json releases-linux-aarch64.json && git commit -m "release: offer X.Y.Z to Hives" && git push origin main
gh api repos/miopea/swarm-next/contents/releases.json --jq '.content' | base64 -d | head -8
gh api repos/miopea/swarm-next/contents/releases-linux-aarch64.json --jq '.content' | base64 -d | head -8
```

Publishing the manifest is what makes a release real. A tarball on GitHub and
absent from the manifest is offered to nobody.

## 12. Propagation — published is not live

```bash
for M in releases.json releases-linux-aarch64.json; do
  curl -sS -H 'Cache-Control: no-cache' \
    "https://raw.githubusercontent.com/miopea/swarm-next/main/$M" | head -6
done
```

**This tells you about YOUR edge and nobody else's.** On 2026-08-26 this machine
saw the new version immediately while a developer's machine served the previous
one for about twenty minutes, and she was told to update something that was not
yet being offered to her.

Report it as **"published; propagation may lag"**, never "live and installable",
unless you have checked from the machine that matters.

## 13. Reload this Hive onto the release — every time

**Operator ruling, 2026-10-01: "Reload after each deploy."** This Hive is the
Keeper, and it runs development builds from this checkout. ADR 0110 deliberately
never auto-installs a development build, so without this step the Keeper stays
on whatever it was last reloaded to. Members then install the release and the
live check runs against a mismatched pair. On 2026-09-30 WSL had auto-installed
1.16.7 while this Keeper was still on 1.16.6-dev, and the check waited on it.

After step 11, with `releases.json` pushed (HEAD is the release plus the
manifest commit, the same code):

```
swarm_reload_app action=request     # refused while you hold Active work: report it first
swarm_reload_app action=status      # poll until state=ready
```

Compare `running_revision` with the `expect_revision` it gave you before saying
the Keeper is on the release. A reload restarts the API: workers keep running and
open pages reconnect once. It does NOT swap this Hive's worker engine. If
`worker_engine_update_required` says so, leave the swap to the operator, because
it stops running sessions.

## Never guess a path

Twice on 2026-08-26 a download directory was guessed instead of listed, and both
guesses were wrong in front of the operator. `build-release.sh` prints the
tarball path. `ls` the downloads directory. Print what you found.

## Afterwards

**Awaiting Release closes itself now — you do not have to.** Within five minutes
of the tag being pushed, Swarm asks each parked task's repository whether a
pushed tag carries every commit it recorded, and records the deployment for the
ones it does. That is what completes them. It was added because this step was
skipped across several releases and two tickets sat on the board saying
"waiting" for a day after the work was in people's hands.

What it will NOT do, and what is therefore still yours:

- Work in **Review** rather than Awaiting Release. A deployment does not close
  review work, and the sweep deliberately never touches it.
- A task whose commits are **split across releases**. It waits for the release
  carrying all of them, which is correct and occasionally not what you want.
- Any claim that something is **running**. The sweep checks a tag, so it records
  that the work was released. Watching it work in production is a different
  claim and still needs you.

So: record deployment evidence for anything the sweep cannot see, and say
plainly what was **not** proven — a released fix that nobody has watched work is
released, not verified.
