#!/usr/bin/env python3
"""Fails when a `review-by YYYY-MM-DD` date in the given files has passed.

  python3 tools/review-dates.py deny.toml java/advisories-accepted.txt

A risk that was accepted for a reason is accepted until a date: the reason may stop being true (a fixed release, a new
way to reach the code). This script makes the date a build failure, so someone looks again. In a `deny.toml` it also
requires every `ignore` entry to carry a date. Prints the ones due within 30 days. Exits 0 if all are in date, 1 if
one is not or an ignore has none, 2 if a file cannot be read. Standard library only.
"""

import datetime
import re
import sys
from pathlib import Path

DATE = re.compile(r"review-by:?\s+(\d{4}-\d{2}-\d{2})")
IGNORE = re.compile(r"\{\s*id\s*=\s*\"(RUSTSEC-[\d-]+)\"[^}]*\}")
SOON = datetime.timedelta(days=30)


def main(argv: list[str]) -> int:
    today = datetime.date.today()
    files = [a for a in argv if not a.startswith("--")]
    if "--today" in argv:  # for tests: --today YYYY-MM-DD
        today = datetime.date.fromisoformat(argv[argv.index("--today") + 1])
        files = [f for f in files if f != argv[argv.index("--today") + 1]]
    if not files:
        print(__doc__, file=sys.stderr)
        return 2
    problems, checked = [], 0
    for name in files:
        try:
            text = Path(name).read_text(encoding="utf-8")
        except OSError as e:
            print(f"review-dates: cannot read {name}: {e}", file=sys.stderr)
            return 2
        for m in DATE.finditer(text):
            checked += 1
            due = datetime.date.fromisoformat(m[1])
            line = text.count("\n", 0, m.start()) + 1
            if due < today:
                problems.append(f"{name}:{line}: review-by {due} has passed")
            elif due - today <= SOON:
                print(f"review-dates: {name}:{line}: review-by {due} is within 30 days")
        if Path(name).name == "deny.toml":
            for m in IGNORE.finditer(text):
                if not DATE.search(m[0]):
                    line = text.count("\n", 0, m.start()) + 1
                    problems.append(f"{name}:{line}: the ignore of {m[1]} has no `review-by YYYY-MM-DD`")
    for p in problems:
        print("  " + p, file=sys.stderr)
    if problems:
        print(f"review-dates: {len(problems)} problem(s)", file=sys.stderr)
        return 1
    print(f"review-dates: ok {checked} date(s) in {len(files)} file(s), none has passed")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
