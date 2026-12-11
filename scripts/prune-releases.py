#!/usr/bin/env python3
"""Keeps the newest built releases in dist/ and removes older ones that a tag can rebuild.

Usage: prune-releases.py [--dist DIR] [--keep N] [--built VERSION] [--dry-run]

WHY THIS EXISTS. build-release.sh writes each release to dist/ as a bundle
directory and its tarball, and nothing ever removed one. By 2026-11-30 dist/
held about 110 of them, 8.5 GiB, on a disk that was filling. Once a release is
published its tarball is on GitHub, and its tag rebuilds it.

WHAT IT REMOVES. Only a release build-release.sh made: a directory named
swarm-X.Y.Z-linux-x86_64 or swarm-X.Y.Z-linux-aarch64 and its .tar.gz, X, Y and
Z whole numbers. A version's builds for both platforms are one release. Among those,
the newest --keep versions stay, and so does --built, the one just made even
when it is older. An older version goes only if its tag vX.Y.Z is in this
repository, so a tag can build it again. Anything else in dist/ is not this
script's: development bundles, proof folders and anything untagged stay.

NEVER WHAT RUNS. A bundle any running process was started from stays, so
whatever runs from dist/ keeps its folder. Swarm itself runs from its installed
releases (~/.local/lib/swarm/releases), which this never reads. It follows no
link: a link in dist/ is left as it is, and so is what it points to.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass, field

DEFAULT_KEEP = 3
RELEASE = re.compile(r"^swarm-([0-9]+)\.([0-9]+)\.([0-9]+)-linux-(?:x86_64|aarch64)(\.tar\.gz)?$")
MIB = 1024**2


@dataclass
class Release:
    """One version's bundle directory and tarball in dist/."""

    version: tuple[int, int, int]
    paths: list[str] = field(default_factory=list)

    @property
    def name(self) -> str:
        return ".".join(str(part) for part in self.version)


def releases(dist: str) -> list[Release]:
    """The releases build-release.sh made in `dist`, newest first."""
    found: dict[tuple[int, int, int], Release] = {}
    for entry in sorted(os.listdir(dist)):
        match = RELEASE.match(entry)
        if match is None:
            continue
        path = os.path.join(dist, entry)
        # A link is left as it is, and so is wherever it leads.
        if os.path.islink(path):
            continue
        is_tarball = match.group(4) is not None
        if is_tarball and not os.path.isfile(path):
            continue
        if not is_tarball and not os.path.isdir(path):
            continue
        version = (int(match.group(1)), int(match.group(2)), int(match.group(3)))
        found.setdefault(version, Release(version)).paths.append(path)
    return sorted(found.values(), key=lambda release: release.version, reverse=True)


def tagged(repo: str, version: str) -> bool:
    result = subprocess.run(
        ["git", "-C", repo, "rev-parse", "-q", "--verify", f"refs/tags/v{version}"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    return result.returncode == 0


def running_executables() -> list[str]:
    """The real path of every running process's executable that can be read."""
    found = []
    try:
        pids = [entry for entry in os.listdir("/proc") if entry.isdigit()]
    except OSError:
        return found
    for pid in pids:
        try:
            found.append(os.path.realpath(os.readlink(f"/proc/{pid}/exe")))
        except OSError:
            continue
    return found


def runs_from(path: str, executables: list[str]) -> bool:
    if os.path.islink(path) or not os.path.isdir(path):
        return False
    root = os.path.realpath(path) + os.sep
    return any(executable.startswith(root) for executable in executables)


def size(path: str) -> int:
    if os.path.islink(path):
        return 0
    if not os.path.isdir(path):
        return os.path.getsize(path)
    total = 0
    for root, _dirs, files in os.walk(path):
        for name in files:
            entry = os.path.join(root, name)
            if not os.path.islink(entry):
                total += os.path.getsize(entry)
    return total


def remove(path: str) -> None:
    if os.path.isdir(path) and not os.path.islink(path):
        shutil.rmtree(path)
    else:
        os.unlink(path)


def prune(dist: str, repo: str, keep: int, built: str | None, dry_run: bool = False) -> int:
    """Removes the releases in `dist` that the rule lets go. Returns the bytes freed."""
    if not os.path.isdir(dist):
        print(f"prune-releases: {dist} does not exist; nothing to prune")
        return 0
    found = releases(dist)
    executables = running_executables()
    verb = "would remove" if dry_run else "removed"
    freed = 0
    removed = 0
    for index, release in enumerate(found):
        if index < keep:
            continue
        if release.name == built:
            print(f"prune-releases: kept {release.name}: it was just built")
            continue
        if not tagged(repo, release.name):
            print(f"prune-releases: kept {release.name}: no tag v{release.name} to rebuild it from")
            continue
        if any(runs_from(path, executables) for path in release.paths):
            print(f"prune-releases: kept {release.name}: a running process was started from it")
            continue
        bytes_ = sum(size(path) for path in release.paths)
        if not dry_run:
            for path in release.paths:
                remove(path)
        names = " and ".join(os.path.basename(path) for path in release.paths)
        print(f"prune-releases: {verb} {names} ({bytes_ // MIB} MiB); tag v{release.name} rebuilds it")
        freed += bytes_
        removed += 1
    print(
        f"prune-releases: {verb} {removed} of {len(found)} releases in {dist}, "
        f"{freed // MIB} MiB; the newest {keep} stay"
    )
    return freed


def main(argv: list[str]) -> int:
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dist", default=os.path.join(repo, "dist"), help="where releases are built (default: dist/)")
    parser.add_argument(
        "--keep",
        type=int,
        default=int(os.environ.get("SWARM_KEEP_RELEASES") or DEFAULT_KEEP),
        help=f"newest versions kept (default: $SWARM_KEEP_RELEASES, else {DEFAULT_KEEP})",
    )
    parser.add_argument("--built", help="the version just built, kept even when older")
    parser.add_argument("--dry-run", action="store_true", help="report what would be removed")
    args = parser.parse_args(argv)
    if args.keep < 1:
        parser.error("--keep must be at least 1")
    prune(args.dist, repo, args.keep, args.built, args.dry_run)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
