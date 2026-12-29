#!/usr/bin/env python3
"""Enforce a mutation-score floor from a cargo-mutants output directory.

Score = (caught + timeout) / (caught + timeout + missed) * 100.
Unviable mutants and baseline/build errors are excluded, matching the common
cargo-mutants mutation-score definition. Timeouts count as detected because a
mutant that makes the suite hang is not a surviving mutant.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path


def count_lines(path: Path) -> int:
    if not path.exists():
        return 0
    return sum(1 for line in path.read_text(encoding="utf-8").splitlines() if line.strip())


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("output_dir", type=Path)
    parser.add_argument("threshold", type=float, nargs="?", default=80.0)
    args = parser.parse_args()

    caught = count_lines(args.output_dir / "caught.txt")
    missed = count_lines(args.output_dir / "missed.txt")
    timeout = count_lines(args.output_dir / "timeout.txt")
    unviable = count_lines(args.output_dir / "unviable.txt")
    total = caught + missed + timeout
    if total == 0:
        print(
            f"mutation: no evaluated mutants in {args.output_dir} "
            "(missing caught/missed/timeout files or baseline failed)",
            file=sys.stderr,
        )
        return 1
    score = 100.0 * (caught + timeout) / total
    print(
        f"mutation score {score:.2f}% (caught={caught}, timeout={timeout}, "
        f"missed={missed}, unviable={unviable}, threshold={args.threshold:.0f}%)"
    )
    if score < args.threshold:
        print("MUTATION GATE FAILED", file=sys.stderr)
        return 1
    print("MUTATION GATE PASSED")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
