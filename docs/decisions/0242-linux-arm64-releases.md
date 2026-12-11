# 0242 — Linux ARM64 releases: one manifest per platform

- Status: Accepted
- Date: 2026-12-11
- Decided by: the operator, 2026-12-11 (UTC), who chose "Build on a GitHub ARM
  runner" for where the ARM build is made. The separate manifest, signing on
  the Keeper, and the feedback credential as a repository secret set by the
  operator follow from that choice and the constraints below.
- Amends: ADR 0110 (release manifests), ADR 0157 (bundle declarations).

## Context

Developers are moving to Windows laptops with ARM processors and run Swarm in
WSL there, so the Hive is Linux on aarch64. Swarm published only a
linux-x86_64 build. `install.sh` refused any other machine, and WSL on ARM
cannot run an Intel Linux program, so there was no stopgap.

Swarm's own code has no CPU-specific paths. The work is in packaging, and one
constraint shapes all of it:

- **An offer names no platform, and cannot gain one.** A Hive picks an offer
  by version and protocol only. It verifies the manifest's signature over the
  typed payload it knows, re-serialised, which drops any field it does not
  know. A new `platform` field would therefore fail verification on every
  installed Hive, for the whole document, and a `schema_version` bump reads as
  unsupported. An ARM offer in `releases.json` would also be offered to every
  Intel Hive of the same version.

This Hive, the Keeper, is x86_64 with no ARM toolchain. OpenSSL (through
webauthn-rs), aws-lc (through rustls) and bundled SQLite are C code, which is
what makes cross-compiling the hard part.

## Decision

1. **One manifest per platform.** Intel Hives keep reading `releases.json`,
   which stays byte-for-byte what it was. ARM Hives read
   `releases-linux-aarch64.json`. The API picks its default by the CPU it was
   compiled for, and `install.sh` by `uname -m`.
2. **The platform is read from the build.** `elf-platform.sh` reads it from the
   compiled program's ELF header: linux-x86_64 or linux-aarch64. Both builders
   name the bundle and tarball from it and record it in the bundle's
   `PLATFORM` file.
3. **swarm-package refuses a bundle built for another CPU first**, before
   anything is made or moved, naming both platforms. A bundle without
   `PLATFORM` predates this decision and is linux-x86_64. An installed Hive
   hands an update to the downloaded bundle's own `swarm-package`, so this
   protects Hives on older releases as well.
4. **The publisher writes one platform per run.** It refuses a run whose
   tarballs are for two platforms, and says on stderr which file its output
   is. The documents are unchanged: no new field.
5. **ARM builds are made on a GitHub ARM runner from the release tag**
   (`release-arm64.yml`). It only builds and uploads a workflow artifact. The
   Keeper downloads it, checks the artifact itself, attaches it to the GitHub
   release, and signs `releases-linux-aarch64.json`. No signing key is ever on
   a runner, and nothing a runner does can offer a release to a Hive.
6. **The feedback credential reaches the runner as a repository secret,**
   `SWARM_BUNDLED_FEEDBACK_TOKEN`, the same value the Keeper reads from
   1Password. Setting it is the operator's act. Without it the ARM build
   fails, as the Keeper's does without the credential.
7. **CI runs the Rust tests on `ubuntu-24.04-arm`** (`rust-arm64`). Whether it
   becomes a required check is the operator's call
   (`docs/09-open-questions.md`).

A failed ARM build does not hold an Intel release. The Keeper releases the
Intel build alone and leaves the ARM manifest offering the release ARM Hives
already have.

## Consequences

- An Intel Hive is unchanged: the manifest it reads has the same fields,
  proven by the publisher test and by comparing the old and new publisher's
  output on the same tarball.
- An ARM Hive can be installed with the same one-line command, once an ARM
  release is published.
- The ARM build links the runner's glibc (Ubuntu 24.04, 2.39) and the system
  OpenSSL 3, so it needs a distribution at least that new.
- Signing stays on one machine, at the cost of the Keeper waiting for the
  runner and downloading its artifact during a release.
- `prune-releases.py` counts a version's ARM and Intel builds as one release.

## Not proven

No ARM release has been published yet. Until one is installed and run end to
end on a WSL ARM laptop, with workers, the ARM path is proven only by CI on an
ARM runner and by the packaging tests.
