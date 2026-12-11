#!/usr/bin/env python3
"""Checks every jar in java/maven.lock against the OSV database and java/advisories-accepted.txt.

  python3 advisory-check.py              the lock as committed, against OSV (needs the network)
  python3 advisory-check.py --lock F --accepted A   other files

Exits 0 only if every advisory OSV knows for a locked artifact is accepted, every accepted line still matches one, and
no `review-by` date has passed. Exits 1 on any of those problems, 2 if OSV cannot be reached or answers badly: a gate
that passes when it cannot look is no gate.

The jars in maven.lock are what a build downloads: the test dependency, the build plugins and what they need. None of
them is in the pdfgen jar (java/pom.xml has no runtime dependency), so an advisory for one is a risk to the machine that
builds, not to a program that uses pdfgen. It is still not ignored: advisories-accepted.txt lists each one with the
reason it is accepted and a date to look at it again.

advisories-accepted.txt: one line per advisory and artifact, `<OSV id> | <group:artifact:version> | review-by
<YYYY-MM-DD> | <reason>`; blank lines and lines starting with # are skipped. Standard library only.
"""

import argparse
import datetime
import json
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
OSV = "https://api.osv.dev/v1/querybatch"
LINE = re.compile(r"^(?P<id>[A-Z]+-[\w-]+) \| (?P<pkg>[^|\s]+:[^|\s]+:[^|\s]+) \| review-by (?P<date>\d{4}-\d{2}-\d{2}) \| (?P<why>.+)$")


def read_lock(path: Path) -> list[tuple[str, str]]:
    """`(group:artifact, version)` of every jar in a `sha256sum`-style lock, sorted and without repeats."""
    found = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        _, _, jar = line.partition("  ")
        if not jar.endswith(".jar"):
            raise SystemExit(f"advisory-check: cannot read a line of {path.name}: {line!r}")
        parts = jar.split("/")
        # group/as/directories/artifact/version/artifact-version[-classifier].jar
        if len(parts) < 4:
            raise SystemExit(f"advisory-check: cannot read the path in {path.name}: {line!r}")
        found.add((".".join(parts[:-3]) + ":" + parts[-3], parts[-2]))
    return sorted(found)


def read_accepted(path: Path) -> list[tuple[str, str, datetime.date, str]]:
    out = []
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        m = LINE.match(line)
        if not m:
            raise SystemExit(f"advisory-check: {path.name}:{n}: expected `<id> | <group:artifact:version> | review-by <date> | <reason>`")
        out.append((m["id"], m["pkg"], datetime.date.fromisoformat(m["date"]), m["why"]))
    return out


def query(packages: list[tuple[str, str]]) -> dict[tuple[str, str], list[str]]:
    body = {"queries": [{"package": {"name": n, "ecosystem": "Maven"}, "version": v} for n, v in packages]}
    req = urllib.request.Request(OSV, json.dumps(body).encode(), {"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            results = json.load(r)["results"]
    except (urllib.error.URLError, TimeoutError, KeyError, ValueError) as e:
        print(f"advisory-check: cannot get an answer from OSV: {e}", file=sys.stderr)
        raise SystemExit(2)
    if len(results) != len(packages) or any("next_page_token" in r for r in results):
        print("advisory-check: OSV answered with a different number of results or with pages; this script reads neither", file=sys.stderr)
        raise SystemExit(2)
    return {p: sorted(v["id"] for v in r.get("vulns", [])) for p, r in zip(packages, results)}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--lock", type=Path, default=HERE / "maven.lock")
    ap.add_argument("--accepted", type=Path, default=HERE / "advisories-accepted.txt")
    ap.add_argument("--today", type=datetime.date.fromisoformat, default=datetime.date.today(), help=argparse.SUPPRESS)
    args = ap.parse_args()

    packages = read_lock(args.lock)
    accepted = read_accepted(args.accepted)
    found = query(packages)

    problems = []
    seen = {(i, f"{n}:{v}") for (n, v), ids in found.items() for i in ids}
    for i, pkg in sorted(seen):
        if not any(a[0] == i and a[1] == pkg for a in accepted):
            problems.append(f"{pkg} has {i}, which is not in {args.accepted.name} (https://osv.dev/vulnerability/{i})")
    for i, pkg, date, _ in accepted:
        if (i, pkg) not in seen:
            problems.append(f"{args.accepted.name} accepts {i} for {pkg}, but OSV no longer reports it for a locked jar: remove the line")
        elif date < args.today:
            problems.append(f"{args.accepted.name}: the review of {i} for {pkg} was due {date}: decide again, then move the date")
    for p in problems:
        print("  " + p, file=sys.stderr)
    if problems:
        print(f"advisory-check: {len(problems)} problem(s)", file=sys.stderr)
        return 1
    print(f"advisory-check: ok {len(packages)} locked artifacts, {len(seen)} advisories, all accepted and in date")
    return 0


if __name__ == "__main__":
    sys.exit(main())
