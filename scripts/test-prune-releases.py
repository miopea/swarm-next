#!/usr/bin/env python3
"""Tests for prune-releases.py, against a dist/ and a git repository made here.

Run: python3 scripts/test-prune-releases.py
"""

from __future__ import annotations

import importlib.util
import io
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import redirect_stdout

# Loading the script as a module would otherwise leave scripts/__pycache__.
sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
SPEC = importlib.util.spec_from_file_location("prune_releases", os.path.join(HERE, "prune-releases.py"))
assert SPEC is not None and SPEC.loader is not None
prune_releases = importlib.util.module_from_spec(SPEC)
# A dataclass looks its module up by name while it is being defined.
sys.modules[SPEC.name] = prune_releases
SPEC.loader.exec_module(prune_releases)


def git(repo: str, *args: str) -> None:
    subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True)


class PruneReleases(unittest.TestCase):
    def setUp(self) -> None:
        self.scratch = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.scratch, True)
        self.repo = os.path.join(self.scratch, "repo")
        self.dist = os.path.join(self.repo, "dist")
        os.makedirs(self.dist)
        git(self.repo, "init", "-q")
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "c")

    def tag(self, *versions: str) -> None:
        for version in versions:
            git(self.repo, "tag", f"v{version}")

    def release(self, version: str) -> list[str]:
        """Lays out what build-release.sh leaves for one version."""
        bundle = os.path.join(self.dist, f"swarm-{version}-linux-x86_64")
        os.makedirs(os.path.join(bundle, "bin"))
        with open(os.path.join(bundle, "bin", "swarm-api"), "wb") as handle:
            handle.write(b"x" * 1024)
        tarball = f"{bundle}.tar.gz"
        with open(tarball, "wb") as handle:
            handle.write(b"x" * 512)
        return [bundle, tarball]

    def prune(self, keep: int = 3, built: str | None = None, dry_run: bool = False) -> str:
        out = io.StringIO()
        with redirect_stdout(out):
            prune_releases.prune(self.dist, self.repo, keep, built, dry_run)
        return out.getvalue()

    def present(self, version: str) -> bool:
        bundle = os.path.join(self.dist, f"swarm-{version}-linux-x86_64")
        return os.path.isdir(bundle) and os.path.isfile(f"{bundle}.tar.gz")

    def gone(self, version: str) -> bool:
        bundle = os.path.join(self.dist, f"swarm-{version}-linux-x86_64")
        return not os.path.lexists(bundle) and not os.path.lexists(f"{bundle}.tar.gz")

    def test_the_newest_releases_stay_and_older_tagged_ones_go_whole(self) -> None:
        versions = ["1.0.0", "1.0.1", "1.0.2", "1.0.3", "1.0.4"]
        for version in versions:
            self.release(version)
        self.tag(*versions)
        out = self.prune(keep=3, built="1.0.4")
        for version in ["1.0.2", "1.0.3", "1.0.4"]:
            self.assertTrue(self.present(version), version)
        for version in ["1.0.0", "1.0.1"]:
            self.assertTrue(self.gone(version), version)
        self.assertIn("removed 2 of 5 releases", out)

    def test_an_arm_build_of_a_version_goes_and_stays_with_its_intel_build(self) -> None:
        versions = ["1.0.0", "1.0.1", "1.0.2", "1.0.3"]
        arm: dict[str, list[str]] = {}
        for version in versions:
            self.release(version)
            bundle = os.path.join(self.dist, f"swarm-{version}-linux-aarch64")
            os.makedirs(bundle)
            with open(f"{bundle}.tar.gz", "wb") as handle:
                handle.write(b"x" * 512)
            arm[version] = [bundle, f"{bundle}.tar.gz"]
        self.tag(*versions)
        self.prune(keep=3, built="1.0.3")
        self.assertTrue(self.gone("1.0.0"))
        for path in arm["1.0.0"]:
            self.assertFalse(os.path.lexists(path), path)
        for version in ["1.0.1", "1.0.2", "1.0.3"]:
            self.assertTrue(self.present(version), version)
            for path in arm[version]:
                self.assertTrue(os.path.lexists(path), path)

    def test_versions_are_ordered_as_numbers(self) -> None:
        for version in ["1.9.0", "1.10.0", "1.8.0"]:
            self.release(version)
        self.tag("1.9.0", "1.10.0", "1.8.0")
        self.prune(keep=2)
        self.assertTrue(self.present("1.10.0"))
        self.assertTrue(self.present("1.9.0"))
        self.assertTrue(self.gone("1.8.0"))

    def test_an_untagged_release_is_kept_because_no_tag_can_rebuild_it(self) -> None:
        for version in ["1.0.0", "1.0.1", "1.0.2"]:
            self.release(version)
        self.tag("1.0.1", "1.0.2")
        out = self.prune(keep=1)
        self.assertTrue(self.present("1.0.0"))
        self.assertTrue(self.gone("1.0.1"))
        self.assertIn("kept 1.0.0: no tag v1.0.0", out)

    def test_the_release_just_built_stays_even_when_it_is_older(self) -> None:
        for version in ["1.0.0", "1.0.1", "1.0.2"]:
            self.release(version)
        self.tag("1.0.0", "1.0.1", "1.0.2")
        out = self.prune(keep=1, built="1.0.0")
        self.assertTrue(self.present("1.0.0"))
        self.assertTrue(self.gone("1.0.1"))
        self.assertIn("kept 1.0.0: it was just built", out)

    def test_what_build_release_did_not_name_is_left_alone(self) -> None:
        self.release("1.0.0")
        self.release("1.0.1")
        self.tag("1.0.0", "1.0.1")
        others = [
            os.path.join(self.dist, "swarm-next-0.1.0-2872863da212-linux-x86_64"),
            os.path.join(self.dist, "browser-proof-d2a8a50"),
            os.path.join(self.dist, "swarm-1.0.0-dev-abc-linux-x86_64"),
        ]
        for path in others:
            os.makedirs(path)
        notes = os.path.join(self.dist, "swarm-1.0.0-linux-x86_64.tar.gz.sha256")
        with open(notes, "w", encoding="utf-8") as handle:
            handle.write("x")
        self.prune(keep=1)
        self.assertTrue(self.gone("1.0.0"))
        for path in [*others, notes]:
            self.assertTrue(os.path.exists(path), path)

    def test_a_link_is_left_alone_and_so_is_where_it_leads(self) -> None:
        for version in ["1.0.1", "1.0.2"]:
            self.release(version)
        elsewhere = os.path.join(self.scratch, "elsewhere")
        os.makedirs(os.path.join(elsewhere, "bin"))
        link = os.path.join(self.dist, "swarm-1.0.0-linux-x86_64")
        os.symlink(elsewhere, link)
        self.tag("1.0.0", "1.0.1", "1.0.2")
        self.prune(keep=1)
        self.assertTrue(os.path.islink(link))
        self.assertTrue(os.path.isdir(os.path.join(elsewhere, "bin")))
        self.assertTrue(self.gone("1.0.1"))

    def test_a_bundle_a_running_process_was_started_from_stays(self) -> None:
        for version in ["1.0.0", "1.0.1"]:
            self.release(version)
        self.tag("1.0.0", "1.0.1")
        sleep = shutil.which("sleep")
        assert sleep is not None
        program = os.path.join(self.dist, "swarm-1.0.0-linux-x86_64", "bin", "sleep")
        shutil.copy2(sleep, program)
        process = subprocess.Popen([program, "30"])
        self.addCleanup(process.wait)
        self.addCleanup(process.kill)
        # The process's executable is readable once exec has happened.
        deadline = time.time() + 5
        while time.time() < deadline:
            try:
                if os.path.realpath(os.readlink(f"/proc/{process.pid}/exe")) == os.path.realpath(program):
                    break
            except OSError:
                pass
            time.sleep(0.02)
        out = self.prune(keep=1)
        self.assertTrue(self.present("1.0.0"))
        self.assertIn("kept 1.0.0: a running process was started from it", out)

    def test_a_dry_run_removes_nothing_and_names_what_it_would(self) -> None:
        for version in ["1.0.0", "1.0.1"]:
            self.release(version)
        self.tag("1.0.0", "1.0.1")
        out = self.prune(keep=1, dry_run=True)
        self.assertTrue(self.present("1.0.0"))
        self.assertIn(
            "would remove swarm-1.0.0-linux-x86_64 and swarm-1.0.0-linux-x86_64.tar.gz", out
        )

    def test_a_missing_dist_is_not_an_error(self) -> None:
        shutil.rmtree(self.dist)
        out = self.prune()
        self.assertIn("does not exist; nothing to prune", out)


if __name__ == "__main__":
    unittest.main()
