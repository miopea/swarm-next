#!/bin/sh
# What the release builder names its tarball, and where it takes the feedback
# credential from (ADR 0242).
#
# The platform is read from the compiled program, not from the machine: the
# same script makes the Intel build on the Keeper and the ARM build on a GitHub
# ARM runner. The runner has no 1Password, so its workflow hands the credential
# over in SWARM_BUNDLED_FEEDBACK_TOKEN, and the build must take it from there
# without ever printing it.
#
# The real builder runs against a scratch checkout tagged as a release. cargo
# and pnpm are stubs that leave the files a build leaves; cargo's programs are a
# real program of this machine, or that program relabelled for the other CPU.
set -eu

repo_root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT HUP INT TERM

checkout="$scratch/checkout"
stubs="$scratch/stubs"
mkdir -p "$checkout/packaging/linux" "$checkout/packaging/systemd-user" \
  "$checkout/crates/swarm-terminal/src" "$stubs"
cp "$repo_root/Cargo.toml" "$checkout/"
cp "$repo_root/crates/swarm-terminal/src/ipc.rs" "$checkout/crates/swarm-terminal/src/"
cp "$repo_root/packaging/release-verifying-key" "$checkout/packaging/"
cp "$repo_root/packaging/linux/build-release.sh" "$repo_root/packaging/linux/swarm-package" \
  "$repo_root/packaging/linux/elf-platform.sh" "$checkout/packaging/linux/"
cp "$repo_root/packaging/systemd-user/"*.in "$checkout/packaging/systemd-user/"
# The engine fingerprint runs the real `cargo tree`; it has its own test.
printf '#!/bin/sh\necho test-engine-build-id\n' > "$checkout/packaging/linux/worker-engine-build-id.sh"
printf 'target/\nweb/dist/\n' > "$checkout/.gitignore"
version=$(sed -n 's/^version = "\([0-9][0-9.]*\)"/\1/p' "$checkout/Cargo.toml" | head -n 1)
git -C "$checkout" init -q
git -C "$checkout" config user.name "Swarm Builder Test"
git -C "$checkout" config user.email "swarm-builder-test@example.invalid"
git -C "$checkout" add -A
git -C "$checkout" commit -qm "scratch checkout"
git -C "$checkout" tag "v$version"

# THE TOKEN IS BAKED INTO swarm-api, as option_env! does, so the builder's own
# check that the credential reached the program has something real to find.
cat > "$stubs/cargo" <<'EOF'
#!/bin/sh
mkdir -p target/release
for binary in swarm-api swarm-terminal-host swarmctl; do
  cat "$SWARM_TEST_PROGRAM" > "target/release/$binary"
  chmod +x "target/release/$binary"
done
printf '%s' "${SWARM_BUNDLED_FEEDBACK_TOKEN:-}" >> target/release/swarm-api
printf '#!/bin/sh\necho "- a release note"\n' > target/release/swarm-release
chmod +x target/release/swarm-release
EOF
cat > "$stubs/pnpm" <<'EOF'
#!/bin/sh
mkdir -p web/dist
printf '<!doctype html>\n' > web/dist/index.html
EOF
# NEVER THE REAL 1PASSWORD. A signed-in `op` would put the real credential in a
# scratch build. This one reads nothing, so every case is the same on any box.
cat > "$stubs/op" <<'EOF'
#!/bin/sh
echo "op (test stub): not signed in" >&2
exit 1
EOF
chmod +x "$stubs/cargo" "$stubs/pnpm" "$stubs/op"

this_program=$(command -v env)
this_platform=$(sh "$repo_root/packaging/linux/elf-platform.sh" "$this_program")
# The same program relabelled for the other CPU: e_machine is the two bytes at
# offset 18 (62 is x86-64, 183 is AArch64).
other_program="$scratch/other-program"
cp "$this_program" "$other_program"
if [ "$this_platform" = linux-x86_64 ]; then
  other_platform=linux-aarch64
  printf '\267\000' | dd of="$other_program" bs=1 seek=18 conv=notrunc 2>/dev/null
else
  other_platform=linux-x86_64
  printf '\076\000' | dd of="$other_program" bs=1 seek=18 conv=notrunc 2>/dev/null
fi
[ "$(sh "$repo_root/packaging/linux/elf-platform.sh" "$other_program")" = "$other_platform" ] \
  || { echo "test-release-builder: could not relabel a program for $other_platform" >&2; exit 1; }

token="test-feedback-credential-0123456789"

# build PROGRAM [VAR=VALUE...] — the builder, with cargo's programs from PROGRAM.
build() {
  program=$1
  shift
  rm -rf -- "$scratch/out" "$checkout/target"
  build_status=0
  env PATH="$stubs:/usr/bin:/bin" SWARM_PNPM_BIN="$stubs/pnpm" SWARM_TEST_PROGRAM="$program" \
    SWARM_MIN_FREE_MIB=0 "$@" \
    sh "$checkout/packaging/linux/build-release.sh" "$scratch/out" \
    > "$scratch/stdout" 2> "$scratch/stderr" || build_status=$?
}
fail() {
  echo "test-release-builder: $1" >&2
  sed 's/^/  builder: /' "$scratch/stderr" >&2
  exit 1
}

# 1. The credential from the environment, as the ARM runner hands it over.
build "$this_program" SWARM_BUNDLED_FEEDBACK_TOKEN="$token"
[ "$build_status" -eq 0 ] || fail "a build with the credential in the environment exited $build_status"
tarball=$(cat "$scratch/stdout")
[ "$tarball" = "$scratch/out/swarm-$version-$this_platform.tar.gz" ] \
  || fail "the tarball was not named for $this_platform: $tarball"
[ -f "$tarball" ] || fail "the tarball the builder named is not there"
[ "$(tar -xzOf "$tarball" "swarm-$version-$this_platform/PLATFORM")" = "$this_platform" ] \
  || fail "the bundle does not record PLATFORM $this_platform"
grep -q "bundling a feedback token from the environment (${#token} characters)" "$scratch/stderr" \
  || fail "the build did not say it took the credential from the environment"
grep -q "the bundled feedback credential is present in swarm-api" "$scratch/stderr" \
  || fail "the build did not check the credential reached swarm-api"
! grep -qF "$token" "$scratch/stderr" "$scratch/stdout" || fail "the build printed the credential"

# 2. Named for what the build made, not for the machine that made it.
build "$other_program" SWARM_BUNDLED_FEEDBACK_TOKEN="$token"
[ "$build_status" -eq 0 ] || fail "a build of $other_platform programs exited $build_status"
[ "$(cat "$scratch/stdout")" = "$scratch/out/swarm-$version-$other_platform.tar.gz" ] \
  || fail "a build of $other_platform programs was not named for them: $(cat "$scratch/stdout")"
[ "$(tar -xzOf "$scratch/out/swarm-$version-$other_platform.tar.gz" "swarm-$version-$other_platform/PLATFORM")" = "$other_platform" ] \
  || fail "a build of $other_platform programs did not record PLATFORM $other_platform"

# 3. With no credential in the environment and none from 1Password, the build
#    still refuses rather than ship one that cannot file feedback.
build "$this_program"
[ "$build_status" -ne 0 ] || fail "a build with no credential succeeded"
grep -q "could not read op://" "$scratch/stderr" || fail "a build with no credential did not say why it refused"
[ ! -e "$scratch/out" ] || fail "a refused build still wrote its output"

echo "test-release-builder: ok"
