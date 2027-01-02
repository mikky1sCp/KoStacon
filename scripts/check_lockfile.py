#!/usr/bin/env python3
"""Regression check for the reproducible-build fix, updated for v0.5.1.

The v0.3.0 tree had no Cargo.lock and pinned a yanked serde version, so a clean
offline build could not resolve. This check fails if the lockfile is missing,
if the workspace serde pin disagrees with the locked version, or if any
KoStacon workspace package is not at the expected software version.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main() -> int:
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    lock_path = ROOT / "Cargo.lock"
    if not lock_path.exists():
        print("lockfile check failed: Cargo.lock is missing", file=sys.stderr)
        return 1
    lock = lock_path.read_text(encoding="utf-8")

    version_match = re.search(r'^\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"', manifest, re.M)
    if not version_match:
        print("lockfile check failed: workspace.package.version not found", file=sys.stderr)
        return 1
    workspace_version = version_match.group(1)

    serde_match = re.search(r'^serde\s*=\s*\{\s*version\s*=\s*"=([^"]+)"', manifest, re.M)
    if not serde_match:
        print("lockfile check failed: exact serde pin not found", file=sys.stderr)
        return 1
    serde_pin = serde_match.group(1)
    serde_locked = re.search(
        r'^name = "serde"\nversion = "([^"]+)"', lock, re.M
    )
    if not serde_locked or serde_locked.group(1) != serde_pin:
        print(
            "lockfile check failed: serde pin/locked version mismatch "
            f"(pin={serde_pin}, lock={serde_locked.group(1) if serde_locked else 'missing'})",
            file=sys.stderr,
        )
        return 1

    for package in (
        "kostacon-crypto",
        "kostacon-core",
        "kostacon-storage",
        "kostacon-wallet",
        "kostacon-net",
        "kostacon-rpc",
        "kostacon-spv",
        "kostacon-node",
        "kostacon-test-utils",
        "kostacon-wallet-core",
        "kostacon-wallet-cli",
        "kostacon-wallet-tui",
        "kostacon-wallet-gui",
        "kostacon-devnet",
        "kostacon-testnet",
        "kostacon-audit",
        "kostacon-dist",
    ):
        found = re.search(
            rf'^name = "{re.escape(package)}"\nversion = "([^"]+)"', lock, re.M
        )
        if not found or found.group(1) != workspace_version:
            print(
                f"lockfile check failed: {package} lock version "
                f"{found.group(1) if found else 'missing'} != {workspace_version}",
                file=sys.stderr,
            )
            return 1
    print(
        f"lockfile OK: workspace {workspace_version}, serde {serde_pin}, "
        "all KoStacon packages locked"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
