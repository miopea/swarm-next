#!/usr/bin/env python3
"""Keeps cargo's target/ under a size bound by evicting stale build units.

Usage: prune-target.py [--target DIR] [--limit-gib N] [--dry-run] [--no-worktrees]

WHY THIS EXISTS. Cargo writes a new hashed artifact whenever a crate's build
identity changes (a version bump, a dependency update, a different feature
set or toolchain) and never deletes the old one. On 2026-11-05 the two
swarm-next checkouts on the development machine held 90 GB of build output.
One of them held 127 builds of swarm-api's test binary at about 600 MB each,
on a disk that was 86% full. target/ is a pure cache: Swarm runs from its
installed releases, never from target/.

WHAT IT EVICTS. A cargo build unit is everything named with one 16-hex-digit
hash: its .fingerprint/ entry, its deps/ files, its build/ directory and any
examples/ output. A unit is evicted whole, fingerprint first, so cargo finds no
record of it and simply builds it again. Each incremental/ directory is a unit
of its own, because its name carries a different hash.

WHICH ONES. Least recently used first, judged by the newest access or
modification time of any of the unit's files. Cargo reads every unit's
fingerprint on every build, including the ones it does not recompile, so a unit
still in use keeps a recent access time. Linux records an access at most once a
day by default (relatime), so an access time can lag a day behind the last use.
Units that look used within the last 48 hours are never evicted, which keeps
everything a build read in the last day. On a filesystem mounted noatime only
modification times count: still safe, but a dependency built long ago and used
every day can be evicted and rebuilt.

WHEN. Only while target/ is over the bound, and then down to three quarters of
it, so the next build has room before this has to run again.

NEVER UNDER A RUNNING BUILD. Cargo holds .cargo-lock and .cargo-build-lock in
a profile directory while it compiles, and waits on them when another process
holds them. Each profile directory is pruned only while this holds all of
cargo's locks there, taken without waiting. A profile whose lock is held is
left alone and reported. Cargo releases its locks once it starts running test
binaries; what those runs use was read by cargo moments before, so the 48-hour
window keeps it.

SIDE WORKTREES. Each worktree of this repository builds into its own target/,
and nothing bounded those: on 2026-11-30 four finished ones held 19.3 GiB. So
this also removes the whole target/ of every other worktree whose commit is in
origin/main, with nothing uncommitted, that no build has used for 48 hours,
judged as units are. It takes cargo's locks there first, as above. A locked
worktree is left alone, and so are the main worktree and the one this runs in,
which keep their target/ under the bound instead. Only target/ goes: the
worktree and its branch stay. --no-worktrees skips this.
"""

from __future__ import annotations

import argparse
import fcntl
import os
import re
import shutil
import stat
import subprocess
import sys
import time
from dataclasses import dataclass, field

GIB = 1024**3
DEFAULT_LIMIT_GIB = 20.0
# Prune down to this fraction of the bound, so a build that follows has room.
LOW_WATER = 0.75
# A unit read within the last day can show an access time up to a day old
# under relatime, so twice that keeps every unit a build read in the last day.
PROTECT_SECONDS = 48 * 60 * 60
LOCK_NAMES = (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock")
HASHED = re.compile(r"-([0-9a-f]{16})(?:\.|$)")
# Directories in a profile whose entries are named with the unit's hash.
HASHED_DIRS = (".fingerprint", "deps", "build", "examples")
# One line per run, in target/ itself, so the bound can be checked over weeks
# rather than at one moment. Trimmed to the newest LOG_RUNS once it doubles.
LOG_NAME = "prune-target.log"
LOG_RUNS = 1000
# A side worktree's whole target/ goes once its commit is merged, nothing in it
# is uncommitted, and no build has used it for as long as a unit is protected.
WORKTREE_IDLE_SECONDS = PROTECT_SECONDS


@dataclass
class Unit:
    """Everything one build unit left in a profile directory."""

    paths: list[str] = field(default_factory=list)
    last_used: float = 0.0
    # Bytes that removing this unit frees. A file with another hard link
    # elsewhere, such as a binary cargo copied up beside deps/, frees nothing
    # until that link goes too, so it is not counted.
    freed: int = 0


def disk_usage(path: str) -> int:
    """Bytes allocated under `path`, counting each inode once."""
    seen: set[tuple[int, int]] = set()
    total = 0
    for root, dirs, files in os.walk(path):
        for name in dirs + files:
            try:
                st = os.lstat(os.path.join(root, name))
            except FileNotFoundError:
                continue
            key = (st.st_dev, st.st_ino)
            if key in seen:
                continue
            seen.add(key)
            total += st.st_blocks * 512
    return total


def describe(path: str, unit: Unit) -> None:
    """Adds `path`, and everything under it, to the unit's recency and size."""
    entries = [path]
    if os.path.isdir(path) and not os.path.islink(path):
        for root, dirs, files in os.walk(path):
            entries.extend(os.path.join(root, name) for name in dirs + files)
    for entry in entries:
        try:
            st = os.lstat(entry)
        except FileNotFoundError:
            continue
        if stat.S_ISDIR(st.st_mode):
            # Listing a directory, as this does, sets its access time, and
            # cargo opens fingerprint files by name without listing anything.
            # A directory's access time says nothing about a build.
            unit.last_used = max(unit.last_used, st.st_mtime)
            unit.freed += st.st_blocks * 512
            continue
        unit.last_used = max(unit.last_used, st.st_atime, st.st_mtime)
        if st.st_nlink <= 1:
            unit.freed += st.st_blocks * 512
    unit.paths.append(path)


def profile_units(profile: str) -> list[Unit]:
    """The build units in one profile directory, such as target/debug."""
    by_hash: dict[str, Unit] = {}
    for directory in HASHED_DIRS:
        root = os.path.join(profile, directory)
        # A link could lead out of target/, so only what is really here.
        if os.path.islink(root) or not os.path.isdir(root):
            continue
        for name in os.listdir(root):
            match = HASHED.search(name)
            if match:
                describe(os.path.join(root, name), by_hash.setdefault(match.group(1), Unit()))
    units = list(by_hash.values())
    incremental = os.path.join(profile, "incremental")
    if os.path.isdir(incremental) and not os.path.islink(incremental):
        for name in os.listdir(incremental):
            unit = Unit()
            describe(os.path.join(incremental, name), unit)
            units.append(unit)
    return units


def profiles(target: str) -> list[str]:
    """Profile directories: target/debug, target/release, target/<triple>/debug."""
    found = []
    for first in sorted(os.listdir(target)):
        path = os.path.join(target, first)
        if not os.path.isdir(path) or os.path.islink(path):
            continue
        if os.path.isdir(os.path.join(path, ".fingerprint")):
            found.append(path)
            continue
        for second in sorted(os.listdir(path)):
            nested = os.path.join(path, second)
            # A link could lead out of target/, so only what is really here.
            if not os.path.islink(nested) and os.path.isdir(os.path.join(nested, ".fingerprint")):
                found.append(nested)
    return found


def lock_profile(profile: str) -> list[int] | None:
    """Takes every cargo lock in `profile` without waiting, or none of them.

    A lock file that does not exist yet is created, the way cargo would, so a
    build that starts while this runs waits for it rather than racing it.
    """
    held = []
    for name in LOCK_NAMES:
        fd = os.open(os.path.join(profile, name), os.O_RDWR | os.O_CREAT, 0o644)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            os.close(fd)
            unlock(held)
            return None
        held.append(fd)
    return held


def unlock(held: list[int]) -> None:
    for fd in held:
        fcntl.flock(fd, fcntl.LOCK_UN)
        os.close(fd)


def reason_left(path: str) -> str | None:
    """Why `path` is still there: what is left under it, tried again deepest first.

    rmtree reports an entry by its name alone, relative to a directory it has
    open, so each one is retried here by its full path to name it properly.
    Returns None when the retry removes all of it after all.
    """
    for root, dirs, files in os.walk(path, topdown=False):
        for name in files + dirs:
            entry = os.path.join(root, name)
            try:
                if os.path.isdir(entry) and not os.path.islink(entry):
                    os.rmdir(entry)
                else:
                    os.unlink(entry)
            except FileNotFoundError:
                continue
            except OSError as error:
                return str(error)
    try:
        os.rmdir(path)
    except FileNotFoundError:
        pass
    except OSError as error:
        return str(error)
    return None


def remove(path: str) -> str | None:
    """Removes `path`. Returns why it could not, while any of it is still there."""
    if os.path.isdir(path) and not os.path.islink(path):
        shutil.rmtree(path, ignore_errors=True)
        return reason_left(path) if os.path.lexists(path) else None
    try:
        os.unlink(path)
    except FileNotFoundError:
        pass
    except OSError as error:
        return str(error)
    return None


def evict(unit: Unit) -> str | None:
    """Removes the unit, fingerprint first. Returns why it stopped, if it did."""
    # The fingerprint goes first. If this is interrupted partway, cargo finds
    # no record of the unit and builds it again, instead of trusting a record
    # whose outputs are half gone. For the same reason it stops at the first
    # path that cannot go: a fingerprint still there keeps its outputs.
    for path in sorted(unit.paths, key=lambda path: f"{os.sep}.fingerprint{os.sep}" not in path):
        failure = remove(path)
        if failure is not None:
            return failure
    return None


def gib(size: float) -> str:
    return f"{size / GIB:.1f} GiB"


def record(target: str, line: str) -> None:
    """Appends one run to the target's log, which is kept bounded."""
    path = os.path.join(target, LOG_NAME)
    try:
        with open(path, "a", encoding="utf-8") as handle:
            handle.write(line + "\n")
        with open(path, encoding="utf-8") as handle:
            lines = handle.readlines()
        if len(lines) > 2 * LOG_RUNS:
            temporary = f"{path}.{os.getpid()}"
            with open(temporary, "w", encoding="utf-8") as handle:
                handle.writelines(lines[-LOG_RUNS:])
            os.replace(temporary, path)
    except OSError as error:
        # The log is evidence about the bound, not part of keeping it.
        print(f"prune-target: could not record this run in {path}: {error}")


def run_line(now: float, before: int, after: int, limit: int, evicted: int, busy: int) -> str:
    stamp = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(now))
    mib = 1024**2
    return (
        f"{stamp} before_mib={before // mib} after_mib={after // mib} "
        f"bound_mib={limit // mib} evicted={evicted} busy_profiles={busy}"
    )


def prune(target: str, limit: int, now: float, dry_run: bool = False) -> int:
    """Prunes `target` to under `limit` bytes. Returns the bytes it freed."""
    if not os.path.isdir(target):
        print(f"prune-target: {target} does not exist; nothing to prune")
        return 0
    total = disk_usage(target)
    if total <= limit:
        print(f"prune-target: {target} is {gib(total)}, under the {gib(limit)} bound")
        if not dry_run:
            record(target, run_line(now, total, total, limit, 0, 0))
        return 0
    goal = int(limit * LOW_WATER)
    print(f"prune-target: {target} is {gib(total)}, over the {gib(limit)} bound; pruning to {gib(goal)}")
    locks: list[list[int]] = []
    candidates: list[Unit] = []
    busy = 0
    try:
        for profile in profiles(target):
            held = lock_profile(profile)
            if held is None:
                print(f"prune-target: a build is running in {profile}; left alone")
                busy += 1
                continue
            locks.append(held)
            candidates.extend(
                unit for unit in profile_units(profile) if now - unit.last_used >= PROTECT_SECONDS
            )
        candidates.sort(key=lambda unit: unit.last_used)
        freed = 0
        evicted = 0
        failed = 0
        for unit in candidates:
            if total - freed <= goal:
                break
            if not dry_run:
                failure = evict(unit)
                if failure is not None:
                    print(f"prune-target: could not evict a build unit: {failure}")
                    failed += 1
                    continue
            freed += unit.freed
            evicted += 1
    finally:
        for held in locks:
            unlock(held)
    verb = "would evict" if dry_run else "evicted"
    print(f"prune-target: {verb} {evicted} unused build units, {gib(freed)}")
    if failed:
        print(f"prune-target: could not evict {failed} more; none of their size is counted as freed")
    if not dry_run:
        remaining = disk_usage(target)
        print(f"prune-target: {target} is now {gib(remaining)}")
        if remaining > limit:
            print(
                f"prune-target: still over the bound: what builds used in the last "
                f"{PROTECT_SECONDS // 3600} hours, or a running build's directory, was kept"
            )
        record(target, run_line(now, total, remaining, limit, evicted, busy))
    return freed


@dataclass
class Worktree:
    path: str
    head: str = ""
    locked: bool = False


def git(directory: str, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["git", "-C", directory, *args], capture_output=True, text=True, check=False)


def worktrees(repo: str) -> list[Worktree]:
    """Every worktree of the repository `repo` is in, the main one first."""
    listed = git(repo, "worktree", "list", "--porcelain")
    if listed.returncode != 0:
        return []
    found: list[Worktree] = []
    for line in listed.stdout.splitlines():
        if line.startswith("worktree "):
            found.append(Worktree(line.removeprefix("worktree ")))
        elif found and line.startswith("HEAD "):
            found[-1].head = line.removeprefix("HEAD ")
        elif found and (line == "locked" or line.startswith("locked ")):
            found[-1].locked = True
    return found


def merge_base_ref(repo: str) -> str | None:
    """The remote default branch work merges into, as this clone last fetched it."""
    for ref in ("refs/remotes/origin/HEAD", "refs/remotes/origin/main"):
        if git(repo, "rev-parse", "-q", "--verify", f"{ref}^{{commit}}").returncode == 0:
            return ref
    return None


def last_build(target: str) -> float:
    """When a build last used anything in `target`, judged as units are."""
    newest = 0.0
    for profile in profiles(target):
        for unit in profile_units(profile):
            newest = max(newest, unit.last_used)
    if newest == 0.0:
        # No build records at all: only whatever else is in target/ can say.
        for name in os.listdir(target):
            try:
                newest = max(newest, os.lstat(os.path.join(target, name)).st_mtime)
            except FileNotFoundError:
                continue
    return newest


def prune_worktrees(repo: str, now: float, dry_run: bool = False) -> int:
    """Removes the target/ of each other worktree whose work is merged and idle.

    Returns the bytes it freed. The main worktree and the one this runs in are
    never touched: each keeps its own target/ under the bound instead.
    """
    listed = worktrees(repo)
    if len(listed) < 2:
        return 0
    base = merge_base_ref(repo)
    if base is None:
        print("prune-target: no origin/main in this clone, so no worktree's work can be seen as merged")
        return 0
    branch = base.removeprefix("refs/remotes/")
    here = os.path.realpath(repo)
    others = [tree for tree in listed[1:] if os.path.realpath(tree.path) != here]
    verb = "would remove" if dry_run else "removed"
    freed = 0
    removed = 0
    for tree in others:
        target = os.path.join(tree.path, "target")
        # A link could lead out of the worktree, so only what is really there.
        if os.path.islink(target) or not os.path.isdir(target):
            continue
        if tree.locked:
            print(f"prune-target: kept {target}: the worktree is locked")
            continue
        if not tree.head or git(repo, "merge-base", "--is-ancestor", tree.head, base).returncode != 0:
            print(f"prune-target: kept {target}: its commit is not in {branch}")
            continue
        status = git(tree.path, "status", "--porcelain", "--untracked-files=normal")
        if status.returncode != 0 or status.stdout.strip():
            print(f"prune-target: kept {target}: the worktree has changes not committed")
            continue
        idle = now - last_build(target)
        if idle < WORKTREE_IDLE_SECONDS:
            print(f"prune-target: kept {target}: a build used it {idle / 3600:.0f} hours ago")
            continue
        locks: list[list[int]] = []
        failure: str | None = None
        try:
            busy = None
            for profile in profiles(target):
                held = lock_profile(profile)
                if held is None:
                    busy = profile
                    break
                locks.append(held)
            if busy is not None:
                print(f"prune-target: kept {target}: a build is running in {busy}")
                continue
            size = disk_usage(target)
            if not dry_run:
                failure = remove(target)
        finally:
            for held in locks:
                unlock(held)
        if failure is not None:
            # Only what actually went counts.
            left = disk_usage(target) if os.path.isdir(target) else 0
            print(f"prune-target: could not remove {target}: {failure}; {gib(size - left)} of {gib(size)} went")
            freed += size - left
            continue
        print(
            f"prune-target: {verb} {target} ({gib(size)}): its commit is in {branch}, nothing is "
            f"uncommitted, and no build used it for {idle / 86400:.0f} days"
        )
        freed += size
        removed += 1
    print(f"prune-target: {verb} the target/ of {removed} of {len(others)} other worktrees, {gib(freed)}")
    return freed


def main(argv: list[str]) -> int:
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--target",
        default=os.environ.get("CARGO_TARGET_DIR") or os.path.join(repo, "target"),
        help="cargo target directory (default: $CARGO_TARGET_DIR, else the repository's target/)",
    )
    parser.add_argument(
        "--limit-gib",
        type=float,
        default=float(os.environ.get("SWARM_TARGET_LIMIT_GIB") or DEFAULT_LIMIT_GIB),
        help=f"size bound in GiB (default: $SWARM_TARGET_LIMIT_GIB, else {DEFAULT_LIMIT_GIB:g})",
    )
    parser.add_argument("--dry-run", action="store_true", help="report what would be evicted")
    parser.add_argument(
        "--no-worktrees",
        action="store_true",
        help="leave the repository's other worktrees alone",
    )
    args = parser.parse_args(argv)
    if args.limit_gib <= 0:
        parser.error("--limit-gib must be greater than zero")
    now = time.time()
    prune(args.target, int(args.limit_gib * GIB), now, args.dry_run)
    if not args.no_worktrees:
        prune_worktrees(repo, now, args.dry_run)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
