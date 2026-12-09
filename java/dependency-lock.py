#!/usr/bin/env python3
"""Checks the SHA-256 of every jar Maven downloads for java/ against java/maven.lock.

  python3 dependency-lock.py             builds and tests java/ in an empty local repository, then checks its jars
  python3 dependency-lock.py --repo DIR  checks the jars in DIR, a local repository that a build has already filled
  python3 dependency-lock.py --update    rewrites maven.lock from the jars of an empty-repository build

Exits 0 only if every jar is in maven.lock with the same hash. The build needs the release library, like `mvn test`
(`cargo build --release -p ffi`), and the network.

Maven has no lock file. The jars hashed are everything a build fetches: the dependencies, the build plugins and what
they need, and Surefire's TestNG provider. Without --repo the build is `mvn test` plus the dependency plugin's `list`
goal (what license-check.py runs) in a repository of its own, so nothing comes from a cache. CI uses --repo: every
Maven step there gets `-Dmaven.repo.local=DIR` for one directory that nothing else filled, so the bytes checked are the
bytes the build used, and the tests run once. DIR must hold only what such a build downloaded.

A POM is not locked: it only chooses which jars to fetch, and a jar that is not in the lock fails the check. A jar in
the lock that the build did not fetch is fine. Maven versions fetch slightly different sets (3.8.7 also fetches
plexus-utils 1.1; 3.9.11 and 3.10.2 do not), so make the lock with the oldest Maven in use. The check runs after the
build, so it fails the run rather than stopping a plugin from running, and it does not cover Maven itself, the JDK or
the machine.

maven.lock is `sha256sum` output: `<hash>  <path under the repository>`. Standard library only.
"""

import hashlib
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
LOCK = HERE / "maven.lock"
# The goal is named in full: a short prefix makes Maven open every default plugin to find the match.
GOALS = ["test", "org.apache.maven.plugins:maven-dependency-plugin:list", "-DincludeScope=test"]


def jar_hashes(repo: Path) -> dict[str, str]:
    """SHA-256 of every jar under `repo`, keyed by its path in it."""
    return {
        jar.relative_to(repo).as_posix(): hashlib.sha256(jar.read_bytes()).hexdigest()
        for jar in sorted(repo.rglob("*.jar"))
    }


def build_and_hash() -> dict[str, str]:
    """Builds java/ into an empty repository and hashes the jars it downloaded."""
    with tempfile.TemporaryDirectory() as tmp:
        # -C: a checksum that disagrees with the one Central publishes is an error, not a warning.
        run = subprocess.run(
            ["mvn", "-B", "-C", f"-Dmaven.repo.local={tmp}", *GOALS], cwd=HERE, capture_output=True, text=True
        )
        if run.returncode != 0:
            print("\n".join((run.stdout + run.stderr).splitlines()[-40:]), file=sys.stderr)
            raise SystemExit("dependency-lock: the Maven build failed")
        return jar_hashes(Path(tmp))


def read_lock() -> dict[str, str]:
    locked = {}
    for line in LOCK.read_text(encoding="utf-8").splitlines():
        digest, _, path = line.partition("  ")
        if len(digest) != 64 or not path:
            raise SystemExit(f"dependency-lock: cannot read a line of {LOCK.name}: {line!r}")
        locked[path] = digest
    return locked


def main(argv: list[str]) -> int:
    update = argv == ["--update"]
    if len(argv) == 2 and argv[0] == "--repo":
        jars = jar_hashes(Path(argv[1]))
    elif argv in ([], ["--update"]):
        jars = build_and_hash()
    else:
        print("usage: dependency-lock.py [--update | --repo DIR]", file=sys.stderr)
        return 2
    if not jars:
        print("dependency-lock: found no jars", file=sys.stderr)
        return 2
    if update:
        LOCK.write_text("".join(f"{h}  {p}\n" for p, h in sorted(jars.items())), encoding="utf-8")
        print(f"dependency-lock: wrote {len(jars)} jars to {LOCK.name}")
        return 0
    locked = read_lock()
    problems = [f"changed: {p}" for p, h in jars.items() if p in locked and locked[p] != h]
    problems += [f"not in {LOCK.name}: {p}" for p in jars if p not in locked]
    if problems:
        print("dependency-lock: FAILED")
        print("\n".join("  " + p for p in sorted(problems)))
        return 1
    print(f"dependency-lock: ok  {len(jars)} jars match {LOCK.name} ({len(locked)} locked)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
