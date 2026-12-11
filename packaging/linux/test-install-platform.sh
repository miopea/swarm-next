#!/bin/sh
# Which manifest install.sh reads, and which build it accepts, on each machine
# (ADR 0242).
#
# Intel Hives read releases.json and ARM Hives read releases-linux-aarch64.json.
# An ARM machine that read the Intel manifest would download a build it cannot
# run, and WSL on a Windows ARM laptop has no way to run one.
#
# uname and curl are stubs. curl hands back a canned manifest and refuses every
# download, so each run stops at "could not be downloaded" once the platform
# checks have passed, and nothing is ever installed.
set -eu

repo_root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT HUP INT TERM

stubs=$scratch/stubs
mkdir -p "$stubs"
cat > "$stubs/uname" <<'EOF'
#!/bin/sh
case "$1" in
  -s) echo "$SWARM_TEST_KERNEL";;
  -m) echo "$SWARM_TEST_MACHINE";;
  *) exit 2;;
esac
EOF
cat > "$stubs/curl" <<'EOF'
#!/bin/sh
url= out=
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o) out=$2; shift 2;;
    -*) shift;;
    *) url=$1; shift;;
  esac
done
printf '%s\n' "$url" >> "$SWARM_TEST_REQUESTS"
case "$url" in
  *.json) cp "$SWARM_TEST_MANIFEST" "$out";;
  *) exit 22;;
esac
EOF
chmod +x "$stubs/uname" "$stubs/curl"

# manifest PLATFORM — a manifest offering one release built for PLATFORM.
manifest() {
  printf '{"payload":{"schema_version":1,"issued_at":1,"releases":[{"version":"9.2.0","protocol":"19","artifact_url":"https://example.invalid/v9.2.0/swarm-9.2.0-%s.tar.gz","artifact_sha256":"%064d","artifact_bytes":1,"worker_engine_build_id":"e","notes_url":null}]},"signature":"s"}\n' "$1" 0 \
    > "$scratch/manifest.json"
}

# install KERNEL MACHINE
install() {
  : > "$scratch/requests"
  status=0
  env -u SWARM_RELEASE_MANIFEST_URL PATH="$stubs:$PATH" SWARM_TEST_KERNEL="$1" SWARM_TEST_MACHINE="$2" \
    SWARM_TEST_REQUESTS="$scratch/requests" SWARM_TEST_MANIFEST="$scratch/manifest.json" \
    sh "$repo_root/install.sh" > "$scratch/out" 2>&1 || status=$?
}

fail() {
  printf 'test-install-platform: %s\n' "$1" >&2
  sed 's/^/  install.sh: /' "$scratch/out" >&2
  sed 's/^/  requested: /' "$scratch/requests" >&2
  exit 1
}

# reached_download CASE PLATFORM MANIFEST_FILE
reached_download() {
  [ "$status" = 1 ] || fail "$1: expected to stop at the stubbed download, got exit $status"
  grep -q 'the release could not be downloaded' "$scratch/out" || fail "$1: did not reach the download"
  [ "$(sed -n 1p "$scratch/requests")" = "https://raw.githubusercontent.com/miopea/swarm-next/main/$3" ] \
    || fail "$1: did not read $3"
  [ "$(sed -n 2p "$scratch/requests")" = "https://example.invalid/v9.2.0/swarm-9.2.0-$2.tar.gz" ] \
    || fail "$1: did not download the $2 build"
}

manifest linux-aarch64
install Linux aarch64
reached_download "WSL on a Windows ARM laptop" linux-aarch64 releases-linux-aarch64.json
install Linux arm64
reached_download "a kernel that calls ARM arm64" linux-aarch64 releases-linux-aarch64.json

manifest linux-x86_64
install Linux x86_64
reached_download "an Intel machine" linux-x86_64 releases.json

# An ARM machine offered only an Intel build stops before downloading it.
install Linux aarch64
[ "$status" = 1 ] || fail "an ARM machine offered an Intel build: expected a refusal, got exit $status"
grep -q 'the current release has no linux-aarch64 build' "$scratch/out" \
  || fail "an ARM machine offered an Intel build was not told there is no ARM build"
[ "$(wc -l < "$scratch/requests")" -eq 1 ] || fail "an ARM machine downloaded an Intel build"

# A machine Swarm does not build for is told which ones it does, before any request.
install Linux riscv64
[ "$status" = 1 ] || fail "a riscv64 machine: expected a refusal, got exit $status"
grep -q 'Swarm publishes linux-x86_64 and linux-aarch64; this machine is Linux/riscv64' "$scratch/out" \
  || fail "a riscv64 machine was not told which platforms Swarm publishes"
[ ! -s "$scratch/requests" ] || fail "a riscv64 machine still read a manifest"

echo "test-install-platform: ok"
