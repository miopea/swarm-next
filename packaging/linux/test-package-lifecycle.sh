#!/bin/sh
set -eu

repo_root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
test_root=$(mktemp -d)
trap 'case "$test_root" in /tmp/*) rm -rf -- "$test_root";; esac' EXIT HUP INT TERM

export HOME="$test_root/home"
export XDG_RUNTIME_DIR="$test_root/runtime"
export SWARM_INSTALL_ROOT="$HOME/.local/lib/swarm"
export SWARM_CONFIG_ROOT="$HOME/.config/swarm"
export SWARM_STATE_ROOT="$HOME/.local/state/swarm"
export SWARM_SYSTEMD_USER_ROOT="$HOME/.config/systemd/user"
export SWARM_BIN_ROOT="$HOME/.local/bin"
export SWARM_WORKSPACE_ROOT="$HOME/workspaces"
export SWARM_SYSTEMCTL_BIN="$test_root/systemctl"
export SWARM_CURL_BIN="$test_root/curl"
export SWARM_HEALTH_ATTEMPTS=1
export SWARM_DAILY_BACKUP_RETRY_SECONDS=0
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"

cat > "$SWARM_SYSTEMCTL_BIN" <<'EOF'
#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$HOME/systemctl.log"
if [ -f "$HOME/check-lifecycle-owner" ]; then
  if flock -n "$SWARM_STATE_ROOT/.package-lifecycle.lock" true; then
    printf 'service action had no lifecycle owner\n' > "$HOME/lifecycle-owner-missing"
    exit 1
  fi
  printf 'owned\n' >> "$HOME/lifecycle-owner-observed"
fi
# is-failed ANSWERS HONESTLY, or the updater's start-limit check is untestable.
# A stub that exits 0 for everything reports every unit as failed, so the check
# fires on every start and the log looks identical whether it works or not.
# systemd's convention is non-zero for "not failed", which is the state a
# healthy box is in; the marker file is how a test asks for the other one.
for stub_argument in "$@"; do
  if [ "$stub_argument" = "is-failed" ]; then
    [ -f "$HOME/unit-latched-failed" ] || exit 1
    exit 0
  fi
done
# is-active ANSWERS HONESTLY, by tracking what this stub was told to start and
# stop. A stub that exits 0 for everything reports every unit as permanently
# ACTIVE, so a caller that verifies its own stop waits forever — which is what
# happened the first time swarm-package started checking, on 2026-08-28.
#
# It is worth saying why the stub had to grow this rather than the check being
# softened: the check exists because `systemctl stop` returned on the operator's
# machine while the terminal host was still running. A harness that cannot
# represent "this unit is still up" cannot test the thing that broke.
stub_state="$HOME/unit-state"
mkdir -p "$stub_state"
stub_verb=
stub_units=
stub_now=
for stub_argument in "$@"; do
  case "$stub_argument" in
    --now) stub_now=1; continue;;
    --*) continue;;
  esac
  if [ -z "$stub_verb" ]; then stub_verb=$stub_argument; else stub_units="$stub_units $stub_argument"; fi
done
stub_mark() { for stub_unit in $stub_units; do : > "$stub_state/$stub_unit"; done; }
stub_clear() { for stub_unit in $stub_units; do rm -f "$stub_state/$stub_unit"; done; }
case "$stub_verb" in
  daemon-reload)
    if [ -f "$HOME/package-activation-fails" ] && [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "3.0.0" ]; then
      exit 1
    fi;;
  show)
    [ ! -f "$HOME/restore-state-unreadable" ] || exit 1
    # The API's process, as a test names it: one line per question, the last
    # line held. With no file this answers nothing, which the health wait reads
    # as systemd unable to say.
    case "$*" in
      *--property=MainPID*)
        [ -f "$HOME/api-main-pids" ] || exit 1
        head -n 1 "$HOME/api-main-pids"
        if [ "$(wc -l < "$HOME/api-main-pids")" -gt 1 ]; then
          sed -i 1d "$HOME/api-main-pids"
        fi
        exit 0;;
    esac
    if [ -f "$HOME/unit-state/swarm-api.service" ]; then printf 'active\n'; else printf 'inactive\n'; fi
    exit 0;;
  start|restart) stub_mark;;
  enable) [ -z "$stub_now" ] || stub_mark;;
  stop) [ ! -f "$HOME/restore-stop-refused" ] || exit 1; stub_clear;;
  disable) [ -z "$stub_now" ] || stub_clear;;
  is-active)
    for stub_unit in $stub_units; do [ -f "$stub_state/$stub_unit" ] || exit 3; done
    exit 0;;
esac
EOF
cat > "$SWARM_CURL_BIN" <<'EOF'
#!/bin/sh
set -eu
output=
previous=
for argument in "$@"; do
  case "$argument" in
    */api/v1/runtime/terminal-host/prepare-return)
      [ ! -f "$HOME/return-record-fails" ] || exit 22
      printf 'recorded\n' >> "$HOME/return-record.log"
      exit 0;;
    # The switch, as the API answers it. No file is an API that refuses.
    */api/v1/runtime/worker-engine-auto-update)
      [ -f "$HOME/auto-update" ] || exit 22
      printf '{"enabled":%s}\n' "$(cat "$HOME/auto-update")"
      exit 0;;
  esac
  if [ "$previous" = "--output" ]; then output=$argument; fi
  previous=$argument
done
if [ -n "$output" ]; then
  if [ -f "$HOME/restore-download-partial" ]; then
    printf 'incomplete database\n' > "$output"
    exit 18
  fi
  # A curl that SPEAKS THE CREDENTIAL BACK. No released curl is known to do
  # this for our config shape — that was measured — but the guarantee has to
  # hold for the next version of the tool, so the test asserts the channel is
  # closed rather than asserting curl's manners.
  if [ -f "$HOME/curl-leaks" ]; then
    printf 'curl: (26) Authorization: Bearer %s\n' "$(cat "$HOME/curl-leaks")" >&2
    exit 26
  fi
  if [ -f "$HOME/download-refusals" ] && [ "$(cat "$HOME/download-refusals")" -gt 0 ]; then
    printf '%s\n' "$(($(cat "$HOME/download-refusals") - 1))" > "$HOME/download-refusals"
    exit 22
  fi
  cp "$SWARM_STATE_ROOT/swarm.sqlite3" "$output"
  exit 0
fi
version=$(cat "$SWARM_INSTALL_ROOT/current/VERSION")
# An API that is still starting: it refuses this many probes, then answers.
if [ -f "$HOME/health-refusals" ] && [ "$(cat "$HOME/health-refusals")" -gt 0 ]; then
  printf '%s\n' "$(($(cat "$HOME/health-refusals") - 1))" > "$HOME/health-refusals"
  exit 7
fi
# A release that never answers, and what it wrote to the database before the
# installer gave up on it.
if [ -f "$HOME/unhealthy-version" ] && [ "$version" = "$(cat "$HOME/unhealthy-version")" ]; then
  printf 'refused\n' >> "$HOME/unhealthy-probes"
  [ ! -f "$HOME/new-build-database" ] || cp "$HOME/new-build-database" "$SWARM_STATE_ROOT/swarm.sqlite3"
  [ ! -f "$HOME/new-build-database-wal" ] || cp "$HOME/new-build-database-wal" "$SWARM_STATE_ROOT/swarm.sqlite3-wal"
  exit 7
fi
if [ -f "$HOME/restore-health-fails" ]; then
  rm "$HOME/restore-health-fails"
  [ ! -f "$HOME/restore-block-rollback" ] || touch "$HOME/restore-stop-refused"
  exit 22
fi
printf '%s\n' "$version" >> "$HOME/curl.log"
[ "$version" != "3.0.0" ] || printf 'database-v3\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
[ "$version" != "6.0.0" ] || printf 'database-v6\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
if [ "$version" = "6.0.0" ]; then
  if [ -f "$HOME/package-rollback-backup-missing" ]; then
    rm -f "$SWARM_STATE_ROOT/backups/pre-update-6.0.0.sqlite3"
  fi
  if [ -f "$HOME/package-rollback-stop-refused" ]; then
    touch "$HOME/restore-stop-refused"
  fi
fi
[ "$version" != "3.0.0" ] && [ "$version" != "6.0.0" ] && [ "$version" != "8.0.0" ]
EOF
chmod +x "$SWARM_SYSTEMCTL_BIN" "$SWARM_CURL_BIN"

# Any unit that runs swarm-package must be able to write everywhere
# swarm-package writes. systemd does not fail on a path outside ReadWritePaths;
# the unit starts and then cannot write, which reads as a hang rather than a
# permission error. This has now happened twice — the release install unit and
# the worker engine reconcile — so it is checked rather than remembered.
for unit in "$repo_root"/packaging/systemd-user/*.service.in; do
  grep -q 'ExecStart=.*swarm-package' "$unit" || continue
  required_paths='@INSTALL_ROOT@ @UNIT_ROOT@ @STATE_ROOT@ @BIN_ROOT@'
  case "$unit" in */swarm-database-backup.service.in) required_paths='@STATE_ROOT@';; esac
  for required in $required_paths; do
    grep -q "ReadWritePaths=.*$required" "$unit" || {
      printf 'unit %s runs swarm-package but cannot write %s\n' "$(basename "$unit")" "$required" >&2
      exit 1
    }
  done
done


# THE TWO SERVICES THAT DEAL IN WORKSPACES MUST AGREE ABOUT THE BOUNDARY.
#
# NEITHER UNIT MAY SANDBOX HOME. This guard replaces one that required
# ReadWritePaths=@WORKSPACE_ROOT@ in both units, which enforced the WORKAROUND
# rather than the property.
#
# The API reports on what workers can do and the terminal host does it. When
# only the reporter had ProtectHome=read-only it answered from a namespace
# nothing else lived in, found every workspace unwritable, and marked every
# worker Blocked while they ran perfectly. Adding one writable root narrowed
# that to workspaces outside it, so on 2026-09-11 a freshly built machine showed
# all eight workers Blocked while they answered broadcasts and told jokes.
#
# Originally found on a fresh WSL install on 2026-08-26, after the EROFS was
# read as a failing disk and chased through dumpe2fs, dmesg and Windows free
# space. The disk was healthy throughout. It hid on the machine it was written
# on, because there ~/projects is a separate filesystem ProtectHome does not
# cover -- so the developer layout was the one layout where it could not be seen.
#
# Checked here as well as in the Rust test, because these fail differently: the
# Rust test fails a build, this fails a package, and the unit that ships is what
# the operator actually gets.
for unit in swarm-api swarm-terminal-host; do
  if grep -qE '^[[:space:]]*ProtectHome=' \
    "$repo_root/packaging/systemd-user/$unit.service.in"; then
    printf '%s.service must not restrict home; the API and the terminal host have to agree about it\n' "$unit" >&2
    exit 1
  fi
  grep -q '^ProtectSystem=strict' \
    "$repo_root/packaging/systemd-user/$unit.service.in" || {
    printf '%s.service must still protect the system tree\n' "$unit" >&2
    exit 1
  }
done

# THE TERMINAL HOST MUST NOT HAVE A READ-ONLY HOME.
#
# It runs the operator's coding agents, and they write across $HOME as a matter
# of course. ProtectHome=read-only there fails in the worst available way:
# ReadWritePaths on a single FILE is a bind mount of one inode, and a writer
# that saves by atomic replace — temp file, rename over the target, which is
# what Claude Code does for ~/.claude.json — detaches from that inode. The write
# reports success and the file never changes.
#
# On 2026-08-26 that produced a fresh install asking for login and full
# onboarding on every wake, with ~/.claude.json byte-identical throughout: 517
# bytes, same inode, same mtime. Credentials inside the ~/.claude DIRECTORY
# persisted fine, which is the tell — a bind-mounted directory works, a
# bind-mounted file does not.
#
# ProtectSystem=strict still guards the system tree. Home is what this service
# exists to work in.
grep -q '^ProtectHome=' "$repo_root/packaging/systemd-user/swarm-terminal-host.service.in" && {
  printf 'swarm-terminal-host.service must not restrict $HOME: it runs agents that write there\n' >&2
  exit 1
}

# ONE WORKER'S COMMAND RUNNING OUT OF MEMORY MUST NOT STOP EVERY WORKER (ADR
# 0319). Every worker's commands run inside the terminal host, and systemd's
# default OOMPolicy=stop stops the whole unit when the kernel kills any process
# in it. On 2026-12-18 one worker's video test did that three times.
grep -q '^OOMPolicy=continue$' "$repo_root/packaging/systemd-user/swarm-terminal-host.service.in" || {
  printf 'swarm-terminal-host.service must set OOMPolicy=continue: one command running out of memory would stop every worker\n' >&2
  exit 1
}

# The API used to keep a read-only home here, on the reasoning that it runs no
# agent code. True, and irrelevant: it REPORTS on workspaces the terminal host
# writes to, and a report from a namespace where those are unwritable is a
# report about the reporter. Both units are now checked above for having no
# ProtectHome at all.
grep -q 'ReadWritePaths=-%h/.claude$' \
  "$repo_root/packaging/systemd-user/swarm-api.service.in" || {
  printf 'swarm-api.service needs ~/.claude for resume history, tolerated when absent\n' >&2
  exit 1
}

# And every placeholder any template uses must be one the renderer substitutes.
for placeholder in $(grep -ho '@[A-Z_]*@' "$repo_root"/packaging/systemd-user/*.in | sort -u); do
  grep -q "s|$placeholder|" "$repo_root/packaging/linux/swarm-package" || {
    printf 'template placeholder %s has no substitution in swarm-package\n' "$placeholder" >&2
    exit 1
  }
done

# The platform swarm-package installs on this machine, and one it must refuse
# (ADR 0242). Every bundle below is built for this machine.
case "$(uname -m)" in
  aarch64|arm64) this_platform=linux-aarch64; other_platform=linux-x86_64;;
  *) this_platform=linux-x86_64; other_platform=linux-aarch64;;
esac

make_bundle() {
  version=$1
  protocol=${2:-5}
  # The oldest engine protocol the bundle's API drives (ADR 0157). Left out, the
  # bundle predates that and drives only its own protocol.
  oldest_engine=${3:-}
  bundle="$test_root/bundle-$version"
  mkdir -p "$bundle/bin" "$bundle/web/assets" "$bundle/systemd-user"
  for binary in swarm-api swarm-terminal-host swarmctl; do
    cat > "$bundle/bin/$binary" <<'EOF'
#!/bin/sh
if [ "$(basename "$0")" = "swarmctl" ]; then
  command=${1:-}
  printf '%s\n' "$command" >> "$HOME/swarmctl.log"
  if [ "$command" = "verify-database" ]; then
    cat "$(dirname "$0")/../VERSION" >> "$HOME/verify-release.log"
    # A corrupt backup is otherwise unreachable from here, and the refusal it
    # produces is one of the failures the operator named as uninformative.
    [ ! -f "$HOME/verify-fails" ] || exit 1
    if [ -f "$HOME/restore-migration" ]; then
      case "$2" in
        */.restore-incoming-*) printf 'migrated-restore\n' > "$2";;
        "$HOME/hive-backup.sqlite3") printf 'SOURCE-MUTATED\n' > "$2";;
      esac
    fi
    case "$2" in */.restore-candidate-*) [ ! -f "$HOME/restore-rollback-invalid" ] || exit 1;; esac
    # AS THE REAL ONE DOES SINCE 2026-09-04: a file that does not exist is
    # refused, not created. A stub that accepted it is how a schema probe that
    # answers nothing on any real release went unnoticed.
    [ -e "$2" ] || exit 1
    # AS THE REAL ONE DOES WHERE A TEST ASKS: TaskStore::open migrates an older
    # file to this build's schema and refuses a newer one. A stub that never
    # migrated is how "restore, then roll back" was the advice for a database
    # ahead of its target while it could not work (ADR 0231).
    if [ -f "$HOME/verify-migrates" ]; then
      build_schema=$(cat "$HOME/release-schema-$(cat "$(dirname "$0")/../VERSION")")
      file_schema=$(printf '%d' "0x$(od -An -tx1 -j60 -N4 "$2" | tr -d ' \n')")
      [ "$file_schema" -le "$build_schema" ] || exit 1
      if [ "$file_schema" -lt "$build_schema" ]; then
        printf "$(printf '\\%03o\\%03o\\%03o\\%03o' $((build_schema >> 24 & 255)) $((build_schema >> 16 & 255)) $((build_schema >> 8 & 255)) $((build_schema & 255)))" \
          | dd of="$2" bs=1 seek=60 conv=notrunc 2>/dev/null
      fi
    fi
    case "$2" in
      */.package-rollback-live.sqlite3)
        cat "$(dirname "$0")/../VERSION" >> "$HOME/live-verify.log"
        [ ! -f "$2-wal" ] || printf 'with-wal\n' >> "$HOME/live-verify.log"
        [ ! -f "$HOME/live-verify-fails" ] || exit 1;;
    esac
  fi
  # The migration version this build carries, when a test names one. A build
  # with no file is a release older than the command, which refuses it.
  if [ "$command" = "schema-version" ]; then
    build_schema_file="$HOME/release-schema-$(cat "$(dirname "$0")/../VERSION")"
    [ -f "$build_schema_file" ] || exit 2
    cat "$build_schema_file"
    exit 0
  fi
  if [ "$command" = "status" ]; then
    running=0
    [ ! -f "$HOME/running-sessions" ] || running=$(cat "$HOME/running-sessions")
    # A host too old to classify OMITS these keys rather than reporting zero.
    # Modelled as absence on purpose: reading a missing key as "nobody is busy"
    # is the exact failure the three-way predicate exists to prevent.
    if [ -f "$HOME/host-cannot-report-busy" ]; then
      printf '{"protocol_version":5,"running_sessions":%s}\n' "$running"
    else
      busy=0
      [ ! -f "$HOME/busy-sessions" ] || busy=$(cat "$HOME/busy-sessions")
      unreadable=0
      [ ! -f "$HOME/unreadable-sessions" ] || unreadable=$(cat "$HOME/unreadable-sessions")
      printf '{"protocol_version":5,"running_sessions":%s,"busy_sessions":%s,"unreadable_sessions":%s}\n' \
        "$running" "$busy" "$unreadable"
    fi
  fi
fi
exit 0
EOF
    chmod +x "$bundle/bin/$binary"
  done
  printf '<!doctype html><title>test</title>\n' > "$bundle/web/index.html"
  printf 'export const version = "%s";\n' "$version" > "$bundle/web/assets/app-$version.js"
  cp "$repo_root/packaging/systemd-user/"*.in "$bundle/systemd-user/"
  if [ "$version" = "1.0.0" ]; then
    rm -f "$bundle/systemd-user/swarm-database-backup.service.in" "$bundle/systemd-user/swarm-database-backup.timer.in"
  fi
  cp "$repo_root/packaging/linux/swarm-package" "$bundle/"
  chmod +x "$bundle/swarm-package"
  printf '%s\n' "$version" > "$bundle/VERSION"
  printf '%s\n' "$this_platform" > "$bundle/PLATFORM"
  printf '%s\n' "$protocol" > "$bundle/PROTOCOL"
  [ -z "$oldest_engine" ] || printf '%s\n' "$oldest_engine" > "$bundle/OLDEST_ENGINE_PROTOCOL"
  (cd "$bundle" && find bin web systemd-user -type f -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS && sha256sum swarm-package >> SHA256SUMS)
}

make_bundle 1.0.0
make_bundle 2.0.0
make_bundle 3.0.0
make_bundle 4.0.0 6
make_bundle 5.0.0
make_bundle 6.0.0 7
make_bundle 7.0.0 7
make_bundle 8.0.0 8
package="$repo_root/packaging/linux/swarm-package"

# A BUNDLE BUILT FOR ANOTHER CPU IS REFUSED BEFORE ANYTHING IS MADE (ADR 0242).
# Its programs cannot run here, so installing it would leave no working API.
make_bundle 1.5.0
foreign="$test_root/bundle-1.5.0"
printf '%s\n' "$other_platform" > "$foreign/PLATFORM"
if "$package" install "$foreign" 2>"$test_root/foreign.err"; then
  echo "a bundle built for $other_platform was installed on $this_platform" >&2
  exit 1
fi
grep -q "built for $other_platform and this machine runs $this_platform" "$test_root/foreign.err" \
  || { echo "the refusal did not name both platforms: $(cat "$test_root/foreign.err")" >&2; exit 1; }
for untouched in "$SWARM_INSTALL_ROOT" "$SWARM_CONFIG_ROOT/swarm.env" "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"; do
  [ ! -e "$untouched" ] || { echo "a refused foreign bundle still made $untouched" >&2; exit 1; }
done
# A bundle with no PLATFORM file predates ARM builds and is an Intel build. Its
# checksums are broken here so that getting past the platform check is visible
# as the next refusal, with nothing installed either way.
rm -f "$foreign/PLATFORM"
cp "$foreign/SHA256SUMS" "$test_root/foreign.sums"
printf '%064d  bin/swarm-api\n' 0 >> "$foreign/SHA256SUMS"
if "$package" install "$foreign" 2>"$test_root/foreign.err"; then
  echo "a bundle with broken checksums was installed" >&2
  exit 1
fi
if [ "$this_platform" = linux-x86_64 ]; then
  if ! grep -q 'checksum verification failed' "$test_root/foreign.err" || grep -q 'built for' "$test_root/foreign.err"; then
    echo "a bundle from before PLATFORM files was not taken as an Intel build: $(cat "$test_root/foreign.err")" >&2
    exit 1
  fi
else
  grep -q "built for linux-x86_64" "$test_root/foreign.err" \
    || { echo "a bundle from before PLATFORM files was not refused as an Intel build: $(cat "$test_root/foreign.err")" >&2; exit 1; }
fi
cp "$test_root/foreign.sums" "$foreign/SHA256SUMS"
[ ! -e "$SWARM_INSTALL_ROOT" ] || { echo "a refused bundle still made $SWARM_INSTALL_ROOT" >&2; exit 1; }

# Initial install owns both API/browser and terminal-host pointers.
"$package" install "$test_root/bundle-1.0.0"
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "1.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ]
[ "$(readlink "$SWARM_BIN_ROOT/swarm-terminal-host")" = "$SWARM_INSTALL_ROOT/host-current/bin/swarm-terminal-host" ]
# And as an update: the running release stays, and nothing of the foreign one lands.
printf '%s\n' "$other_platform" > "$foreign/PLATFORM"
if "$package" update "$foreign" 2>"$test_root/foreign.err"; then
  echo "an update to a bundle built for $other_platform went through on $this_platform" >&2
  exit 1
fi
grep -q "built for $other_platform" "$test_root/foreign.err" \
  || { echo "the update refusal did not name the bundle's platform: $(cat "$test_root/foreign.err")" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "1.0.0" ] || { echo "a refused foreign update moved the current release" >&2; exit 1; }
[ ! -e "$SWARM_INSTALL_ROOT/releases/1.5.0" ] || { echo "a refused foreign update still unpacked its release" >&2; exit 1; }
[ -f "$SWARM_CONFIG_ROOT/swarm.env" ]
[ "$(stat -c %a "$SWARM_CONFIG_ROOT/swarm.env")" = "600" ]
grep -q '127.0.0.1:8766' "$SWARM_CONFIG_ROOT/swarm.env"
grep -q "SWARM_WORKSPACE_ROOTS=$SWARM_WORKSPACE_ROOT" "$SWARM_CONFIG_ROOT/swarm.env"
grep -q "$SWARM_INSTALL_ROOT/current/bin/swarm-api" "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
grep -q "$SWARM_INSTALL_ROOT/host-current/bin/swarm-terminal-host" "$SWARM_SYSTEMD_USER_ROOT/swarm-terminal-host.service"
grep -q "$SWARM_INSTALL_ROOT/current/swarm-package reconcile-host-requested" "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.service"
grep -q "ReadWritePaths=$SWARM_STATE_ROOT" "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.service"
grep -q '^Wants=swarm-terminal-host.service$' "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.service"
if grep -Eq '^(Requires|BindsTo|PartOf)=.*swarm-terminal-host.service' "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.service"; then
  echo "Engine updater must survive the host restart to verify health or roll back" >&2
  exit 1
fi
grep -q "PathChanged=$SWARM_STATE_ROOT/worker-engine-maintenance.request" "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.path"
tr -d '\r' < "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.timer" | grep -q '^OnUnitActiveSec=2min$'
# Either of these leaves the timer with no next run once the session manager
# has restarted (ADR 0337).
grep -q '^OnActiveSec=2min$' "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.timer"
if grep -Eq '^(OnBootSec|OnStartupSec|Persistent)=' "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.timer"; then
  printf '%s\n' 'The engine update timer would not survive a session manager restart' >&2
  exit 1
fi
grep -q 'swarm-host-reconcile.path' "$SWARM_SYSTEMD_USER_ROOT/swarm.target"
grep -q 'swarm-host-reconcile.timer' "$SWARM_SYSTEMD_USER_ROOT/swarm.target"
grep -q "SWARM_ASSET_ROOT=$SWARM_INSTALL_ROOT/assets" "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
grep -q "SWARM_DATABASE_PATH=$SWARM_STATE_ROOT/swarm.sqlite3" "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
grep -q "SWARM_MAINTENANCE_REQUEST_PATH=$SWARM_STATE_ROOT/worker-engine-maintenance.request" "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
grep -q "EnvironmentFile=-$SWARM_CONFIG_ROOT/swarm-dev.env" "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
if grep -q 'CLAUDE_CONFIG_DIR' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"; then
  echo "Workers must use the default Claude configuration directory" >&2
  exit 1
fi
grep -q 'ReadWritePaths=-%h/.claude$' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
grep -q 'ReadWritePaths=-%h/.claude.json$' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
grep -q 'PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
grep -q '^Environment=MALLOC_ARENA_MAX=2$' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
for allocator_unit in "$SWARM_SYSTEMD_USER_ROOT"/*.service; do
  [ "$allocator_unit" = "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service" ] && continue
  if grep -q 'MALLOC_ARENA_MAX' "$allocator_unit"; then
    printf 'API allocator policy leaked into %s\n' "$allocator_unit" >&2
    exit 1
  fi
done
grep -q '^Wants=swarm-terminal-host.service$' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
if grep -q '^Requires=swarm-terminal-host.service$' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"; then
  echo "API must remain online during a controlled terminal-host restart" >&2
  exit 1
fi
grep -q "PathExists=$SWARM_STATE_ROOT/development-reload.request" "$SWARM_SYSTEMD_USER_ROOT/swarm-development-reload.path"
grep -q "ReadWritePaths=$SWARM_INSTALL_ROOT $SWARM_STATE_ROOT $SWARM_WORKSPACE_ROOT" "$SWARM_SYSTEMD_USER_ROOT/swarm-development-reload.service"
grep -q '^Environment=PATH=%h/.cargo/bin:%h/.local/share/pnpm:%h/.local/bin:/usr/local/bin:/usr/bin:/bin$' "$SWARM_SYSTEMD_USER_ROOT/swarm-development-reload.service"
[ -f "$SWARM_INSTALL_ROOT/assets/app-1.0.0.js" ]
[ -d "$SWARM_WORKSPACE_ROOT/queen" ]
grep -q "ReadWritePaths=$SWARM_STATE_ROOT" "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"
if grep -q 'CLAUDE_CONFIG_DIR' "$SWARM_SYSTEMD_USER_ROOT/swarm-terminal-host.service"; then
  echo "Workers must use the default Claude configuration directory" >&2
  exit 1
fi
# The INVERSE of the swarm-api assertion above, and deliberately so. The API
# keeps ProtectHome=read-only, so it needs those two single-file binds to reach
# Claude's credentials at all. The terminal host dropped ProtectHome entirely,
# which makes the binds not merely unnecessary but harmful: a bind mount of one
# inode cannot survive a writer that renames a fresh file over the old one, so
# every credential refresh landed on a detached inode and every wake asked the
# worker to onboard again. Absence here is the fix, not an omission.
if grep -qE '^ReadWritePaths=-?%h/\.claude(\.json)?$' \
     "$SWARM_SYSTEMD_USER_ROOT/swarm-terminal-host.service"; then
  echo "swarm-terminal-host must NOT bind ~/.claude as single files -- a bind of" >&2
  echo "one inode breaks Claude's atomic credential writes; it has no ProtectHome" >&2
  echo "and reaches its home directly." >&2
  exit 1
fi
grep -q 'SWARM_CLAUDE_SETTINGS_PATH=%h/.claude/settings.json' "$SWARM_SYSTEMD_USER_ROOT/swarm-terminal-host.service"
grep -q 'PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin' "$SWARM_SYSTEMD_USER_ROOT/swarm-terminal-host.service"
grep -q '^RuntimeDirectory=swarm$' "$SWARM_SYSTEMD_USER_ROOT/swarm-terminal-host.service"
if grep -q '^RuntimeDirectory=' "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service"; then
  echo "API must not own the terminal host runtime directory" >&2
  exit 1
fi
[ -x "$SWARM_INSTALL_ROOT/current/swarm-package" ]
[ -d "$SWARM_STATE_ROOT/providers/claude" ]

# An ordinary app/API update repairs the stable worker bridge launcher without
# moving or restarting the independently pinned terminal host.
rm -f "$SWARM_BIN_ROOT/swarm-terminal-host"

# Development mode is explicit, checkout-scoped, same-port, and restarts only
# the replaceable API when it is enabled or disabled.
dev_checkout="$HOME/projects/swarm-next"
mkdir -p "$dev_checkout/packaging/linux"
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
exit 1
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"
git -C "$dev_checkout" init -q
git -C "$dev_checkout" config user.name "Swarm Package Test"
git -C "$dev_checkout" config user.email "swarm-package-test@example.invalid"
git -C "$dev_checkout" add packaging/linux/build-development-release.sh
git -C "$dev_checkout" commit -qm "test development checkout"
: > "$HOME/systemctl.log"
"$package" enable-development "$dev_checkout"
grep -q "^SWARM_DEV_CHECKOUT=$dev_checkout$" "$SWARM_CONFIG_ROOT/swarm-dev.env"
grep -q "^SWARM_DEV_RELOAD_REQUEST_PATH=$SWARM_STATE_ROOT/development-reload.request$" "$SWARM_CONFIG_ROOT/swarm-dev.env"
grep -q "^SWARM_DEV_RELOAD_STATUS_PATH=$SWARM_STATE_ROOT/development-reload.status$" "$SWARM_CONFIG_ROOT/swarm-dev.env"
[ "$(cat "$SWARM_STATE_ROOT/development-reload.status")" = "state=idle" ]
grep -q "ReadWritePaths=$SWARM_INSTALL_ROOT $SWARM_STATE_ROOT $dev_checkout" "$SWARM_SYSTEMD_USER_ROOT/swarm-development-reload.service"
grep -q '^--user enable --now swarm-development-reload.path$' "$HOME/systemctl.log"
grep -q '^--user restart swarm-api.service$' "$HOME/systemctl.log"
if grep -q 'restart swarm-terminal-host.service' "$HOME/systemctl.log"; then
  echo "development enable touched the terminal host" >&2
  exit 1
fi
# A PROTOCOL CHANGE IS REFUSED BEFORE THE BUILD, NOT AFTER IT.
#
# A reload ends in `update`, which refuses a protocol change by design — and on
# 2026-08-27 that refusal arrived at the end of a five-minute build, every time,
# for three hours. The build script here exits 1, so if the refusal came late
# this test could not tell the two failures apart: the marker file is what
# proves the builder was never reached.
mkdir -p "$dev_checkout/crates/swarm-terminal/src"
printf 'pub const PROTOCOL_VERSION: u16 = 99;\n' > "$dev_checkout/crates/swarm-terminal/src/ipc.rs"
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
touch "$HOME/the-builder-ran"
exit 1
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"
rm -f "$HOME/the-builder-ran"
printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
protocol_service_calls=$(wc -l < "$HOME/systemctl.log")
protocol_refusal=$("$package" reload-development 2>&1 || true)
case "$protocol_refusal" in
  *migrate-protocol*) :;;
  *) echo "the reload refusal does not name migrate-protocol: $protocol_refusal" >&2; exit 1;;
esac
case "$protocol_refusal" in
  *"STOPS EVERY WORKER"*) :;;
  *) echo "the reload refusal does not say the migration stops workers" >&2; exit 1;;
esac
[ ! -f "$HOME/the-builder-ran" ] || { echo "the reload built before refusing" >&2; exit 1; }
[ ! -e "$SWARM_STATE_ROOT/development-reload.request" ] \
  || { echo "protocol refusal left a request that retriggers the watcher" >&2; exit 1; }
[ "$(wc -l < "$HOME/systemctl.log")" -eq "$protocol_service_calls" ] \
  || { echo "protocol refusal changed a service" >&2; exit 1; }
grep -q '^step=protocol-change$' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "the status did not record why the reload was refused" >&2; exit 1; }
# A CHECKOUT WHOSE API STILL DRIVES THE INSTALLED ENGINE IS NOT REFUSED (ADR
# 0157). It reloads like any other: the app moves, the engine waits for its
# card. The builder here still exits 1, so reaching it is the whole proof.
printf 'pub const PROTOCOL_VERSION: u16 = 99;\npub const OLDEST_ENGINE_PROTOCOL: u16 = %s;\n' \
  "$(cat "$SWARM_INSTALL_ROOT/host-current/PROTOCOL")" > "$dev_checkout/crates/swarm-terminal/src/ipc.rs"
rm -f "$HOME/the-builder-ran"
printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
drives_reload=$("$package" reload-development 2>&1 || true)
[ -f "$HOME/the-builder-ran" ] \
  || { echo "a checkout that drives the installed engine was refused before the build: $drives_reload" >&2; exit 1; }
! grep -q '^step=protocol-change$' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "a checkout that drives the installed engine was recorded as a protocol change" >&2; exit 1; }
printf 'pub const PROTOCOL_VERSION: u16 = 99;\n' > "$dev_checkout/crates/swarm-terminal/src/ipc.rs"
# An explicit preparation request builds and stages through the same service,
# but does not activate a package or contact a running worker engine.
export SWARM_TEST_PREPARE_BUNDLE="$test_root/bundle-4.0.0"
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
set -eu
cp -R "$SWARM_TEST_PREPARE_BUNDLE" "$1/prepared"
printf '%s\n' "$1/prepared"
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"
printf 'operation=prepare-protocol\n' > "$SWARM_STATE_ROOT/development-reload.request"
prepare_reload_services=$(wc -l < "$HOME/systemctl.log")
prepare_reload_commands=$(wc -l < "$HOME/swarmctl.log")
prepare_reload_current=$(readlink "$SWARM_INSTALL_ROOT/current")
"$package" reload-development
grep -q '^state=deferred$' "$SWARM_STATE_ROOT/development-reload.status"
[ -f "$SWARM_STATE_ROOT/protocol-migration.manual" ]
[ "$(readlink "$SWARM_INSTALL_ROOT/current")" = "$prepare_reload_current" ]
[ "$(wc -l < "$HOME/systemctl.log")" -eq "$prepare_reload_services" ]
[ "$(wc -l < "$HOME/swarmctl.log")" -eq "$prepare_reload_commands" ]
[ ! -e "$SWARM_STATE_ROOT/development-reload.request" ]
rm "$SWARM_STATE_ROOT/protocol-migration.pending" "$SWARM_STATE_ROOT/protocol-migration.manual"
unset SWARM_TEST_PREPARE_BUNDLE

# Back to a checkout whose protocol agrees, so the rest of this file is unaffected.
printf 'pub const PROTOCOL_VERSION: u16 = 5;\n' > "$dev_checkout/crates/swarm-terminal/src/ipc.rs"
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
exit 1
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"

cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
echo "   Compiling swarm-api v0.0.0" >&2
echo "error[E0433]: failed to resolve: use of undeclared crate or module \`nope\`" >&2
echo "error: could not compile \`swarm-api\` (lib) due to 1 previous error" >&2
exit 1
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"

printf 'state=requested\n' > "$SWARM_STATE_ROOT/development-reload.status"
printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
mkdir -p "$SWARM_STATE_ROOT/development-build/stale-one" "$SWARM_STATE_ROOT/development-build/stale-two"
printf 'stale\n' > "$SWARM_STATE_ROOT/development-build/stale-one/file"
if "$package" reload-development; then
  echo "failing development build unexpectedly succeeded" >&2
  exit 1
fi
grep -q '^state=failed$' "$SWARM_STATE_ROOT/development-reload.status"

# WHY THIS IS ASSERTED SEPARATELY FROM state=failed. Every reload failure used
# to write the same status, so the control room said "did not compile" whether
# the compiler had spoken or not — and on 2026-08-27 it said exactly that about
# a build that compiled fine and was refused at install. state=failed is the
# fact; reason and detail are what make it actionable without journalctl.
grep -q '^step=build$' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "a failed build did not record step=build" >&2; exit 1; }
grep -q '^detail=.*E0433' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "the status did not carry the compiler's own error line" >&2; exit 1; }
# One line, no newlines: the file is parsed as key=value, and a detail carrying
# a newline would silently become a key of its own.
[ "$(wc -l < "$SWARM_STATE_ROOT/development-reload.status")" -eq 5 ] \
  || { echo "the failure status is not five lines" >&2; exit 1; }
grep -q '^changed=nothing$' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "a failed build did not record that nothing changed" >&2; exit 1; }

# Nor is a build that COMPILES and then cannot write its bundle. On 2026-11-05
# the disk filled while the binaries were being copied in, and the reload said
# "did not compile". The builder exits 73 for this (test-development-builder.sh
# holds that side). The cause is the writer's own line, which comes long after a
# clean build's "Compiling thiserror", so it cannot be the first line that
# mentions an error.
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
echo "   Compiling thiserror v2.0.12" >&2
echo "    Finished \`release\` profile [optimized] target(s) in 1m 57s" >&2
echo "cp: error writing '$1/swarm-dev/bin/swarmctl': No space left on device" >&2
echo "swarm-build: the build compiled, but writing its bundle to $1 failed" >&2
exit 73
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"
printf 'state=requested\n' > "$SWARM_STATE_ROOT/development-reload.status"
printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
if write_failure=$("$package" reload-development 2>&1); then
  echo "a bundle that could not be written unexpectedly succeeded" >&2
  exit 1
fi
grep -q '^step=write-bundle$' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "a bundle that could not be written was not recorded as step=write-bundle" >&2; exit 1; }
grep -q "^detail=cp: error writing '.*/swarmctl': No space left on device$" "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "the status did not carry the writer's own error" >&2; exit 1; }
case "$write_failure" in
  *"did not compile"*) echo "a build that compiled was reported as not compiling: $write_failure" >&2; exit 1;;
esac
case "$write_failure" in
  *"swarm-package: the development build could not write its bundle to $SWARM_STATE_ROOT/development-build: cp: error writing"*"No space left on device"*) :;;
  *) echo "the reload's own message does not name the write and its cause: $write_failure" >&2; exit 1;;
esac

# A build that COMPILES and is refused at install must not be called a compile
# error. This is the case the operator hit.
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
bundle="$1/refused"
mkdir -p "$bundle"
cat > "$bundle/swarm-package" <<'INNER'
#!/bin/sh
echo "swarm-package: this release speaks terminal-host protocol 10 and the installed host speaks 9" >&2
exit 1
INNER
chmod +x "$bundle/swarm-package"
echo "$bundle"
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"
printf 'state=requested\n' > "$SWARM_STATE_ROOT/development-reload.status"
printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
if "$package" reload-development; then
  echo "a refused install unexpectedly succeeded" >&2
  exit 1
fi
grep -q '^step=install$' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "a refused install was not recorded as an install failure" >&2; exit 1; }
grep -q '^detail=.*protocol 10 and the installed host speaks 9' "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "the status did not carry the installer's own refusal" >&2; exit 1; }

# Back to a plainly failing builder for the state the rest of this file expects.
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
cp -R "$SWARM_TEST_PENDING_BUNDLE" "$1/prepared"
printf '%s\n' "$1/prepared"
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"
printf '3\n' > "$HOME/running-sessions"
printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
SWARM_TEST_PENDING_BUNDLE="$test_root/bundle-4.0.0" "$package" reload-development
grep -q '^state=deferred$' "$SWARM_STATE_ROOT/development-reload.status"
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "1.0.0" ]
[ -f "$SWARM_STATE_ROOT/protocol-migration.pending" ]
rm "$SWARM_STATE_ROOT/protocol-migration.pending" "$HOME/running-sessions"

# A WORKER AT WORK IN THE CHECKOUT DOES NOT SPOIL A RELOAD (ADR 0326).
#
# On 2026-12-19 a worker's edits during a build made the reload refuse, and on
# 2026-12-17 a branch switched during one went unseen and was installed. The
# builder here does to the checkout what a test asks of a worker, then records
# what it read and where, so each case reads the build and not the status alone.
reload_copy="$dev_checkout/target/reload/source"
reload_source_file="crates/swarm-terminal/src/built.rs"
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
(cd "$HOME/projects/swarm-next" && sh -ec "${SWARM_TEST_MID_BUILD:-:}")
{
  printf 'in=%s\n' "$root"
  printf 'read=%s\n' "$(cat "$root/crates/swarm-terminal/src/built.rs")"
  printf 'revision=%s\n' "$(git -C "$root" rev-parse --short=12 HEAD)"
  printf 'target=%s\n' "${CARGO_TARGET_DIR:-}"
  printf 'package=%s\n' "$(cat "$root/web/node_modules/vite/package.json")"
  printf 'gone=%s\n' "$([ -e "$root/crates/removed.rs" ] || echo yes)"
} > "$HOME/reload-build"
printf 'left by a build\n' > "$root/web/node_modules/.build-leftover"
cp -R "$SWARM_TEST_PENDING_BUNDLE" "$1/prepared"
printf '%s\n' "$1/prepared"
EOF
printf '/target/\nnode_modules/\n' > "$dev_checkout/.gitignore"
mkdir -p "$dev_checkout/web/node_modules/vite" "$dev_checkout/node_modules/.pnpm"
printf '<!doctype html>\n' > "$dev_checkout/web/index.html"
printf 'installed vite\n' > "$dev_checkout/web/node_modules/vite/package.json"
printf 'lock 1\n' > "$dev_checkout/pnpm-lock.yaml"
cp "$dev_checkout/pnpm-lock.yaml" "$dev_checkout/node_modules/.pnpm/lock.yaml"
printf 'first\n' > "$dev_checkout/$reload_source_file"
printf 'old\n' > "$dev_checkout/crates/removed.rs"
mkdir -p "$dev_checkout/docs"
printf 'a guide\n' > "$dev_checkout/docs/guide.md"
commit_checkout() {
  git -C "$dev_checkout" add .gitignore crates docs web packaging pnpm-lock.yaml
  git -C "$dev_checkout" commit -qm "$1"
}
commit_checkout "a checkout with a web app"
export SWARM_TEST_PENDING_BUNDLE="$test_root/bundle-4.0.0"
printf '3\n' > "$HOME/running-sessions"
# Runs one reload while a worker does $1 in the checkout, and says how it ended.
reload_while() {
  rm -f "$HOME/reload-build" "$SWARM_STATE_ROOT/protocol-migration.pending"
  printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
  if SWARM_TEST_MID_BUILD=$1 "$package" reload-development > "$HOME/reload-output" 2>&1; then
    reload_ended=accepted
  else
    reload_ended=refused
  fi
}
built() {
  grep -qxF "$1" "$HOME/reload-build" \
    || { echo "$2: expected $1" >&2; cat "$HOME/reload-build" "$HOME/reload-output" >&2; exit 1; }
}
accepted() {
  [ "$reload_ended" = accepted ] || { echo "$1 stopped a reload" >&2; cat "$HOME/reload-output" >&2; exit 1; }
}
refused_as_moved() {
  [ "$reload_ended" = refused ] && grep -q '^step=source-moved$' "$SWARM_STATE_ROOT/development-reload.status" \
    || { echo "$1 was not refused as a source that moved" >&2; cat "$HOME/reload-output" >&2; exit 1; }
}

# 1. Edited while it builds: the commit is built, and the edit stays the worker's.
reload_revision=$(git -C "$dev_checkout" rev-parse --short=12 HEAD)
reload_while "printf 'edited\n' > $reload_source_file"
accepted "an edit during a build"
built "in=$reload_copy" "a clean checkout was not built from a copy"
built "read=first" "an edit during a build reached it"
built "revision=$reload_revision" "the copy is not the commit the reload started from"
built "target=$dev_checkout/target/reload" "the copy does not have a target folder of its own"
built "package=installed vite" "the copy does not have the checkout's web packages"
grep -qxF "swarm-package: building commit $reload_revision from a copy of it" "$HOME/reload-output" \
  || { echo "a build from the copy did not say so" >&2; exit 1; }
grep -qxF "revision=$reload_revision" "$SWARM_STATE_ROOT/development-reload.status" \
  || { echo "the status does not name the commit that was built" >&2; exit 1; }
[ "$(cat "$dev_checkout/$reload_source_file")" = edited ] \
  || { echo "a reload changed the worker's own file" >&2; exit 1; }
[ ! -e "$dev_checkout/web/node_modules/.build-leftover" ] \
  || { echo "a build from the copy wrote into the checkout's web packages" >&2; exit 1; }

# 2. Unsaved changes are still what a reload builds, in the checkout itself.
reload_while :
accepted "unsaved changes that held still"
built "in=$dev_checkout" "unsaved changes were not built in the checkout"
built "read=edited" "unsaved changes were left out of the build"
grep -q '^swarm-package: building in the checkout itself: it has unsaved changes' "$HOME/reload-output" \
  || { echo "a build in the checkout did not say why" >&2; exit 1; }

# 3. And they must still hold still, as they have had to since 2026-08-30.
reload_while "printf 'edited again\n' > $reload_source_file"
refused_as_moved "an edit to unsaved work that was being built"
# A file git does not know yet is only a name to git, so its content counts too.
printf 'new\n' > "$dev_checkout/crates/untracked.rs"
reload_while "printf 'new and edited\n' > crates/untracked.rs"
refused_as_moved "an edit to a new file that was being built"
rm "$dev_checkout/crates/untracked.rs"
# What a build never reads may change under it.
reload_while "printf 'a note\n' > NOTES.md"
accepted "a note written beside the source"
rm "$dev_checkout/NOTES.md"

# 4. The copy follows the checkout to its next commit, and a file that commit
# removes goes. A worker who then switches branch does not reach it either.
git -C "$dev_checkout" rm -q crates/removed.rs
commit_checkout "the edit, and a file removed"
reload_revision=$(git -C "$dev_checkout" rev-parse --short=12 HEAD)
reload_while "git switch -q -c other HEAD~1"
accepted "a branch switched during a build"
built "in=$reload_copy" "the second clean reload was not built from the copy"
built "read=edited again" "the copy did not follow the checkout to its next commit"
built "revision=$reload_revision" "a branch switched during a build reached it"
built "gone=yes" "a file the commit removed is still in the copy"

# 5. A copy a killed reload left unusable is made again, AND NOTHING IS DONE TO
# THE CHECKOUT INSTEAD. The copy is inside it, so git, finding no repository in
# a damaged copy, goes on up to the checkout's: a reset meant for the copy then
# threw away a worker's unsaved work. A document is not a build input, so the
# checkout still counts as having nothing unsaved.
reload_revision=$(git -C "$dev_checkout" rev-parse --short=12 HEAD)
printf 'an unsaved guide\n' > "$dev_checkout/docs/guide.md"
for damage in ': > .git/index.lock' 'rm .git/HEAD' ': > .git/HEAD' 'rm -r .git/objects' 'rm -r .git/refs' \
  'rm -r .git && mkdir .git' 'rm -r .git'; do
  (cd "$reload_copy" && sh -ec "$damage")
  reload_while :
  [ "$(cat "$dev_checkout/docs/guide.md")" = "an unsaved guide" ] \
    || { echo "a copy damaged by '$damage' cost the worker an unsaved file" >&2; exit 1; }
  accepted "a copy damaged by '$damage'"
  built "in=$reload_copy" "a copy damaged by '$damage' was not made again"
  built "revision=$reload_revision" "a copy damaged by '$damage' is not the checkout's commit"
  built "read=first" "a copy damaged by '$damage' is missing the source"
done
git -C "$dev_checkout" diff --quiet -- crates web packaging || { echo "a damaged copy changed the checkout" >&2; exit 1; }
printf 'a guide\n' > "$dev_checkout/docs/guide.md"

# 6. The copy reads the checkout's installed web packages, so other ones
# installed while it builds are not what the commit's lock file names.
reload_while "printf 'lock 2\n' > node_modules/.pnpm/lock.yaml"
refused_as_moved "a build from the copy whose web packages were replaced"
cp "$dev_checkout/pnpm-lock.yaml" "$dev_checkout/node_modules/.pnpm/lock.yaml"

# 7. Web packages that are not the commit's are for the checkout itself to put
# right. Built there, a branch switched during the build is seen and refused: it
# leaves nothing unsaved, so it used to read as a checkout that had held still.
printf 'lock 0\n' > "$dev_checkout/node_modules/.pnpm/lock.yaml"
reload_while :
accepted "web packages of another lock file"
built "in=$dev_checkout" "web packages of another lock file were built from the copy"
reload_while "git switch -q -"
refused_as_moved "a branch switched under a build in the checkout"

rm -f "$SWARM_STATE_ROOT/protocol-migration.pending" "$HOME/running-sessions" "$HOME/reload-build" "$HOME/reload-output"
unset SWARM_TEST_PENDING_BUNDLE

# Restore the failure fixture after proving a successful build can be deferred.
cat > "$dev_checkout/packaging/linux/build-development-release.sh" <<'EOF'
#!/bin/sh
exit 1
EOF
chmod +x "$dev_checkout/packaging/linux/build-development-release.sh"
printf 'state=requested\n' > "$SWARM_STATE_ROOT/development-reload.status"
printf 'request\n' > "$SWARM_STATE_ROOT/development-reload.request"
mkdir -p "$SWARM_STATE_ROOT/development-build/stale-one" "$SWARM_STATE_ROOT/development-build/stale-two"
printf 'stale\n' > "$SWARM_STATE_ROOT/development-build/stale-one/file"
if "$package" reload-development; then
  echo "failing development build unexpectedly succeeded" >&2
  exit 1
fi
grep -q '^state=failed$' "$SWARM_STATE_ROOT/development-reload.status"
[ ! -e "$SWARM_STATE_ROOT/development-reload.request" ]
[ -z "$(find "$SWARM_STATE_ROOT/development-build" -mindepth 1 -maxdepth 1 -print -quit)" ]
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "1.0.0" ]
: > "$HOME/systemctl.log"
"$package" disable-development
[ ! -e "$SWARM_CONFIG_ROOT/swarm-dev.env" ]
[ ! -e "$SWARM_STATE_ROOT/development-reload.status" ]
grep -q '^--user disable --now swarm-development-reload.path$' "$HOME/systemctl.log"
grep -q '^--user restart swarm-api.service$' "$HOME/systemctl.log"
if grep -q 'restart swarm-terminal-host.service' "$HOME/systemctl.log"; then
  echo "development disable touched the terminal host" >&2
  exit 1
fi
if command -v systemd-analyze >/dev/null 2>&1; then
  systemd-analyze --user verify \
    "$SWARM_SYSTEMD_USER_ROOT/swarm-terminal-host.service" \
    "$SWARM_SYSTEMD_USER_ROOT/swarm-api.service" \
    "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.service" \
    "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.path" \
    "$SWARM_SYSTEMD_USER_ROOT/swarm-host-reconcile.timer" \
    "$SWARM_SYSTEMD_USER_ROOT/swarm.target"
fi

# Compatible API/browser updates preserve an active sidecar and its sessions.
printf '1\n' > "$HOME/running-sessions"
# A session EXISTING is no longer what defers a reconcile — being mid-turn is.
# The reconcile assertions below are about refusing to stop live work, so the
# stub has to report live work rather than merely a session.
printf '1\n' > "$HOME/busy-sessions"
printf 'database-v1\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
mkdir -p "$SWARM_STATE_ROOT/backups"
old_backup=1
while [ "$old_backup" -le 11 ]; do
  old_path="$SWARM_STATE_ROOT/backups/pre-update-old-$old_backup.sqlite3"
  printf 'old-%s\n' "$old_backup" > "$old_path"
  touch -d "@$old_backup" "$old_path"
  old_backup=$((old_backup + 1))
done
: > "$HOME/systemctl.log"
: > "$HOME/swarmctl.log"
# Future-dated old files cannot evict the rollback for the operation in flight.
touch -d '2100-01-01' "$SWARM_STATE_ROOT/backups/pre-update-old-9.sqlite3" "$SWARM_STATE_ROOT/backups/pre-update-old-10.sqlite3" "$SWARM_STATE_ROOT/backups/pre-update-old-11.sqlite3"
printf 'manual recovery\n' > "$SWARM_STATE_ROOT/backups/operator-snapshot.sqlite3"
"$package" update "$test_root/bundle-2.0.0"
[ -x "$SWARM_BIN_ROOT/swarm-terminal-host" ]
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "2.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/previous/VERSION")" = "1.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ]
grep -q '^--user restart swarm-api.service$' "$HOME/systemctl.log"
if grep -Eq 'stop .*swarm\.target|stop .*swarm-terminal-host\.service|restart swarm-terminal-host\.service' "$HOME/systemctl.log"; then
  echo "compatible update touched the terminal host" >&2
  exit 1
fi
if grep -Eq '^drain$|^wait-ready$' "$HOME/swarmctl.log"; then
  echo "compatible update drained active workers" >&2
  exit 1
fi
[ -f "$SWARM_INSTALL_ROOT/assets/app-1.0.0.js" ]
[ -f "$SWARM_INSTALL_ROOT/assets/app-2.0.0.js" ]
# Includes the earlier prepared-but-not-activated development fixture (4.0.0).
[ "$(find "$SWARM_INSTALL_ROOT/releases" -mindepth 1 -maxdepth 1 -type d | wc -l)" -eq 3 ]
[ "$(cat "$SWARM_STATE_ROOT/backups/pre-update-2.0.0.sqlite3")" = "database-v1" ]
# THE ROLLBACK TARGET VERIFIES, NOT THE INCOMING RELEASE. This asserted 2.0.0
# until 2026-08-27, which pinned the defect rather than the requirement:
# verify-database migrates what it opens, so verifying with the new release
# rewrote the pre-update backup to the new schema and left the rollback holding
# a database its own binary refuses. See create_update_backup.
[ "$(tail -n 1 "$HOME/verify-release.log")" = "1.0.0" ]
[ "$(find "$SWARM_STATE_ROOT/backups" -maxdepth 1 -type f -name 'pre-update-*.sqlite3' | wc -l)" -eq 3 ]
[ "$(cat "$SWARM_STATE_ROOT/backups/operator-snapshot.sqlite3")" = "manual recovery" ]
[ ! -e "$SWARM_STATE_ROOT/backups/pre-update-old-1.sqlite3" ]

# A BACKUP THAT CANNOT BE VERIFIED SAYS WHAT TO DO NEXT.
#
# The operator named this one directly: "a pre-update database backup failed
# ... which named neither the cause nor a way forward". Naming the cause and
# stopping is only half an answer — a person standing in front of a refused
# install needs the next command, and this one is a plain cp they can read and
# decide about.
touch "$HOME/verify-fails"
backup_refusal=$("$package" update "$test_root/bundle-5.0.0" 2>&1 || true)
rm -f "$HOME/verify-fails"
case "$backup_refusal" in
  *"backup failed verification"*) :;;
  *) echo "the backup refusal does not name the cause: $backup_refusal" >&2; exit 1;;
esac
case "$backup_refusal" in
  *"cp $SWARM_STATE_ROOT/swarm.sqlite3"*) :;;
  *) echo "the backup refusal does not name a way forward: $backup_refusal" >&2; exit 1;;
esac
# It stopped BEFORE changing anything, and says so rather than leaving the
# reader to guess which half of an update they are standing in.
case "$backup_refusal" in
  *"stopped before changing anything"*) :;;
  *) echo "the backup refusal does not say whether anything changed" >&2; exit 1;;
esac
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" != "5.0.0" ] \
  || { echo "a refused backup still installed the release" >&2; exit 1; }

# API rollback is also sidecar-safe while a worker is active.
# A unit latched failed by an earlier crash loop is cleared before starting.
# Without this an update cannot install its way out: systemd answers every
# start with "start request repeated too quickly" and the updater reports a
# failure that has nothing to do with the release being installed.
: > "$HOME/systemctl.log"
touch "$HOME/unit-latched-failed"
"$package" rollback
grep -q '^--user reset-failed swarm-api.service$' "$HOME/systemctl.log"
rm -f "$HOME/unit-latched-failed"
# And a healthy unit is left alone rather than reset on every start.
: > "$HOME/systemctl.log"
"$package" update "$test_root/bundle-2.0.0"
if grep -q 'reset-failed' "$HOME/systemctl.log"; then
  echo "a healthy unit was reset anyway" >&2
  exit 1
fi
"$package" rollback
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "1.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ]
grep -q '^--user restart swarm-api.service$' "$HOME/systemctl.log"
if grep -q 'swarm-terminal-host.service' "$HOME/systemctl.log"; then
  echo "API rollback touched the terminal host" >&2
  exit 1
fi
"$package" update "$test_root/bundle-2.0.0"

# THE CREDENTIAL-BEARING COMMAND'S OUTPUT NEVER REACHES THE CAPTURED STREAM.
#
# e74affc turned a failing step's stderr into `detail`, a field rendered on a
# card. curl is called with --config naming a file holding the operator token,
# so every byte curl prints on a failure now travels somewhere it did not
# before. This asserts the CHANNEL is closed, not that curl behaves: the stub
# speaks a token back deliberately, which no real curl was observed doing.
printf 'swarm_tok_TESTONLY_%s\n' "aaaabbbbcccc" > "$HOME/curl-leaks"
leak_probe=$(cat "$HOME/curl-leaks")
: > "$HOME/systemctl.log"
update_noise=$("$package" update "$test_root/bundle-5.0.0" 2>&1 || true)
rm -f "$HOME/curl-leaks"
case "$update_noise" in
  *"$leak_probe"*)
    echo "the credential-bearing command's output reached the captured stream" >&2
    exit 1;;
esac
# AND THE OPERATOR IS NOT LEFT WITH LESS. curl's exit code is translated into
# curl's own vocabulary, so the failure still says what happened.
case "$update_noise" in
  *"a local file could not be read or written (curl exit 26)"*) :;;
  *) echo "the withheld curl failure did not say what happened: $update_noise" >&2; exit 1;;
esac
case "$update_noise" in
  *"output is withheld because this request carries the operator token"*) :;;
  *) echo "the withholding was not explained" >&2; exit 1;;
esac
# The update still completed, because a failed API backup falls back to a copy.
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "5.0.0" ] \
  || { echo "withholding curl's output broke the update" >&2; exit 1; }
"$package" update "$test_root/bundle-2.0.0"

# Host reconciliation drains atomically and refuses to stop an active worker.
if "$package" reconcile-host; then
  echo "active host reconciliation unexpectedly succeeded" >&2
  exit 1
fi
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ]
grep -q '^cancel-drain$' "$HOME/swarmctl.log"
# The timer path treats active work as a healthy deferred state and leaves new
# session admission open after its atomic drain/status check.
: > "$HOME/swarmctl.log"
"$package" reconcile-host-if-idle
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ]
grep -q '^drain$' "$HOME/swarmctl.log"
grep -q '^cancel-drain$' "$HOME/swarmctl.log"
# THE THREE-WAY PREDICATE, DEMONSTRATED IN ALL THREE DIRECTIONS.
#
# The old test was a session COUNT, which autostart keeps above zero forever —
# so the deferral could never end and requested maintenance never landed.

# Each case needs a REAL pending engine change to reach the predicate at all:
# once host-current agrees with current there is nothing to reconcile and the
# script returns long before the session check. A proceeding case consumes that
# divergence, so it is restored before each one.
diverged_host_link=$(readlink "$SWARM_INSTALL_ROOT/host-current")
restore_pending_engine_change() {
  ln -sfn "$diverged_host_link" "$SWARM_INSTALL_ROOT/host-current"
}

# 1. A MID-TURN WORKER DEFERS, AND THE REASON GIVEN IS THE ONE THAT HOLDS.
#    Waiting for it to finish would not help: the gate below refuses it at
#    rest too. Saying "mid-turn" here read as "wait", 518 times in a row.
restore_pending_engine_change
printf '3\n' > "$HOME/running-sessions"
printf '1\n' > "$HOME/busy-sessions"
printf '0\n' > "$HOME/unreadable-sessions"
: > "$HOME/swarmctl.log"
reconcile_out=$("$package" reconcile-host-if-idle 2>&1)
printf '%s' "$reconcile_out" | grep -q 'deferred; it cannot apply itself while workers are loaded (3 are).*worker engine card' \
  || { echo "a loaded worker did not defer the reconcile with the real reason: $reconcile_out" >&2; exit 1; }
! printf '%s' "$reconcile_out" | grep -q 'mid-turn' \
  || { echo "the timer blamed busy workers for a gate that holds them at rest too: $reconcile_out" >&2; exit 1; }

# 1b. The host counts busy and loaded sessions at different moments, so a busy
#     one can end in between. Either reading is a loaded worker, and the timer
#     defers rather than failing.
restore_pending_engine_change
printf '0\n' > "$HOME/running-sessions"
printf '1\n' > "$HOME/busy-sessions"
race_out=$("$package" reconcile-host-if-idle 2>&1) \
  || { echo "a busy session that ended mid-status failed the timer: $race_out" >&2; exit 1; }
printf '%s' "$race_out" | grep -q 'deferred; it cannot apply itself while workers are loaded (1 are)' \
  || { echo "the race was not deferred with the real reason: $race_out" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ] \
  || { echo "the race swapped the engine" >&2; exit 1; }
printf '3\n' > "$HOME/running-sessions"
grep -q '^cancel-drain$' "$HOME/swarmctl.log" \
  || { echo "a deferred reconcile left the host drained" >&2; exit 1; }

# 1c. AN ENGINE THAT CAN STOP WORKERS ITSELF IS NOT HELD BY THE REASON ABOVE.
#     The API applies the update once every worker rests (ADR 0156), so "the
#     running engine cannot yet stop them" is false there, and sending the
#     operator to the card is the step their ruling says should not be needed.
#     What the API says about the switch decides the text. The test bundles
#     speak protocol 5, so the first protocol that admits maintenance is moved
#     to 5 here; a Rust test holds the real one to the engine's own.
printf '3\n' > "$HOME/running-sessions"
printf '1\n' > "$HOME/busy-sessions"
printf '0\n' > "$HOME/unreadable-sessions"

restore_pending_engine_change
printf 'true\n' > "$HOME/auto-update"
: > "$HOME/swarmctl.log"
waits_out=$(SWARM_MAINTENANCE_ADMISSION_PROTOCOL=5 "$package" reconcile-host-if-idle 2>&1) \
  || { echo "an engine waiting for rest failed the timer: $waits_out" >&2; exit 1; }
printf '%s' "$waits_out" | grep -q 'deferred; it waits for every worker to rest (1 busy now); Swarm then applies it by itself' \
  || { echo "an engine the API updates by itself was not said to wait for rest: $waits_out" >&2; exit 1; }
! printf '%s' "$waits_out" | grep -q -e 'cannot yet stop them' -e 'Apply it from the worker engine card' \
  || { echo "the timer gave the old reason, or the card, for an engine that updates by itself: $waits_out" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ] \
  || { echo "the timer swapped an engine with a loaded worker" >&2; exit 1; }
grep -q '^cancel-drain$' "$HOME/swarmctl.log" \
  || { echo "a deferred reconcile left the host drained" >&2; exit 1; }

restore_pending_engine_change
printf 'false\n' > "$HOME/auto-update"
off_out=$(SWARM_MAINTENANCE_ADMISSION_PROTOCOL=5 "$package" reconcile-host-if-idle 2>&1) \
  || { echo "a switched-off update failed the timer: $off_out" >&2; exit 1; }
printf '%s' "$off_out" | grep -q 'deferred; automatic engine updates are off (Settings, Maintenance)\. Apply it from the worker engine card' \
  || { echo "a switched-off update did not name the switch and the card: $off_out" >&2; exit 1; }
! printf '%s' "$off_out" | grep -q 'cannot yet stop them' \
  || { echo "the timer blamed the engine for a switch the operator turned off: $off_out" >&2; exit 1; }

restore_pending_engine_change
rm -f "$HOME/auto-update"
unknown_out=$(SWARM_MAINTENANCE_ADMISSION_PROTOCOL=5 "$package" reconcile-host-if-idle 2>&1) \
  || { echo "an API that did not answer failed the timer: $unknown_out" >&2; exit 1; }
printf '%s' "$unknown_out" | grep -q 'deferred; it could not tell whether automatic engine updates are on' \
  || { echo "an unanswered switch was presented as known: $unknown_out" >&2; exit 1; }
printf '%s' "$unknown_out" | grep -q 'If they are off, apply it from the worker engine card' \
  || { echo "an unanswered switch left the operator no route: $unknown_out" >&2; exit 1; }
# The question carries the operator token, so nothing of it may stay behind.
! ls "$SWARM_STATE_ROOT"/.auto-update-auth-* >/dev/null 2>&1 \
  || { echo "the switch query left its credential file behind" >&2; exit 1; }

# 2. RESTING IS NOT ATOMIC ADMISSION. Loaded legacy sessions must survive.
restore_pending_engine_change
printf '3\n' > "$HOME/running-sessions"
printf '0\n' > "$HOME/busy-sessions"
printf '0\n' > "$HOME/unreadable-sessions"
: > "$HOME/return-record.log"
: > "$HOME/systemctl.log"
: > "$HOME/swarmctl.log"
quiet_out=$("$package" reconcile-host-if-idle 2>&1)
[ ! -s "$HOME/return-record.log" ]
! grep -q 'restart swarm-terminal-host.service' "$HOME/systemctl.log"
# The explicit compatibility reason must distinguish refusal from success.
printf '%s' "$quiet_out" | grep -q 'deferred; it cannot apply itself while workers are loaded.*ADR 0085' \
  || { echo "screen census was treated as maintenance admission: $quiet_out" >&2; exit 1; }

# Required mode also cannot replace loaded sessions based on a census.
restore_pending_engine_change
: > "$HOME/swarmctl.log"
if "$package" reconcile-host; then
  echo "required mode replaced loaded sessions without atomic admission" >&2; exit 1
fi
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ]
grep -q '^cancel-drain$' "$HOME/swarmctl.log"

# A request file alone is not proof that the manual API stops succeeded.
printf 'requested_at=%s\ntarget_version=2.0.0\n' "$(date +%s)" > "$SWARM_STATE_ROOT/worker-engine-maintenance.request"
if "$package" reconcile-host-requested; then
  echo "request flag authorized replacement while sessions remained" >&2; exit 1
fi
! grep -q 'restart swarm-terminal-host.service' "$HOME/systemctl.log"
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ]
rm -f "$SWARM_STATE_ROOT/worker-engine-maintenance.request"

# With no sessions to interrupt, automatic replacement still succeeds.
printf '0\n' > "$HOME/running-sessions"
"$package" reconcile-host-if-idle
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "2.0.0" ]
printf '3\n' > "$HOME/running-sessions"

# 3a. A PROVIDER THIS BUILD CANNOT READ: DEFER, and name it. Not proceed —
#     the worker engine card is the deliberate route, and it exists.
restore_pending_engine_change
printf '0\n' > "$HOME/busy-sessions"
printf '2\n' > "$HOME/unreadable-sessions"
unreadable_out=$("$package" reconcile-host-if-idle 2>&1)
printf '%s' "$unreadable_out" | grep -q 'deferred; it cannot apply itself while workers are loaded' \
  || { echo "an unreadable provider did not defer: $unreadable_out" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ] \
  || { echo "an unreadable provider swapped the engine anyway" >&2; exit 1; }
# By hand it still names the provider, since that is what a person can act on.
unreadable_required=$("$package" reconcile-host 2>&1) \
  && { echo "required mode swapped over an unreadable provider" >&2; exit 1; }
printf '%s' "$unreadable_required" | grep -q 'deferred.*cannot read' \
  || { echo "an unreadable provider was not named: $unreadable_required" >&2; exit 1; }
restore_pending_engine_change

# 3b. A HOST TOO OLD TO ANSWER omits the keys entirely. THIS IS THE CASE THAT
#     COST 12 LIVE SESSIONS: on the first release that adds the field, the
#     running host is ALWAYS the old one, so this fires with certainty.
#     With workers loaded the gate already holds it, so this is the empty host.
restore_pending_engine_change
: > "$HOME/host-cannot-report-busy"
printf '0\n' > "$HOME/running-sessions"
skew_out=$("$package" reconcile-host-if-idle 2>&1)
printf '%s' "$skew_out" | grep -q 'deferred.*cannot report which sessions are busy' \
  || { echo "an unanswerable host was treated as idle: $skew_out" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "1.0.0" ] \
  || { echo "an unanswerable host had its engine swapped underneath it" >&2; exit 1; }
printf '3\n' > "$HOME/running-sessions"

# 3c. AND THE OPERATOR'S DELIBERATE ROUTE STILL WORKS while it cannot check —
#     otherwise deferring would strand the upgrade instead of scheduling it.
"$package" reconcile-host >/dev/null 2>&1 \
  && { echo "required-mode reconcile should refuse while unverifiable" >&2; exit 1; }
rm -f "$HOME/host-cannot-report-busy"
printf '0\n' > "$HOME/unreadable-sessions"
# Each of the proceeding cases above CONSUMED the pending engine change, so put
# it back: what follows is the requested-maintenance test and it needs one.
restore_pending_engine_change

# THE CARD MUST BE A ROUTE OUT WHEN THE HOST CANNOT REPORT BUSY SESSIONS.
#
# Nothing covered this pair, and that is why it shipped. The suite asserted
# required-mode refusal (above) and requested-mode success with a host that CAN
# report (below), and the operator's real case was the cell in between: a host
# too old to answer plus the card asking. The timer deferred and the card died,
# so the engine could not update by any route.
#
# It is the FIRST upgrade to a build that reports busy sessions, because the
# host running at that moment is by definition the older one. Measured on the
# operator's WSL Hive 2026-09-02: app and API on 1.2.0, engine stuck on 1.1.1.
restore_pending_engine_change
: > "$HOME/host-cannot-report-busy"
printf 'requested_at=%s\ntarget_version=2.0.0\n' "$(date +%s)" > "$SWARM_STATE_ROOT/worker-engine-maintenance.request"
printf '0\n' > "$HOME/running-sessions"
"$package" reconcile-host-requested 2>"$HOME/requested-unverifiable.log" \
  || { echo "the card must proceed when the host cannot report busy sessions" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "2.0.0" ] \
  || { echo "the engine did not actually swap on the card's request" >&2; exit 1; }
grep -q "cannot report which sessions are busy" "$HOME/requested-unverifiable.log" \
  || { echo "proceeding silently is the failure the operator ruled against" >&2; exit 1; }
rm -f "$HOME/host-cannot-report-busy"

restore_pending_engine_change
printf 'requested_at=%s\ntarget_version=2.0.0\n' "$(date +%s)" > "$SWARM_STATE_ROOT/worker-engine-maintenance.request"
printf '0\n' > "$HOME/running-sessions"
: > "$HOME/systemctl.log"
"$package" reconcile-host-requested
[ ! -e "$SWARM_STATE_ROOT/worker-engine-maintenance.request" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "2.0.0" ]
[ -x "$SWARM_BIN_ROOT/swarm-terminal-host" ]
grep -q '^--user restart swarm-terminal-host.service$' "$HOME/systemctl.log"

# A failed API health check restores only the previous API/browser pointer.
printf 'database-v2\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
# Failure while installing units must already have rollback armed.
: > "$HOME/package-activation-fails"
: > "$HOME/systemctl.log"
if rollback_report=$("$package" update "$test_root/bundle-3.0.0" 2>&1); then
  echo "failed unit activation unexpectedly succeeded" >&2; exit 1
fi
case "$rollback_report" in *"recovery completed; API health verified"*) :;; *) echo "$rollback_report" >&2; exit 1;; esac
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "2.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "2.0.0" ]
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "database-v2" ]
if grep -q 'swarm-terminal-host.service' "$HOME/systemctl.log"; then
  echo "failed API activation recovery touched the worker engine" >&2; exit 1
fi
rm "$HOME/package-activation-fails"
: > "$HOME/check-lifecycle-owner"
if "$package" update "$test_root/bundle-3.0.0"; then
  echo "unhealthy update unexpectedly succeeded" >&2
  exit 1
fi
rm "$HOME/check-lifecycle-owner"
[ ! -f "$HOME/lifecycle-owner-missing" ]
[ "$(wc -l < "$HOME/lifecycle-owner-observed")" -ge 2 ]
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "2.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "2.0.0" ]
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "database-v2" ]
[ "$(cat "$SWARM_STATE_ROOT/backups/pre-update-3.0.0.sqlite3")" = "database-v2" ]
[ "$(tail -n 2 "$HOME/curl.log" | tr '\n' ' ')" = "3.0.0 2.0.0 " ]

# --- A PROTOCOL CHANGE INSTALLS IN ONE HOP, FROM THE ENTRY POINT A HIVE USES --
#
# THE REASON THIS IS `update` AND NOT `migrate-protocol`: a Hive installs a
# release by handing control to the NEW bundle, and every version in the field
# ultimately runs `"$requested/swarm-package" update "$requested"` --
# v0.8.19 hardcodes exactly that and never selects migrate-protocol. So `update`
# is the only door a release can arrive through on the Hives that already exist.
# While it refused here, a protocol-bumping release was uninstallable in the
# field and the only alternative was a two-stage rollout: ship one release to
# teach every Hive, wait for everyone to take it, then ship the real one. The
# operator: "I have to count on a bunch of people to run an update, report back,
# and then I release another update and they update ... there has to be a better
# way."
: > "$HOME/systemctl.log"
"$package" update "$test_root/bundle-4.0.0" \
  || { echo "a protocol-bumping release could not be installed by update" >&2; exit 1; }

# THE INVARIANT THE OLD REFUSAL WAS PROTECTING, asserted directly rather than
# via the refusal it happened to use. A host and an API speaking different
# protocols is the failure; the guard is not weakened by moving them TOGETHER.
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "4.0.0" ] \
  || { echo "the API was not moved by the protocol update" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "4.0.0" ] \
  || { echo "the host was left behind the API — the divergence the guard exists to prevent" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/PROTOCOL")" = "$(cat "$SWARM_INSTALL_ROOT/host-current/PROTOCOL")" ] \
  || { echo "the API and host protocols disagree after an update" >&2; exit 1; }
# The engine really was swapped, not just relinked.
grep -q '^--user enable --now swarm.target$' "$HOME/systemctl.log" \
  || { echo "the protocol update did not restart the stack" >&2; exit 1; }
# And rollback is still possible.
[ "$(cat "$SWARM_INSTALL_ROOT/previous/VERSION")" = "2.0.0" ] \
  || { echo "the protocol update did not retain a rollback target" >&2; exit 1; }

# IT SAYS WHAT IT COSTS. `update` otherwise promises workers keep running, and
# a protocol change cannot keep that promise. Announcing it is the difference
# between a surprise and a warned restart.
protocol_notice=$("$package" update "$test_root/bundle-7.0.0" 2>&1)
case "$protocol_notice" in
  *"changes the terminal-host protocol from 6 to 7"*) :;;
  *) echo "the protocol update did not name both protocols: $protocol_notice" >&2; exit 1;;
esac
case "$protocol_notice" in
  *"every worker session ends"*) :;;
  *) echo "the protocol update did not say it ends worker sessions" >&2; exit 1;;
esac
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "7.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "7.0.0" ]

# --- AND A BOTCHED ONE ROLLS BOTH BACK -------------------------------------
#
# "we have botched updates MANY times ... this needs to be certain." The risk
# of doing the migration inside `update` is a half-applied stack, so the
# unhealthy case is asserted on BOTH links, not just the API.
printf 'database-v7
' > "$SWARM_STATE_ROOT/swarm.sqlite3"
if "$package" update "$test_root/bundle-8.0.0"; then
  echo "an unhealthy protocol update unexpectedly succeeded" >&2
  exit 1
fi
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "7.0.0" ] \
  || { echo "a failed protocol update left the API moved" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "7.0.0" ] \
  || { echo "a failed protocol update left the host moved" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/PROTOCOL")" = "$(cat "$SWARM_INSTALL_ROOT/host-current/PROTOCOL")" ] \
  || { echo "a failed protocol update left the stack half-applied" >&2; exit 1; }
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "database-v7" ] \
  || { echo "a failed protocol update did not restore the database" >&2; exit 1; }

# THE MIGRATION PREDICATE, ALL FOUR DIRECTIONS.
#
# This is the OPPOSITE arm to the reconcile on "unreadable": a protocol
# migration ends every session and the card's force path is a human route out,
# so deferring strands nothing while proceeding would guess. The reconcile has
# no such route, which is why it proceeds instead.

# bundle-4.0.0 (protocol 6) AGAINST AN INSTALLED PROTOCOL 7, deliberately.
# This used to migrate toward bundle-6.0.0, which is ALSO protocol 7 — so the
# refusal it asserted came from "protocol is unchanged" and the active-worker
# check was never reached. The assertion passed for the wrong reason. Every
# case below therefore also asserts WHY it refused.
migration_bundle="$test_root/bundle-4.0.0"

# Preparation never drains, stops, activates or automatically applies, even
# when the host has no loaded sessions. Exact retry preserves the same package.
prepared_current=$(readlink "$SWARM_INSTALL_ROOT/current")
prepared_host=$(readlink "$SWARM_INSTALL_ROOT/host-current")
prepared_services=$(wc -l < "$HOME/systemctl.log")
prepared_commands=$(wc -l < "$HOME/swarmctl.log")
printf '0\n' > "$HOME/running-sessions"
"$package" prepare-protocol "$migration_bundle"
"$package" prepare-protocol "$migration_bundle"
"$package" complete-protocol-migration-if-idle
printf 'requested_at=1\ntarget_version=older-build\n' > "$SWARM_STATE_ROOT/worker-engine-maintenance.request"
"$package" reconcile-host-requested
[ ! -e "$SWARM_STATE_ROOT/worker-engine-maintenance.request" ]
[ "$(readlink "$SWARM_INSTALL_ROOT/current")" = "$prepared_current" ]
[ "$(readlink "$SWARM_INSTALL_ROOT/host-current")" = "$prepared_host" ]
[ "$(wc -l < "$HOME/systemctl.log")" -eq "$prepared_services" ]
[ "$(wc -l < "$HOME/swarmctl.log")" -eq "$prepared_commands" ]
[ -f "$SWARM_STATE_ROOT/protocol-migration.manual" ]
[ -f "$SWARM_STATE_ROOT/protocol-migration.pending" ]
if "$package" prepare-protocol "$test_root/bundle-8.0.0"; then
  echo "a different preparation replaced the pending migration" >&2; exit 1
fi
[ "$(cat "$SWARM_STATE_ROOT/protocol-migration.pending")" = "$(cat "$SWARM_STATE_ROOT/protocol-migration.manual")" ]
# A previously completed host migration settles both markers, not a dangling
# manual hold that would make subsequent maintenance appear corrupt.
ln -sfn "$(cat "$SWARM_STATE_ROOT/protocol-migration.pending")" "$SWARM_INSTALL_ROOT/host-current"
"$package" complete-protocol-migration
[ ! -e "$SWARM_STATE_ROOT/protocol-migration.pending" ]
[ ! -e "$SWARM_STATE_ROOT/protocol-migration.manual" ]
[ "$(wc -l < "$HOME/systemctl.log")" -eq "$prepared_services" ]
[ "$(wc -l < "$HOME/swarmctl.log")" -eq "$prepared_commands" ]
ln -sfn "$prepared_host" "$SWARM_INSTALL_ROOT/host-current"

# Explicit migrate-protocol refuses a MID-TURN worker, and says so.
printf '1\n' > "$HOME/running-sessions"
printf '1\n' > "$HOME/busy-sessions"
printf '0\n' > "$HOME/unreadable-sessions"
migrate_busy=$("$package" migrate-protocol "$migration_bundle" 2>&1 || true)
printf '%s' "$migrate_busy" | grep -q 'mid-turn' \
  || { echo "a mid-turn worker did not defer the migration: $migrate_busy" >&2; exit 1; }

# A PROVIDER THIS BUILD CANNOT READ DEFERS HERE — the OPPOSITE arm to the
# reconcile, because the card's force path is a human route out.
printf '3\n' > "$HOME/running-sessions"
printf '0\n' > "$HOME/busy-sessions"
printf '2\n' > "$HOME/unreadable-sessions"
migrate_unreadable=$("$package" migrate-protocol "$migration_bundle" 2>&1 || true)
printf '%s' "$migrate_unreadable" | grep -q 'cannot read' \
  || { echo "an unreadable provider did not defer the migration: $migrate_unreadable" >&2; exit 1; }

# A HOST THAT CANNOT ANSWER defers too. Absent is not zero.
: > "$HOME/host-cannot-report-busy"
migrate_skew=$("$package" migrate-protocol "$migration_bundle" 2>&1 || true)
printf '%s' "$migrate_skew" | grep -q 'cannot report which sessions are busy' \
  || { echo "an unanswerable host did not defer the migration: $migrate_skew" >&2; exit 1; }
rm -f "$HOME/host-cannot-report-busy"

# Resting legacy sessions defer the EXPLICIT migration command.
printf '3\n' > "$HOME/running-sessions"
printf '0\n' > "$HOME/busy-sessions"
printf '0\n' > "$HOME/unreadable-sessions"
if "$package" migrate-protocol "$migration_bundle"; then
  echo "resting census authorized protocol migration" >&2; exit 1
fi

# ⚠️ BUT `update` PERFORMS IT, SESSIONS OR NOT, AND THIS ASSERTION USED TO SAY
# THE OPPOSITE. It required update to defer and leave protocol-migration.pending.
#
# That is the behaviour test-field-upgrade.sh proves strands every Hive in the
# field: `update` is the ONLY entry point a release arrives through — every
# vintage's apply_release ends in `"$requested/swarm-package" update` — so a
# deferring update means the API is never upgraded at all. Measured against the
# real v1.5.0 script: "the API was not upgraded by the field install".
#
# THE DEFERRAL CANNOT COMPLETE IN PRODUCTION, WHICH IS WHY THIS TEST PASSED AND
# THE FIELD STILL BROKE. Here running-sessions is a file the harness sets to 0.
# On a real Hive supervise_workers revives an autostart worker within seconds,
# so the count never reaches 0 — measured at 34 workers, every pass reporting
# "1 sessions are active" after the operator had killed everything. This test
# was asserting a recovery that only its own fixture could reach.
#
# The interruption is announced rather than deferred: update prints that the API
# and engine swap together and that worker sessions end, then does it.
: > "$HOME/systemctl.log"
update_out=$("$package" update "$migration_bundle" 2>&1) && update_rc=0 || update_rc=$?
[ "$update_rc" = "0" ] \
  || { echo "update exited $update_rc on a protocol change: $update_out" >&2; exit 1; }
printf '%s' "$update_out" | grep -q 'changes the terminal-host protocol from' \
  || { echo "update did not announce the protocol change: $update_out" >&2; exit 1; }
[ ! -f "$SWARM_STATE_ROOT/protocol-migration.pending" ] \
  || { echo "update deferred a protocol change instead of performing it" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "4.0.0" ] \
  || { echo "update announced the migration without moving the host" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "4.0.0" ] \
  || { echo "update moved the host but not the API — they must swap together" >&2; exit 1; }

# And the control-room route reaches the same place, because it ends in update.
mkdir -p "$SWARM_STATE_ROOT/downloads"
cp -R "$migration_bundle" "$SWARM_STATE_ROOT/downloads/4.0.0"
printf '%s\n' "$SWARM_STATE_ROOT/downloads/4.0.0" > "$SWARM_STATE_ROOT/release-apply.request"
"$package" apply-release
grep -q '^version=4.0.0$' "$SWARM_STATE_ROOT/release-apply.status"
grep -q '^state=deferred$' "$SWARM_STATE_ROOT/release-apply.status" \
  && { echo "apply-release deferred a protocol change instead of installing it" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "4.0.0" ] \
  || { echo "the migration reported success without moving the host" >&2; exit 1; }

# Put the stack back where the next assertions expect it: they are about a
# 7 -> 8 update and need protocol 7 installed. bundle-4.0.0 is protocol 6, so
# this is the same 6 -> 7 hop the harness already exercises above.
"$package" update "$test_root/bundle-7.0.0" >/dev/null 2>&1 \
  || { echo "could not restore protocol 7 after the migration cases" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "7.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "7.0.0" ]

# ADR 0169: AN AUTOMATIC INSTALL OF A RELEASE THAT SWAPS THE ENGINE PREPARES IT.
# The request's second line asks for a preparation. With workers loaded, the
# release is installed and left pending without the operator's manual hold,
# and marked automatic so the API's idle update may take it over once every
# worker rests. Nothing is activated, stopped or restarted at this step.
printf '3\n' > "$HOME/running-sessions"
printf '0\n' > "$HOME/busy-sessions"
printf '0\n' > "$HOME/unreadable-sessions"
rm -rf "$SWARM_STATE_ROOT/downloads/4.0.0"
cp -R "$migration_bundle" "$SWARM_STATE_ROOT/downloads/4.0.0"
printf '%s\nmode=prepare-migration\n' "$SWARM_STATE_ROOT/downloads/4.0.0" \
  > "$SWARM_STATE_ROOT/release-apply.request"
: > "$HOME/systemctl.log"
"$package" apply-release 2>"$HOME/prepare-automatic.log" \
  || { echo "an automatic preparation failed: $(cat "$HOME/prepare-automatic.log")" >&2; exit 1; }
grep -q '^version=4.0.0$' "$SWARM_STATE_ROOT/release-apply.status"
grep -q '^state=deferred$' "$SWARM_STATE_ROOT/release-apply.status" \
  || { echo "an automatic preparation was not reported as waiting: $(cat "$SWARM_STATE_ROOT/release-apply.status")" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "7.0.0" ] \
  || { echo "an automatic preparation moved the API" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "7.0.0" ] \
  || { echo "an automatic preparation moved the engine under loaded workers" >&2; exit 1; }
! grep -Eq '(^| )(stop|restart)( |$)' "$HOME/systemctl.log" \
  || { echo "an automatic preparation stopped or restarted a service: $(cat "$HOME/systemctl.log")" >&2; exit 1; }
[ -f "$SWARM_STATE_ROOT/protocol-migration.pending" ]
[ ! -e "$SWARM_STATE_ROOT/protocol-migration.manual" ] \
  || { echo "an automatic preparation wrote the operator's manual hold" >&2; exit 1; }
[ "$(cat "$SWARM_STATE_ROOT/protocol-migration.automatic" 2>/dev/null)" = "$(cat "$SWARM_STATE_ROOT/protocol-migration.pending")" ] \
  || { echo "an automatic preparation was not marked as the automatic install's" >&2; exit 1; }

# The timer still waits while workers are loaded, and says the API applies it.
printf 'true\n' > "$HOME/auto-update"
printf '1\n' > "$HOME/busy-sessions"
automatic_waits=$(SWARM_MAINTENANCE_ADMISSION_PROTOCOL=5 "$package" complete-protocol-migration-if-idle 2>&1) \
  || { echo "a prepared automatic migration failed the timer: $automatic_waits" >&2; exit 1; }
printf '%s' "$automatic_waits" | grep -q 'remains deferred; it waits for every worker to rest (1 busy now); Swarm then applies it by itself' \
  || { echo "a prepared automatic migration was not said to wait for rest: $automatic_waits" >&2; exit 1; }
! printf '%s' "$automatic_waits" | grep -q -e 'cannot yet stop them' -e 'Apply it from the worker engine card' \
  || { echo "the timer sent the operator to the card for a migration that applies itself: $automatic_waits" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "7.0.0" ]
printf '0\n' > "$HOME/busy-sessions"
rm -f "$HOME/auto-update"

# A request naming any other release is consumed without activating anything.
printf 'requested_at=%s\ntarget_version=older-build\n' "$(date +%s)" \
  > "$SWARM_STATE_ROOT/worker-engine-maintenance.request"
"$package" reconcile-host-requested >"$HOME/automatic-mismatch.log" 2>&1 \
  || { echo "a mismatched request failed instead of being consumed: $(cat "$HOME/automatic-mismatch.log")" >&2; exit 1; }
[ ! -e "$SWARM_STATE_ROOT/worker-engine-maintenance.request" ]
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "7.0.0" ] \
  || { echo "a request for another release activated the automatic migration" >&2; exit 1; }
[ -f "$SWARM_STATE_ROOT/protocol-migration.automatic" ]

# The API's request for the prepared release, made once its admission stopped
# every worker, completes it: API and engine swap together, and every marker
# goes with the migration.
printf '0\n' > "$HOME/running-sessions"
printf 'requested_at=%s\ntarget_version=4.0.0\n' "$(date +%s)" \
  > "$SWARM_STATE_ROOT/worker-engine-maintenance.request"
"$package" reconcile-host-requested >"$HOME/automatic-complete.log" 2>&1 \
  || { echo "the requested automatic migration failed: $(cat "$HOME/automatic-complete.log")" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "4.0.0" ] \
  || { echo "the requested automatic migration did not move the API" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "4.0.0" ] \
  || { echo "the requested automatic migration did not move the engine" >&2; exit 1; }
for marker in pending manual automatic; do
  [ ! -e "$SWARM_STATE_ROOT/protocol-migration.$marker" ] \
    || { echo "protocol-migration.$marker outlived the migration it described" >&2; exit 1; }
done

# Back to protocol 7 for the assertions that follow.
"$package" update "$test_root/bundle-7.0.0" >/dev/null 2>&1 \
  || { echo "could not restore protocol 7 after the automatic migration" >&2; exit 1; }
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "7.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "7.0.0" ]
printf '0
' > "$HOME/running-sessions"
: > "$HOME/systemctl.log"
"$package" update "$test_root/bundle-4.0.0"
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "4.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "4.0.0" ]

[ "$(cat "$SWARM_INSTALL_ROOT/previous/VERSION")" = "7.0.0" ]
grep -qE '^--user stop .*swarm-terminal-host\.service' "$HOME/systemctl.log" \
  || { echo "the migration did not stop the terminal host by name" >&2; exit 1; }
grep -qE '^--user stop .*swarm\.target' "$HOME/systemctl.log" \
  || { echo "the migration did not stop the target" >&2; exit 1; }
grep -q '^--user enable --now swarm.target$' "$HOME/systemctl.log"

# A failed protocol migration restores both independently pinned pointers.
printf 'database-v4\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
if "$package" migrate-protocol "$test_root/bundle-6.0.0"; then
  echo "unhealthy protocol migration unexpectedly succeeded" >&2
  exit 1
fi
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "4.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "4.0.0" ]
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "database-v4" ]
[ "$(cat "$SWARM_STATE_ROOT/backups/pre-update-6.0.0.sqlite3")" = "database-v4" ]

# Failed rollback is not healthy recovery. These are fictional files and units;
# no provider, real database or systemd service is contacted by this fixture.
: > "$HOME/package-rollback-backup-missing"
if rollback_report=$("$package" migrate-protocol "$test_root/bundle-6.0.0" 2>&1); then
  echo "migration with missing rollback backup unexpectedly succeeded" >&2; exit 1
fi
case "$rollback_report" in *"PACKAGE ROLLBACK INCOMPLETE"*) :;; *) echo "$rollback_report" >&2; exit 1;; esac
case "$rollback_report" in *"recovery completed; API health verified"*) echo "missing backup claimed healthy recovery" >&2; exit 1;; esac
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "database-v6" ]
[ ! -f "$HOME/unit-state/swarm-api.service" ]
[ ! -f "$HOME/unit-state/swarm-terminal-host.service" ]
[ ! -f "$SWARM_STATE_ROOT/.package-rollback.sqlite3" ]
rm "$HOME/package-rollback-backup-missing"
# Restore only the fixture's invented starting state for the next failure case.
printf 'database-v4\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
"$SWARM_SYSTEMCTL_BIN" --user start swarm-api.service swarm-terminal-host.service
: > "$HOME/package-rollback-stop-refused"
if rollback_report=$("$package" migrate-protocol "$test_root/bundle-6.0.0" 2>&1); then
  echo "migration with refused rollback stop unexpectedly succeeded" >&2; exit 1
fi
case "$rollback_report" in *"PACKAGE ROLLBACK INCOMPLETE"*) :;; *) echo "$rollback_report" >&2; exit 1;; esac
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "database-v6" ]
[ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "6.0.0" ]
[ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "6.0.0" ]
[ "$(cat "$SWARM_STATE_ROOT/backups/pre-update-6.0.0.sqlite3")" = "database-v4" ]
rm "$HOME/package-rollback-stop-refused" "$HOME/restore-stop-refused"
ln -sfn "$SWARM_INSTALL_ROOT/releases/4.0.0" "$SWARM_INSTALL_ROOT/current"
ln -sfn "$SWARM_INSTALL_ROOT/releases/4.0.0" "$SWARM_INSTALL_ROOT/host-current"
printf 'database-v4\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"

# Database restore verifies input, creates a rollback snapshot, restarts only
# the API, and preserves the terminal host and repository root.
# Daily snapshots are bounded, verified, idempotent and never stop services.
flock "$SWARM_STATE_ROOT/.daily-backup.lock" "$package" backup-daily
[ ! -f "$SWARM_STATE_ROOT/backups/daily-$(date -u +%Y%m%d).sqlite3" ]
for day in 01 02 03 04 05 06 07 08 09; do
  printf 'historical\n' > "$SWARM_STATE_ROOT/backups/daily-200001$day.sqlite3"
done
printf 'manual\n' > "$SWARM_STATE_ROOT/backups/daily-personal.sqlite3"
: > "$HOME/verify-fails"
if "$package" backup-daily; then echo "unverified daily backup accepted" >&2; exit 1; fi
grep -q '^state=failed$' "$SWARM_STATE_ROOT/daily-backup.status"
grep -q '^step=daily-backup$' "$SWARM_STATE_ROOT/daily-backup.status"
[ "$(find "$SWARM_STATE_ROOT/backups" -name 'daily-2000*.sqlite3' | wc -l)" -eq 9 ]
rm "$HOME/verify-fails"
# A download refused every time fails after its three tries.
printf '3\n' > "$HOME/download-refusals"
if "$package" backup-daily; then echo "refused daily download accepted" >&2; exit 1; fi
[ "$(cat "$HOME/download-refusals")" = 0 ]
grep -q '^state=failed$' "$SWARM_STATE_ROOT/daily-backup.status"
[ ! -f "$SWARM_STATE_ROOT/backups/daily-$(date -u +%Y%m%d).sqlite3" ]
# A download refused twice is tried again and saves the night's snapshot.
printf '2\n' > "$HOME/download-refusals"
: > "$HOME/systemctl.log"
printf 'daily source\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
"$package" backup-daily
[ "$(cat "$HOME/download-refusals")" = 0 ]
rm "$HOME/download-refusals"
daily_path="$SWARM_STATE_ROOT/backups/daily-$(date -u +%Y%m%d).sqlite3"
[ "$(cat "$daily_path")" = 'daily source' ]
grep -q '^state=ready$' "$SWARM_STATE_ROOT/daily-backup.status"
if grep -q '^detail=' "$SWARM_STATE_ROOT/daily-backup.status"; then echo "successful backup retained failure detail" >&2; exit 1; fi
[ "$(find "$SWARM_STATE_ROOT/backups" -name 'daily-[0-9]*.sqlite3' | wc -l)" -eq 7 ]
[ "$(cat "$SWARM_STATE_ROOT/backups/daily-personal.sqlite3")" = manual ]
printf 'later source\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
"$package" backup-daily
[ "$(cat "$daily_path")" = 'daily source' ]
[ ! -s "$HOME/systemctl.log" ]
[ -f "$SWARM_SYSTEMD_USER_ROOT/swarm-database-backup.timer" ]
printf 'old-database\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
printf 'restored-database\n' > "$HOME/hive-backup.sqlite3"
# A refused rollback snapshot must not activate EXIT rollback or stop the API.
: > "$HOME/restore-rollback-invalid"
: > "$HOME/systemctl.log"
if "$package" restore "$HOME/hive-backup.sqlite3"; then
  echo "restore accepted an invalid rollback snapshot" >&2; exit 1
fi
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "old-database" ]
[ ! -s "$HOME/systemctl.log" ]
rm "$HOME/restore-rollback-invalid"
: > "$HOME/restore-download-partial"
if "$package" restore "$HOME/hive-backup.sqlite3"; then
  echo "restore accepted a partial rollback download" >&2; exit 1
fi
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "old-database" ]
[ ! -s "$HOME/systemctl.log" ]
rm "$HOME/restore-download-partial"
# Model a verifier that migrates an older database, as the real CLI does.
: > "$HOME/restore-migration"
: > "$HOME/systemctl.log"
"$package" restore "$HOME/hive-backup.sqlite3"
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "migrated-restore" ]
[ "$(cat "$HOME/hive-backup.sqlite3")" = "restored-database" ]
saved_restore=$(find "$SWARM_STATE_ROOT/backups" -maxdepth 1 -name 'pre-restore-*.sqlite3' -type f)
[ "$(cat "$saved_restore")" = "old-database" ]
rm "$HOME/restore-migration"
# Retention applies only to owned pre-restore files; manually saved files stay.
printf 'manual\n' > "$SWARM_STATE_ROOT/backups/manual.sqlite3"
for age in 1 2 3 4; do
  printf 'older\n' > "$SWARM_STATE_ROOT/backups/pre-restore-old-$age.sqlite3"
  touch -d "@$age" "$SWARM_STATE_ROOT/backups/pre-restore-old-$age.sqlite3"
done
"$package" restore "$HOME/hive-backup.sqlite3"
[ "$(find "$SWARM_STATE_ROOT/backups" -maxdepth 1 -type f -name 'pre-restore-*.sqlite3' | wc -l)" -eq 3 ]
[ "$(cat "$SWARM_STATE_ROOT/backups/manual.sqlite3")" = "manual" ]
# Unknown service state is not evidence that replacing the database is safe.
: > "$HOME/restore-state-unreadable"
printf 'preserve-on-unknown\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
if "$package" restore "$HOME/hive-backup.sqlite3"; then
  echo "restore proceeded without confirmed API stop" >&2; exit 1
fi
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "preserve-on-unknown" ]
rm "$HOME/restore-state-unreadable"
# A failed restored API must roll back and verify the previous database.
: > "$HOME/restore-health-fails"
rollback_report=$("$package" restore "$HOME/hive-backup.sqlite3" 2>&1 && exit 1 || true)
case "$rollback_report" in *"Previous database restored and API health verified"*) :;; *) echo "$rollback_report" >&2; exit 1;; esac
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "preserve-on-unknown" ]
# Refusing to stop during rollback must not overwrite a still-running database.
: > "$HOME/restore-health-fails"
: > "$HOME/restore-block-rollback"
rollback_report=$("$package" restore "$HOME/hive-backup.sqlite3" 2>&1 && exit 1 || true)
case "$rollback_report" in *"RESTORE ROLLBACK INCOMPLETE"*) :;; *) echo "$rollback_report" >&2; exit 1;; esac
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = "restored-database" ]
rm "$HOME/restore-block-rollback" "$HOME/restore-stop-refused"
grep -q '^--user stop swarm-api.service$' "$HOME/systemctl.log"
grep -q '^--user start swarm-api.service$' "$HOME/systemctl.log"
if grep -q 'swarm-terminal-host.service' "$HOME/systemctl.log"; then
  echo "database restore touched the terminal host" >&2
  exit 1
fi

# Offline corruption recovery must not depend on an export from the broken API.
: > "$HOME/systemctl.log"
: > "$HOME/verify-fails"
if "$package" restore-offline "$HOME/hive-backup.sqlite3"; then
  echo "offline restore accepted an invalid input" >&2; exit 1
fi
[ ! -s "$HOME/systemctl.log" ]
rm "$HOME/verify-fails"
if flock "$SWARM_STATE_ROOT/.restore.lock" "$package" restore-offline "$HOME/hive-backup.sqlite3"; then
  echo "concurrent offline restore was admitted" >&2; exit 1
fi
[ ! -s "$HOME/systemctl.log" ]
printf 'damaged database\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
printf 'damaged wal\n' > "$SWARM_STATE_ROOT/swarm.sqlite3-wal"
printf 'damaged shm\n' > "$SWARM_STATE_ROOT/swarm.sqlite3-shm"
: > "$HOME/restore-state-unreadable"
if "$package" restore-offline "$HOME/hive-backup.sqlite3"; then
  echo "offline restore proceeded without confirmed API stop" >&2; exit 1
fi
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = 'damaged database' ]
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3-wal")" = 'damaged wal' ]
rm "$HOME/restore-state-unreadable"
: > "$HOME/restore-download-partial"
: > "$HOME/restore-migration"
: > "$HOME/systemctl.log"
"$package" restore-offline "$HOME/hive-backup.sqlite3"
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = migrated-restore ]
[ "$(cat "$HOME/hive-backup.sqlite3")" = restored-database ]
[ ! -e "$SWARM_STATE_ROOT/swarm.sqlite3-wal" ]
[ ! -e "$SWARM_STATE_ROOT/swarm.sqlite3-shm" ]
quarantine=$(find "$SWARM_STATE_ROOT/backups" -maxdepth 1 -type d -name 'offline-restore-*')
[ "$(cat "$quarantine/swarm.sqlite3")" = 'damaged database' ]
[ "$(cat "$quarantine/swarm.sqlite3-wal")" = 'damaged wal' ]
[ "$(cat "$quarantine/swarm.sqlite3-shm")" = 'damaged shm' ]
[ "$(stat -c %a "$quarantine")" = 700 ]
[ "$(stat -c %a "$quarantine/swarm.sqlite3")" = 600 ]
[ -f "$quarantine/original-copy-complete.txt" ]
if grep -q 'swarm-terminal-host.service' "$HOME/systemctl.log"; then
  echo "offline restore touched the terminal host" >&2; exit 1
fi
rm "$HOME/restore-download-partial" "$HOME/restore-migration"
# Failed startup must leave the candidate stopped, not reinstall corrupt files.
printf 'another damaged database\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
: > "$HOME/restore-health-fails"
offline_report=$("$package" restore-offline "$HOME/hive-backup.sqlite3" 2>&1 && exit 1 || true)
case "$offline_report" in *"OFFLINE RESTORE INCOMPLETE. API is stopped"*) :;; *) echo "$offline_report" >&2; exit 1;; esac
[ ! -f "$HOME/unit-state/swarm-api.service" ]
[ "$(cat "$SWARM_STATE_ROOT/swarm.sqlite3")" = restored-database ]
[ "$(find "$SWARM_STATE_ROOT/backups" -maxdepth 1 -type d -name 'offline-restore-*' | wc -l)" -eq 2 ]
# If even the failure stop is refused, say so rather than claim it stopped.
: > "$HOME/restore-health-fails"
: > "$HOME/restore-block-rollback"
offline_report=$("$package" restore-offline "$HOME/hive-backup.sqlite3" 2>&1 && exit 1 || true)
case "$offline_report" in *"API stop could not be confirmed; original evidence"*) :;; *) echo "$offline_report" >&2; exit 1;; esac
rm "$HOME/restore-block-rollback" "$HOME/restore-stop-refused"
: > "$HOME/systemctl.log"
if "$package" restore-offline "$HOME/hive-backup.sqlite3"; then
  echo "offline restore exceeded archive bound" >&2; exit 1
fi
[ ! -s "$HOME/systemctl.log" ]
[ "$(find "$SWARM_STATE_ROOT/backups" -maxdepth 1 -type d -name 'offline-restore-*' | wc -l)" -eq 3 ]

printf 'keep\n' > "$SWARM_STATE_ROOT/operator-data"
# A real advisory lock holder excludes every activation path before any service
# calls. The timer returns a deferral, while explicit commands report conflict.
locked_current=$(readlink "$SWARM_INSTALL_ROOT/current")
locked_host=$(readlink "$SWARM_INSTALL_ROOT/host-current")
: > "$HOME/systemctl.log"
: > "$HOME/swarmctl.log"
# An operator-driven action WAITS for the owner and then fails closed, so the
# wait is bounded to a second here rather than the five minutes a real install
# is given.
for locked_action in update rollback reconcile-host prepare-protocol migrate-protocol complete-protocol-migration restore restore-offline uninstall enable-development disable-development; do
  if PACKAGE_LIFECYCLE_WAIT_SECONDS=1 flock "$SWARM_STATE_ROOT/.package-lifecycle.lock" \
      "$package" "$locked_action" "$test_root/bundle-2.0.0" > "$HOME/lock-result" 2>&1; then
    echo "$locked_action ignored the lifecycle owner" >&2; exit 1
  fi
  grep -q 'another package lifecycle operation is still active' "$HOME/lock-result"
done

# ⚠️ AND THE WAIT HAS TO ACTUALLY WAIT, which is the whole point of it. The
# host-reconcile timer takes this lock every two minutes, and an operator's
# install used to die the instant it collided — with the request already
# consumed, so it never retried and the operator was told nothing had changed.
# Held briefly here, then released: the install must survive that rather than
# fail against it.
: > "$HOME/systemctl.log"
(
  flock 8
  sleep 2
) 8>"$SWARM_STATE_ROOT/.package-lifecycle.lock" &
holder=$!
sleep 0.2
waited_start=$(date +%s)
# The action's own outcome is beside the point here and depends on the stubs;
# what must be true is that it WAITED and then took the lock, rather than dying
# against it the way an operator's install did.
PACKAGE_LIFECYCLE_WAIT_SECONDS=30 "$package" reconcile-host > "$HOME/wait-result" 2>&1 || true
wait "$holder"
waited_for=$(( $(date +%s) - waited_start ))
grep -q 'Waiting up to 30s' "$HOME/wait-result" \
  || { echo "the wait was never announced" >&2; cat "$HOME/wait-result" >&2; exit 1; }
if grep -q 'still active after' "$HOME/wait-result"; then
  echo "it gave up on a lock that was released while it waited" >&2; exit 1
fi
[ "$waited_for" -ge 1 ] || { echo "it returned too fast to have waited for the owner" >&2; exit 1; }
: > "$HOME/systemctl.log"
: > "$HOME/swarmctl.log"
for locked_action in reconcile-host-if-idle reconcile-host-requested complete-protocol-migration-if-idle; do
  flock "$SWARM_STATE_ROOT/.package-lifecycle.lock" "$package" "$locked_action" > "$HOME/lock-result"
  grep -q 'maintenance deferred.*another package lifecycle operation is active' "$HOME/lock-result"
done
[ ! -s "$HOME/systemctl.log" ]
[ ! -s "$HOME/swarmctl.log" ]
[ "$(readlink "$SWARM_INSTALL_ROOT/current")" = "$locked_current" ]
[ "$(readlink "$SWARM_INSTALL_ROOT/host-current")" = "$locked_host" ]
# Subsequent uninstall below proves the lock is released after refusal/failure.
if SWARM_INSTALL_ROOT="$HOME/.local/lib/not-swarm" "$package" uninstall; then
  echo "unsafe uninstall root unexpectedly succeeded" >&2
  exit 1
fi
"$package" uninstall
[ ! -e "$SWARM_INSTALL_ROOT" ]
[ ! -e "$SWARM_BIN_ROOT/swarm-terminal-host" ]
[ -f "$SWARM_STATE_ROOT/operator-data" ]
[ -f "$SWARM_CONFIG_ROOT/swarm.env" ]

# --- THE APP GOES FIRST, AND THE ENGINE FOLLOWS ON THE CARD (ADR 0157) ------
#
# The operator, after a protocol migration ended every worker on install: "the
# migration and app should update and then the users do the one manual worker
# upgrade. After that then idle workers can update automatically."
#
# So a release whose API still drives the installed engine installs the app
# alone and leaves every attached worker running, and the engine moves when the
# card asks. Only a protocol the new API cannot drive still migrates in one hop.
# Run on a fresh Hive so nothing above leaks into it.
(
  app_first_fail() { printf 'app-first: %s\n' "$1" >&2; exit 1; }
  export HOME="$test_root/app-first"
  export SWARM_INSTALL_ROOT="$HOME/.local/lib/swarm"
  export SWARM_CONFIG_ROOT="$HOME/.config/swarm"
  export SWARM_STATE_ROOT="$HOME/.local/state/swarm"
  export SWARM_SYSTEMD_USER_ROOT="$HOME/.config/systemd/user"
  export SWARM_BIN_ROOT="$HOME/.local/bin"
  export SWARM_WORKSPACE_ROOT="$HOME/workspaces"
  mkdir -p "$HOME"
  make_bundle 20.0.0 7
  make_bundle 21.0.0 8 7
  make_bundle 22.0.0 10 9
  "$package" install "$test_root/bundle-20.0.0" >/dev/null
  printf 'database-v20\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
  # Workers are attached to the engine, and stay attached.
  printf '3\n' > "$HOME/running-sessions"
  printf '0\n' > "$HOME/busy-sessions"
  printf '0\n' > "$HOME/unreadable-sessions"
  : > "$HOME/systemctl.log"
  : > "$HOME/swarmctl.log"

  app_first_out=$("$package" update "$test_root/bundle-21.0.0" 2>&1) \
    || app_first_fail "an app that drives the installed engine did not install: $app_first_out"
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "21.0.0" ] \
    || app_first_fail "the app was not installed"
  [ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "20.0.0" ] \
    || app_first_fail "the engine moved with the app, which is what ends every worker"
  ! grep -q 'swarm-terminal-host' "$HOME/systemctl.log" \
    || app_first_fail "the install touched the terminal host: $(cat "$HOME/systemctl.log")"
  ! grep -qx 'drain' "$HOME/swarmctl.log" \
    || app_first_fail "the install drained the engine the workers are attached to"
  case "$app_first_out" in
    *"still drives the installed engine on protocol 7"*) :;;
    *) app_first_fail "the install did not say why the engine stayed: $app_first_out";;
  esac
  case "$app_first_out" in
    *"worker engine update"*) :;;
    *) app_first_fail "the install did not name the step that moves the engine: $app_first_out";;
  esac
  case "$app_first_out" in
    *"every worker session ends"*) app_first_fail "an app-only install announced a migration: $app_first_out";;
  esac
  [ -d "$SWARM_INSTALL_ROOT/releases/20.0.0" ] \
    || app_first_fail "the release the running engine came from was pruned"
  [ ! -f "$SWARM_STATE_ROOT/protocol-migration.pending" ] \
    || app_first_fail "an app-only install left a migration waiting"

  # THE TIMER LEAVES LOADED WORKERS ALONE. It used to die "terminal host
  # protocol migration is required" on every pass in this state.
  "$package" reconcile-host-requested >/dev/null 2>&1 \
    || app_first_fail "the reconcile timer failed on an app one protocol ahead of its engine"
  [ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "20.0.0" ] \
    || app_first_fail "the timer moved the engine under loaded workers"

  # A SECOND APP BEFORE THE CARD, accepted in the control room. This Hive's own
  # apply-release records it as an install, not a protocol migration.
  make_bundle 26.0.0 8 7
  mkdir -p "$SWARM_STATE_ROOT/downloads"
  cp -r "$test_root/bundle-26.0.0" "$SWARM_STATE_ROOT/downloads/26.0.0"
  printf '%s\n' "$SWARM_STATE_ROOT/downloads/26.0.0" > "$SWARM_STATE_ROOT/release-apply.request"
  sh "$SWARM_INSTALL_ROOT/current/swarm-package" apply-release >/dev/null 2>&1 \
    || app_first_fail "a second app before the card did not install: $(cat "$SWARM_STATE_ROOT/release-apply.log" 2>/dev/null)"
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "26.0.0" ] \
    && [ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "20.0.0" ] \
    || app_first_fail "a second app before the card moved the engine"
  grep -q '^state=installed$' "$SWARM_STATE_ROOT/release-apply.status" \
    || app_first_fail "the second app was not reported installed"
  ! grep -q 'protocol_migration' "$SWARM_STATE_ROOT/release-apply.status" \
    || app_first_fail "an app-only install was reported as a protocol migration"

  # AND ROLLBACK STILL WORKS. The previous app speaks 8 and the engine 7, which
  # used to read as an incompatible pair.
  "$package" rollback >/dev/null 2>&1 \
    || app_first_fail "rollback refused a previous app that drives the running engine"
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "21.0.0" ] \
    && [ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "20.0.0" ] \
    || app_first_fail "rollback did not return to the previous app alone"

  # THE CARD MOVES IT. The card stops the workers itself and then asks.
  printf '0\n' > "$HOME/running-sessions"
  printf 'requested_at=%s\ntarget_version=21.0.0\n' "$(date +%s)" \
    > "$SWARM_STATE_ROOT/worker-engine-maintenance.request"
  "$package" reconcile-host-requested >/dev/null 2>&1 \
    || app_first_fail "the card could not move an engine the app drives"
  [ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "21.0.0" ] \
    || app_first_fail "the card did not move the engine onto the app's release"
  [ ! -f "$SWARM_STATE_ROOT/worker-engine-maintenance.request" ] \
    || app_first_fail "the card's request was left behind"

  # A PROTOCOL THE NEW API CANNOT DRIVE STILL MIGRATES IN ONE HOP. 22.0.0
  # drives 9 and 10; the engine is on 8.
  incompatible_out=$("$package" update "$test_root/bundle-22.0.0" 2>&1) \
    || app_first_fail "an incompatible protocol change did not install: $incompatible_out"
  case "$incompatible_out" in
    *"changes the terminal-host protocol from 8 to 10"*) :;;
    *) app_first_fail "an incompatible protocol change did not migrate: $incompatible_out";;
  esac
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "22.0.0" ] \
    && [ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "22.0.0" ] \
    || app_first_fail "an incompatible protocol change left the app and engine apart"

  # AND A HIVE IN THE FIELD GETS THE SAME. Other Hives install from the control
  # room through their OWN, older apply-release, which hands the install to the
  # new bundle's `update`. Driven here with the real script from the last tag
  # before this change, as swarm-release-apply.service would run it.
  field_package="$test_root/app-first-field-swarm-package"
  git -C "$repo_root" show v1.17.10:packaging/linux/swarm-package > "$field_package" 2>/dev/null \
    || app_first_fail "could not extract the v1.17.10 swarm-package; is the tag fetched?"
  rm -rf "$SWARM_INSTALL_ROOT" "$SWARM_STATE_ROOT"
  make_bundle 23.0.0 17
  make_bundle 24.0.0 18 17
  "$package" install "$test_root/bundle-23.0.0" >/dev/null
  printf 'database-v23\n' > "$SWARM_STATE_ROOT/swarm.sqlite3"
  cp "$field_package" "$SWARM_INSTALL_ROOT/current/swarm-package"
  chmod +x "$SWARM_INSTALL_ROOT/current/swarm-package"
  printf '3\n' > "$HOME/running-sessions"
  mkdir -p "$SWARM_STATE_ROOT/downloads"
  cp -r "$test_root/bundle-24.0.0" "$SWARM_STATE_ROOT/downloads/24.0.0"
  printf '%s\n' "$SWARM_STATE_ROOT/downloads/24.0.0" > "$SWARM_STATE_ROOT/release-apply.request"
  : > "$HOME/systemctl.log"
  sh "$SWARM_INSTALL_ROOT/current/swarm-package" apply-release >/dev/null 2>&1 \
    || app_first_fail "a v1.17.10 Hive could not take an app that drives its engine: $(cat "$SWARM_STATE_ROOT/release-apply.log" 2>/dev/null)"
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "24.0.0" ] \
    || app_first_fail "a v1.17.10 Hive did not install the app"
  [ "$(cat "$SWARM_INSTALL_ROOT/host-current/VERSION")" = "23.0.0" ] \
    || app_first_fail "a v1.17.10 Hive swapped the engine with the app"
  ! grep -q 'swarm-terminal-host' "$HOME/systemctl.log" \
    || app_first_fail "a v1.17.10 Hive restarted the engine its workers are attached to"
  grep -q '^state=installed$' "$SWARM_STATE_ROOT/release-apply.status" \
    || app_first_fail "a v1.17.10 Hive did not report the install: $(cat "$SWARM_STATE_ROOT/release-apply.status")"
)
printf 'app-first protocol upgrade passed\n'

# --- A ROLLBACK KEEPS THE HIVE'S WRITES, AND A SLOW API IS NOT A BROKEN ONE ---
#
# On 2026-11-21 a reload onto a correct build was rolled back because its new
# API had not listened after 30 probes, and the rollback restored the
# pre-update copy over everything the Hive had written since. The schema had
# not moved, so the release it returned to could have read the live database as
# it stood. Nothing kept what the restore replaced (ADR 0178).
(
  keep_fail() { printf 'rollback keeps writes: %s\n' "$1" >&2; exit 1; }
  export HOME="$test_root/rollback-keeps"
  export SWARM_INSTALL_ROOT="$HOME/.local/lib/swarm"
  export SWARM_CONFIG_ROOT="$HOME/.config/swarm"
  export SWARM_STATE_ROOT="$HOME/.local/state/swarm"
  export SWARM_SYSTEMD_USER_ROOT="$HOME/.config/systemd/user"
  export SWARM_BIN_ROOT="$HOME/.local/bin"
  export SWARM_WORKSPACE_ROOT="$HOME/workspaces"
  mkdir -p "$HOME"
  # A database as swarm-package reads one: the SQLite magic, then the schema in
  # the header's user_version at offset 60. The marker after it says whose it is.
  fake_database() {
    {
      printf 'SQLite format 3\000'
      head -c 44 /dev/zero
      printf "$(printf '\\%03o\\%03o\\%03o\\%03o' $(($1 >> 24 & 255)) $(($1 >> 16 & 255)) $(($1 >> 8 & 255)) $(($1 & 255)))"
      printf '%s\n' "$2"
    } > "$3"
  }
  live="$SWARM_STATE_ROOT/swarm.sqlite3"
  make_bundle 30.0.0
  make_bundle 31.0.0
  make_bundle 32.0.0
  make_bundle 33.0.0
  "$package" install "$test_root/bundle-30.0.0" >/dev/null
  printf '31.0.0\n' > "$HOME/unhealthy-version"
  printf '230\n' > "$HOME/release-schema-30.0.0"
  printf '230\n' > "$HOME/release-schema-31.0.0"

  # THE SCHEMA DID NOT MOVE: the live database stays, -wal and all, after the
  # release being returned to has verified a copy of it.
  fake_database 230 'before-the-copy' "$live"
  fake_database 230 'written-by-the-new-build' "$HOME/new-build-database"
  printf 'new-build-wal\n' > "$HOME/new-build-database-wal"
  if report=$("$package" update "$test_root/bundle-31.0.0" 2>&1); then
    keep_fail "a release that never answered was installed"
  fi
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "30.0.0" ] || keep_fail "the release was not rolled back"
  grep -aq 'written-by-the-new-build' "$live" \
    || keep_fail "the rollback discarded writes the release it returned to can read: $report"
  [ "$(cat "$live-wal")" = "new-build-wal" ] || keep_fail "the rollback dropped the live database's -wal"
  grep -aq 'before-the-copy' "$SWARM_STATE_ROOT/backups/pre-update-31.0.0.sqlite3" \
    || keep_fail "the pre-update copy was not retained"
  [ "$(cat "$HOME/live-verify.log" 2>/dev/null | tr '\n' ' ')" = "30.0.0 with-wal " ] \
    || keep_fail "the release returned to did not verify a copy of the live database with its -wal"
  case "$report" in *"kept the live database"*) :;; *) keep_fail "the rollback did not say it kept the database: $report";; esac
  case "$report" in *"restored the pre-update database"*) keep_fail "a rollback with no schema change restored the copy: $report";; esac
  ! ls "$SWARM_STATE_ROOT/backups"/discarded-* >/dev/null 2>&1 || keep_fail "nothing was discarded, so nothing should be kept aside"

  # THE SCHEMA MOVED: the copy has to come back, and what it replaces is kept.
  : > "$HOME/live-verify.log"
  printf '231\n' > "$HOME/release-schema-31.0.0"
  fake_database 230 'before-the-migration' "$live"
  rm -f "$live-wal"
  fake_database 231 'migrated-by-the-new-build' "$HOME/new-build-database"
  printf 'migrated-wal\n' > "$HOME/new-build-database-wal"
  if report=$("$package" update "$test_root/bundle-31.0.0" 2>&1); then
    keep_fail "a release that never answered was installed"
  fi
  grep -aq 'before-the-migration' "$live" || keep_fail "a migrated database was not restored: $report"
  [ ! -e "$live-wal" ] || keep_fail "the discarded database's -wal was left beside the restored one"
  set -- "$SWARM_STATE_ROOT/backups"/discarded-31.0.0-*.sqlite3
  [ "$#" -eq 1 ] && [ -f "$1" ] || keep_fail "the database the restore replaced was not kept: $report"
  discarded=$1
  grep -aq 'migrated-by-the-new-build' "$discarded" || keep_fail "the kept copy is not the database that was replaced"
  [ "$(cat "$discarded-wal")" = "migrated-wal" ] || keep_fail "the kept copy lost its -wal"
  [ "$(stat -c %a "$discarded")" = "600" ] || keep_fail "the kept copy is readable beyond the operator"
  case "$report" in *"$discarded"*) :;; *) keep_fail "the rollback did not say where it kept the replaced database: $report";; esac
  [ ! -s "$HOME/live-verify.log" ] || keep_fail "a database the old release cannot read was offered to it anyway"

  # THE SCHEMA DID NOT MOVE AND THE LIVE DATABASE DOES NOT VERIFY: restored, and kept.
  printf '230\n' > "$HOME/release-schema-31.0.0"
  fake_database 230 'before-a-bad-write' "$live"
  fake_database 230 'damaged-by-the-new-build' "$HOME/new-build-database"
  rm -f "$HOME/new-build-database-wal"
  : > "$HOME/live-verify-fails"
  if report=$("$package" update "$test_root/bundle-31.0.0" 2>&1); then
    keep_fail "a release that never answered was installed"
  fi
  rm "$HOME/live-verify-fails"
  grep -aq 'before-a-bad-write' "$live" || keep_fail "a live database that failed verification was kept: $report"
  grep -alq 'damaged-by-the-new-build' "$SWARM_STATE_ROOT/backups"/discarded-31.0.0-*.sqlite3 \
    || keep_fail "the database that failed verification was not kept aside"

  # DOUBT RESTORES. The database looks unchanged, but the attempted build's
  # migration version cannot be read, and then disagrees: neither proves the
  # schema stayed put, so the copy comes back and the replaced database is kept.
  for doubt in unreadable disagrees; do
    case "$doubt" in
      unreadable) rm -f "$HOME/release-schema-31.0.0";;
      disagrees) printf '231\n' > "$HOME/release-schema-31.0.0";;
    esac
    : > "$HOME/live-verify.log"
    fake_database 230 "before-the-doubt-$doubt" "$live"
    fake_database 230 "written-in-doubt-$doubt" "$HOME/new-build-database"
    if report=$("$package" update "$test_root/bundle-31.0.0" 2>&1); then
      keep_fail "a release that never answered was installed"
    fi
    grep -aq "before-the-doubt-$doubt" "$live" || keep_fail "doubt ($doubt) kept the live database: $report"
    grep -alq "written-in-doubt-$doubt" "$SWARM_STATE_ROOT/backups"/discarded-31.0.0-*.sqlite3 \
      || keep_fail "doubt ($doubt) did not keep the replaced database"
    case "$report" in *"could not show the schema stayed put"*) :;; *) keep_fail "doubt ($doubt) was not named: $report";; esac
    [ ! -s "$HOME/live-verify.log" ] || keep_fail "doubt ($doubt) still offered the live database to the old release"
    sleep 1
  done
  printf '230\n' > "$HOME/release-schema-31.0.0"

  # AT MOST THREE KEPT COPIES, NEWEST FIRST. Each one holds writes nothing else
  # has, so the bound is deliberate rather than a cleanup.
  for round in 1 2; do
    fake_database 230 "before-round-$round" "$live"
    fake_database 231 "discarded-round-$round" "$HOME/new-build-database"
    "$package" update "$test_root/bundle-31.0.0" >/dev/null 2>&1 && keep_fail "a release that never answered was installed"
    sleep 1
  done
  set -- "$SWARM_STATE_ROOT/backups"/discarded-*.sqlite3
  [ "$#" -eq 3 ] || keep_fail "kept copies are not bounded at three: $*"
  grep -alq 'discarded-round-2' "$@" || keep_fail "the newest kept copy was pruned"
  ! grep -alq 'migrated-by-the-new-build' "$@" || keep_fail "the oldest kept copy survived the bound"

  # A SLOW API IS NOT A BROKEN ONE. While the process it started stays up, the
  # health wait runs to its longer ceiling instead of the ordinary window.
  rm -f "$HOME/unhealthy-version" "$HOME/new-build-database" "$HOME/new-build-database-wal"
  printf '4242\n' > "$HOME/api-main-pids"
  printf '3\n' > "$HOME/health-refusals"
  SWARM_HEALTH_ALIVE_ATTEMPTS=5 "$package" update "$test_root/bundle-32.0.0" >/dev/null 2>&1 \
    || keep_fail "an API that stayed up and answered on its fourth probe was rolled back"
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "32.0.0" ] || keep_fail "the slow release is not the one installed"
  [ "$(cat "$HOME/health-refusals")" = "0" ] || keep_fail "the slow API was never probed past its refusals"

  # A HANG STILL ENDS IN A ROLLBACK. The process stays up and never answers:
  # the wait runs to the longer ceiling, exactly, and gives up there.
  printf '33.0.0\n' > "$HOME/unhealthy-version"
  printf '4242\n' > "$HOME/api-main-pids"
  rm -f "$HOME/unhealthy-probes"
  if SWARM_HEALTH_ALIVE_ATTEMPTS=4 "$package" update "$test_root/bundle-33.0.0" >/dev/null 2>&1; then
    keep_fail "a release that never answered was installed"
  fi
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "32.0.0" ] || keep_fail "a hung release was not rolled back"
  [ "$(wc -l < "$HOME/unhealthy-probes")" -eq 4 ] \
    || keep_fail "a hung release was probed $(wc -l < "$HOME/unhealthy-probes") times, not up to the longer ceiling of 4"
  rm -f "$HOME/unhealthy-version"

  # AN API THAT EXITS GETS ONLY THE ORDINARY WINDOW. The longer ceiling is for
  # a process that is still working, not for one systemd had to restart: here
  # it was restarted between two probes, so the second sees another process.
  printf '4242\n4243\n' > "$HOME/api-main-pids"
  printf '3\n' > "$HOME/health-refusals"
  if SWARM_HEALTH_ALIVE_ATTEMPTS=5 "$package" update "$test_root/bundle-33.0.0" >/dev/null 2>&1; then
    keep_fail "an API that exited during its health wait was still given the longer ceiling"
  fi
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = "32.0.0" ] || keep_fail "the release whose API exited was not rolled back"
  rm -f "$HOME/api-main-pids" "$HOME/health-refusals"

  # AND `rollback` REFUSES A DATABASE AHEAD OF ITS TARGET AGAIN. Its guard asks
  # the same question, and answered nothing on any release from 2026-09-04,
  # so it never refused anything.
  previous_release=$(basename "$(readlink -f "$SWARM_INSTALL_ROOT/previous")")
  printf '230\n' > "$HOME/release-schema-$previous_release"
  fake_database 231 'ahead-of-the-target' "$live"
  if report=$("$package" rollback 2>&1); then
    keep_fail "rollback ran an older release over a database it cannot read"
  fi
  case "$report" in *"rolling back now would leave a Hive that cannot start"*) :;; *) keep_fail "rollback did not say why it refused: $report";; esac
  grep -aq 'ahead-of-the-target' "$live" || keep_fail "a refused rollback changed the database"
)
printf 'rollback keeps writes passed\n'

# --- A ROLLBACK ACROSS A SCHEMA STEP TAKES ITS BACKUP WITH IT (ADR 0231) ---
#
# The refusal of a database ahead of its target said "restore the backup, then
# roll back". Restore verifies with the current release and starts the current
# API, and both migrate what they open, so the restored database came back at
# the newer schema and the rollback refused again. Here verify-database
# migrates as the real one does.
(
  backup_fail() { printf 'rollback with a backup: %s\n' "$1" >&2; exit 1; }
  export HOME="$test_root/rollback-backup"
  export SWARM_INSTALL_ROOT="$HOME/.local/lib/swarm"
  export SWARM_CONFIG_ROOT="$HOME/.config/swarm"
  export SWARM_STATE_ROOT="$HOME/.local/state/swarm"
  export SWARM_SYSTEMD_USER_ROOT="$HOME/.config/systemd/user"
  export SWARM_BIN_ROOT="$HOME/.local/bin"
  export SWARM_WORKSPACE_ROOT="$HOME/workspaces"
  mkdir -p "$HOME"
  fake_database() {
    {
      printf 'SQLite format 3\000'
      head -c 44 /dev/zero
      printf "$(printf '\\%03o\\%03o\\%03o\\%03o' $(($1 >> 24 & 255)) $(($1 >> 16 & 255)) $(($1 >> 8 & 255)) $(($1 & 255)))"
      printf '%s\n' "$2"
    } > "$3"
  }
  schema_of() { printf '%d' "0x$(od -An -tx1 -j60 -N4 "$1" | tr -d ' \n')"; }
  live="$SWARM_STATE_ROOT/swarm.sqlite3"
  make_bundle 40.0.0
  make_bundle 41.0.0
  printf '240\n' > "$HOME/release-schema-40.0.0"
  printf '241\n' > "$HOME/release-schema-41.0.0"
  : > "$HOME/verify-migrates"
  "$package" install "$test_root/bundle-40.0.0" >/dev/null
  fake_database 240 'before-the-update' "$live"
  "$package" update "$test_root/bundle-41.0.0" >/dev/null
  backup="$SWARM_STATE_ROOT/backups/pre-update-41.0.0.sqlite3"
  [ "$(schema_of "$backup")" = 240 ] || backup_fail "the pre-update copy is not at the old schema"
  cp "$backup" "$HOME/backup-as-taken"

  # THE OLD ADVICE LOOPS, which is why the refusal no longer gives it.
  fake_database 241 'written-after-the-update' "$live"
  "$package" restore "$backup" >/dev/null 2>&1 || backup_fail "restore of the pre-update copy failed"
  [ "$(schema_of "$live")" = 241 ] || backup_fail "the stub did not migrate a restore as the real verify-database does"
  if report=$("$package" rollback 2>&1); then
    backup_fail "a database restored by the current release was rolled back over"
  fi
  case "$report" in *"swarm-package rollback $backup"*) :;; *) backup_fail "the refusal does not name the rollback that takes the backup: $report";; esac
  case "$report" in *"swarm-package restore"*) backup_fail "the refusal still recommends restore, which migrates the backup again: $report";; esac

  # A BACKUP NEWER THAN THE TARGET IS REFUSED, AND NOTHING MOVES.
  fake_database 241 'written-after-the-update' "$live"
  fake_database 241 'too-new' "$HOME/too-new.sqlite3"
  if report=$("$package" rollback "$HOME/too-new.sqlite3" 2>&1); then
    backup_fail "a backup the previous release cannot read was rolled back onto"
  fi
  case "$report" in *"did not verify with 40.0.0"*) :;; *) backup_fail "the refusal does not say why: $report";; esac
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = 41.0.0 ] || backup_fail "a refused rollback moved the release"
  grep -aq 'written-after-the-update' "$live" || backup_fail "a refused rollback changed the database"
  [ -f "$HOME/unit-state/swarm-api.service" ] || backup_fail "a refused rollback stopped the API"

  # THE PREVIOUS RELEASE DOES NOT COME UP: the current release and the live
  # database come back, and the replaced database is still kept.
  printf '40.0.0\n' > "$HOME/unhealthy-version"
  if report=$("$package" rollback "$backup" 2>&1); then
    backup_fail "a rollback whose release never answered reported success"
  fi
  rm "$HOME/unhealthy-version"
  case "$report" in *"Rollback undone"*) :;; *) backup_fail "the recovery did not say it verified: $report";; esac
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = 41.0.0 ] || backup_fail "the failed rollback was not undone"
  [ "$(basename "$(readlink -f "$SWARM_INSTALL_ROOT/previous")")" = 40.0.0 ] || backup_fail "the undone rollback lost its previous release"
  grep -aq 'written-after-the-update' "$live" || backup_fail "the undone rollback did not bring the live database back: $report"
  [ "$(schema_of "$live")" = 241 ] || backup_fail "the live database came back at the wrong schema"

  # IT WORKS: the previous release, the backup's data at its schema, and the
  # database it replaced kept.
  : > "$HOME/verify-release.log"
  report=$("$package" rollback "$backup" 2>&1) || backup_fail "rollback with the pre-update backup failed: $report"
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = 40.0.0 ] || backup_fail "the rollback did not return to the previous release"
  [ "$(basename "$(readlink -f "$SWARM_INSTALL_ROOT/previous")")" = 41.0.0 ] || backup_fail "the rollback did not keep the release it left"
  grep -aq 'before-the-update' "$live" || backup_fail "the backup's data is not the live database"
  [ "$(schema_of "$live")" = 240 ] || backup_fail "the live database is at schema $(schema_of "$live"), not the previous release's 240"
  [ ! -e "$live-wal" ] || backup_fail "a -wal from the replaced database was left beside the backup"
  [ "$(cat "$HOME/verify-release.log")" = 40.0.0 ] || backup_fail "the backup was verified by $(tr '\n' ' ' < "$HOME/verify-release.log"), not only by the release it returns to"
  cmp -s "$backup" "$HOME/backup-as-taken" || backup_fail "the operator's backup file was changed"
  kept=$(printf '%s\n' "$report" | sed -n 's/.*The database it replaced is kept at //p')
  [ -f "$kept" ] || backup_fail "the replaced database was not kept: $report"
  grep -aq 'written-after-the-update' "$kept" || backup_fail "the kept copy is not the database the rollback replaced"
  [ "$(stat -c %a "$kept")" = 600 ] || backup_fail "the kept database is readable beyond the operator"
  [ -f "$HOME/unit-state/swarm-api.service" ] || backup_fail "the API is not running after the rollback"
)
printf 'rollback with a backup passed\n'

# --- BACKUPS GO TO THE FOLDER THE OPERATOR CHOSE (ADR 0351) ---
(
  folder_fail() { printf 'backup folder: %s\n' "$1" >&2; exit 1; }
  export HOME="$test_root/backup-folder"
  export SWARM_INSTALL_ROOT="$HOME/.local/lib/swarm"
  export SWARM_CONFIG_ROOT="$HOME/.config/swarm"
  export SWARM_STATE_ROOT="$HOME/.local/state/swarm"
  export SWARM_SYSTEMD_USER_ROOT="$HOME/.config/systemd/user"
  export SWARM_BIN_ROOT="$HOME/.local/bin"
  export SWARM_WORKSPACE_ROOT="$HOME/workspaces"
  mkdir -p "$HOME"
  live="$SWARM_STATE_ROOT/swarm.sqlite3"
  old="$SWARM_STATE_ROOT/backups"
  disk="$test_root/other-disk"
  chosen="$disk/swarm-backups"
  today="daily-$(date -u +%Y%m%d).sqlite3"
  mkdir -p "$disk"
  make_bundle 50.0.0
  make_bundle 51.0.0
  make_bundle 52.0.0
  "$package" install "$test_root/bundle-50.0.0" >/dev/null
  printf 'live-one\n' > "$live"
  mkdir -p "$old"
  printf 'earlier\n' > "$old/daily-20000101.sqlite3"

  for bad in relative/path / /data "$disk/../elsewhere" "$disk/with space"; do
    if "$package" backup-folder "$bad" >/dev/null 2>&1; then folder_fail "accepted $bad"; fi
  done
  if grep -q SWARM_BACKUP_ROOT "$SWARM_CONFIG_ROOT/swarm.env"; then folder_fail "a refused folder was saved"; fi

  sed '/^SWARM_BACKUP_ROOT=/d' "$SWARM_CONFIG_ROOT/swarm.env" > "$HOME/config-before"
  report=$("$package" backup-folder "$chosen")
  case "$report" in *"Earlier backups are still in $old"*) :;; *) folder_fail "the earlier backups were not mentioned: $report";; esac
  [ "$(stat -c %a "$chosen")" = 700 ] || folder_fail "the folder is readable beyond the operator"
  [ "$(stat -c %a "$SWARM_CONFIG_ROOT/swarm.env")" = 600 ] || folder_fail "the configuration became readable beyond the operator"
  sed '/^SWARM_BACKUP_ROOT=/d' "$SWARM_CONFIG_ROOT/swarm.env" | cmp -s - "$HOME/config-before" || folder_fail "choosing a folder changed another setting"
  for unit in swarm-api swarm-database-backup swarm-release-apply swarm-host-reconcile; do
    grep -qx "ReadWritePaths=-$chosen" "$SWARM_SYSTEMD_USER_ROOT/$unit.service.d/backup-folder.conf" || folder_fail "$unit may not write to the folder"
  done

  # An older release's script renders these templates when it completes a
  # prepared migration, and refuses a placeholder it does not know.
  if grep -l BACKUP_ROOT "$repo_root"/packaging/systemd-user/*.in; then folder_fail "a unit template needs a placeholder older releases refuse"; fi

  # A daily and a pre-update copy land there, private, and nothing lands in the
  # old folder.
  "$package" backup-daily >/dev/null
  [ "$(cat "$chosen/$today")" = live-one ] || folder_fail "the daily snapshot is not in the chosen folder"
  "$package" update "$test_root/bundle-51.0.0" >/dev/null
  [ "$(cat "$chosen/pre-update-51.0.0.sqlite3")" = live-one ] || folder_fail "the pre-update copy is not in the chosen folder"
  [ "$(stat -c %a "$chosen/pre-update-51.0.0.sqlite3")" = 600 ] || folder_fail "the copy is readable beyond the operator"
  [ "$(ls -A "$old")" = daily-20000101.sqlite3 ] || folder_fail "a backup was still written to the old folder"

  # Restore takes a file from the chosen folder and keeps its own copy there.
  printf 'live-two\n' > "$live"
  "$package" restore "$chosen/pre-update-51.0.0.sqlite3" >/dev/null
  [ "$(cat "$live")" = live-one ] || folder_fail "restore did not take the backup from the chosen folder"
  [ "$(cat "$chosen"/pre-restore-*.sqlite3)" = live-two ] || folder_fail "the replaced database was not kept in the chosen folder"

  # THE DISK IS FULL: named as full, and nothing is installed.
  mkdir -p "$HOME/full"
  printf '#!/bin/sh\nprintf "Filesystem 1024-blocks Used Available Capacity Mounted\\nx 1 1 0 100%% /x\\n"\n' > "$HOME/full/df"
  chmod +x "$HOME/full/df"
  if report=$(PATH="$HOME/full:$PATH" "$package" update "$test_root/bundle-52.0.0" 2>&1); then folder_fail "an update went ahead with no room for its backup"; fi
  case "$report" in *"0 KB free"*) :;; *) folder_fail "a full disk was not named: $report";; esac
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = 51.0.0 ] || folder_fail "a refused update moved the release"

  # THE DISK IS NOT MOUNTED: the folder is missing. The daily snapshot reports
  # it, an update stops, and the folder is not created on the wrong disk.
  mv "$chosen" "$HOME/unmounted"
  if "$package" backup-daily >/dev/null 2>&1; then folder_fail "a daily snapshot with no folder reported success"; fi
  grep -q '^state=failed$' "$SWARM_STATE_ROOT/daily-backup.status" || folder_fail "the failed snapshot was not recorded"
  grep -q '^step=daily-backup$' "$SWARM_STATE_ROOT/daily-backup.status" || folder_fail "the failed snapshot is not reported as one"
  grep -q 'is missing' "$SWARM_STATE_ROOT/daily-backup.status" || folder_fail "the reason was not recorded"
  if report=$("$package" update "$test_root/bundle-52.0.0" 2>&1); then folder_fail "an update went ahead without its backup"; fi
  case "$report" in *"$chosen is missing"*) :;; *) folder_fail "the update did not say why it stopped: $report";; esac
  [ "$(cat "$SWARM_INSTALL_ROOT/current/VERSION")" = 51.0.0 ] || folder_fail "a refused update moved the release"
  [ ! -e "$chosen" ] || folder_fail "the missing folder was created"
  [ "$(ls -A "$old")" = daily-20000101.sqlite3 ] || folder_fail "a backup went to the old folder without a word"

  # A rollback still works then: the database it replaces is kept beside the
  # live one, and that is said.
  report=$("$package" rollback "$HOME/unmounted/pre-update-51.0.0.sqlite3" 2>&1) || folder_fail "a rollback failed because the folder is missing: $report"
  case "$report" in *"could not take the replaced database; keeping it in $old"*) :;; *) folder_fail "the fallback was not said: $report";; esac
  ls "$old"/discarded-51.0.0-*.sqlite3 >/dev/null 2>&1 || folder_fail "the replaced database was not kept"
  [ ! -e "$chosen" ] || folder_fail "the rollback created the missing folder"

  # Uninstalling leaves no unit permission behind, and leaves the backups.
  "$package" uninstall >/dev/null
  if find "$SWARM_SYSTEMD_USER_ROOT" -name backup-folder.conf | grep -q .; then folder_fail "uninstall left a drop-in behind"; fi
  [ -f "$HOME/unmounted/pre-update-51.0.0.sqlite3" ] || folder_fail "uninstall removed a backup"
)
printf 'backup folder passed\n'
printf 'package lifecycle smoke passed\n'
