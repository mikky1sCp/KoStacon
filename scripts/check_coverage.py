#!/usr/bin/env python3
"""Parse an LCOV report, print a per-crate table, and enforce thresholds.

Usage:
    python scripts/check_coverage.py lcov.info

Thresholds (percent):
    global  line >= 92, branch >= 88, function >= 96
    crypto  line >= 96, branch >= 92

The crypto threshold applies to the `kostacon-crypto` crate. Function coverage
is enforced globally; the crypto line/branch gates are stricter as required by
the v0.7.0 acceptance criteria. The script writes a Markdown table to
GITHUB_STEP_SUMMARY when that environment variable is present.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path


@dataclass
class Counts:
    lines_found: int = 0
    lines_hit: int = 0
    branches_found: int = 0
    branches_hit: int = 0
    functions_found: int = 0
    functions_hit: int = 0

    def add(self, other: "Counts") -> None:
        self.lines_found += other.lines_found
        self.lines_hit += other.lines_hit
        self.branches_found += other.branches_found
        self.branches_hit += other.branches_hit
        self.functions_found += other.functions_found
        self.functions_hit += other.functions_hit

    @staticmethod
    def pct(hit: int, found: int) -> float:
        return 100.0 if found == 0 else 100.0 * hit / found

    @property
    def line(self) -> float:
        return self.pct(self.lines_hit, self.lines_found)

    @property
    def branch(self) -> float:
        return self.pct(self.branches_hit, self.branches_found)

    @property
    def function(self) -> float:
        return self.pct(self.functions_hit, self.functions_found)


@dataclass
class FileCounts:
    path: str
    counts: Counts = field(default_factory=Counts)
    summary: dict[str, int] = field(default_factory=dict)
    lines: dict[int, int] = field(default_factory=dict)
    branches: list[int] = field(default_factory=list)
    functions: dict[str, int] = field(default_factory=dict)

    def finish(self) -> Counts:
        # Prefer lcov's own summaries (LF/LH/BRF/BRH/FNF/FNH), which include
        # exactly the records cargo-llvm-cov emitted.
        if "LF" in self.summary and "LH" in self.summary:
            c = Counts(
                lines_found=self.summary["LF"],
                lines_hit=self.summary["LH"],
                branches_found=self.summary.get("BRF", 0),
                branches_hit=self.summary.get("BRH", 0),
                functions_found=self.summary.get("FNF", 0),
                functions_hit=self.summary.get("FNH", 0),
            )
        else:
            c = Counts(
                lines_found=len(self.lines),
                lines_hit=sum(1 for v in self.lines.values() if v > 0),
                branches_found=len(self.branches),
                branches_hit=sum(1 for v in self.branches if v > 0),
                functions_found=len(self.functions),
                functions_hit=sum(1 for v in self.functions.values() if v > 0),
            )
        if c.branches_found == 0 and self.branches:
            c.branches_found = len(self.branches)
            c.branches_hit = sum(1 for v in self.branches if v > 0)
        if c.functions_found == 0 and self.functions:
            c.functions_found = len(self.functions)
            c.functions_hit = sum(1 for v in self.functions.values() if v > 0)
        if c.lines_found == 0 and self.lines:
            c.lines_found = len(self.lines)
            c.lines_hit = sum(1 for v in self.lines.values() if v > 0)
        return c


def parse_lcov(path: Path) -> list[FileCounts]:
    files: list[FileCounts] = []
    current: FileCounts | None = None
    for raw in path.read_text(encoding="utf-8-sig", errors="replace").splitlines():
        line = raw.strip()
        if line.startswith("SF:"):
            current = FileCounts(path=line[3:])
        elif current is None:
            continue
        elif line == "end_of_record":
            files.append(current)
            current = None
        elif line.startswith("DA:"):
            parts = line[3:].split(",")
            if len(parts) >= 2:
                current.lines[int(parts[0])] = max(
                    current.lines.get(int(parts[0]), 0), int(parts[1])
                )
        elif line.startswith("BRDA:"):
            parts = line[5:].split(",")
            if len(parts) >= 4:
                taken = 0 if parts[3] in ("-", "") else int(parts[3])
                current.branches.append(taken)
        elif line.startswith("FN:"):
            parts = line[3:].split(",", 1)
            if len(parts) == 2:
                current.functions.setdefault(parts[1], 0)
        elif line.startswith("FNDA:"):
            parts = line[5:].split(",", 1)
            if len(parts) == 2:
                current.functions[parts[1]] = int(parts[0])
        elif line.startswith(("LF:", "LH:", "BRF:", "BRH:", "FNF:", "FNH:")):
            key, value = line.split(":", 1)
            current.summary[key] = int(value)
    if current is not None:
        files.append(current)
    return files


def crate_of(path: str) -> str:
    normalized = path.replace("\\", "/")
    match = re.search(r"(?:^|/)crates/([^/]+)/", normalized)
    if match:
        return match.group(1)
    match = re.search(r"(?:^|/)src/([^/]+)", normalized)
    return match.group(1) if match else "workspace"


def render(rows: list[tuple[str, Counts]], crypto: Counts) -> str:
    out = [
        "| Crate | Lines | Branches | Functions |",
        "|---|---:|---:|---:|",
    ]
    for crate, c in rows:
        out.append(
            f"| `{crate}` | {c.line:.2f}% ({c.lines_hit}/{c.lines_found}) "
            f"| {c.branch:.2f}% ({c.branches_hit}/{c.branches_found}) "
            f"| {c.function:.2f}% ({c.functions_hit}/{c.functions_found}) |"
        )
    out.append("")
    out.append(
        f"Crypto gate: line {crypto.line:.2f}% / branch {crypto.branch:.2f}% "
        f"({crypto.lines_hit}/{crypto.lines_found}, {crypto.branches_hit}/{crypto.branches_found})"
    )
    return "\n".join(out)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("lcov", type=Path)
    parser.add_argument("--global-line", type=float, default=92.0)
    parser.add_argument("--global-branch", type=float, default=88.0)
    parser.add_argument("--global-function", type=float, default=96.0)
    parser.add_argument("--crypto-line", type=float, default=96.0)
    parser.add_argument("--crypto-branch", type=float, default=92.0)
    args = parser.parse_args()

    if not args.lcov.exists():
        print(f"coverage: {args.lcov} does not exist", file=sys.stderr)
        return 1
    files = parse_lcov(args.lcov)
    if not files:
        print(f"coverage: no records in {args.lcov}", file=sys.stderr)
        return 1

    global_counts = Counts()
    crypto_counts = Counts()
    by_crate: dict[str, Counts] = {}
    for f in files:
        c = f.finish()
        if c.lines_found == 0:
            continue
        global_counts.add(c)
        crate = crate_of(f.path)
        by_crate.setdefault(crate, Counts()).add(c)
        if crate == "kostacon-crypto":
            crypto_counts.add(c)

    rows = sorted(by_crate.items())
    table = render(rows, crypto_counts)
    print(table)
    print()
    print(
        "GLOBAL: line {:.2f}% (>= {:.0f}), branch {:.2f}% (>= {:.0f}), function {:.2f}% (>= {:.0f})".format(
            global_counts.line,
            args.global_line,
            global_counts.branch,
            args.global_branch,
            global_counts.function,
            args.global_function,
        )
    )
    if "GITHUB_STEP_SUMMARY" in os.environ:
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as fh:
            fh.write("## KoStacon coverage\n\n")
            fh.write(table)
            fh.write("\n\n")
            fh.write(
                "Global: line {:.2f}%, branch {:.2f}%, function {:.2f}%\n".format(
                    global_counts.line,
                    global_counts.branch,
                    global_counts.function,
                )
            )

    failures = []
    if global_counts.line < args.global_line:
        failures.append(f"global line {global_counts.line:.2f}% < {args.global_line:.0f}%")
    if global_counts.branch < args.global_branch:
        failures.append(f"global branch {global_counts.branch:.2f}% < {args.global_branch:.0f}%")
    if global_counts.function < args.global_function:
        failures.append(
            f"global function {global_counts.function:.2f}% < {args.global_function:.0f}%"
        )
    if crypto_counts.lines_found == 0:
        failures.append("crypto crate has no coverage records")
    if crypto_counts.line < args.crypto_line:
        failures.append(f"crypto line {crypto_counts.line:.2f}% < {args.crypto_line:.0f}%")
    if crypto_counts.branch < args.crypto_branch:
        failures.append(f"crypto branch {crypto_counts.branch:.2f}% < {args.crypto_branch:.0f}%")

    if failures:
        print("COVERAGE GATE FAILED:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("COVERAGE GATE PASSED")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
