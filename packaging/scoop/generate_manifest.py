#!/usr/bin/env python3
"""Generate a Scoop manifest for the KoStacon Windows release zip.

The SHA-256 comes from the release's SHA256SUMS and must match the exact x64
MSVC zip asset. No checksum is baked into this repository. Publishing to a
Scoop bucket is a separate external step requiring a GitHub account/token.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tempfile
from pathlib import Path

REPO = "mikky1sCp/KoStacon"
WINDOWS_TARGET = "x86_64-pc-windows-msvc"
CHECKSUM_LINE = re.compile(r"^([0-9A-Fa-f]{64})[ \t]+\*?(.+)$")
VERSION_RE = re.compile(r"^[0-9]+(?:\.[0-9]+){1,3}$")
MANIFEST_NAME_RE = re.compile(r"^[a-z0-9][a-z0-9._-]*$")


def fail(message: str) -> None:
    raise SystemExit(f"error: {message}")


def parse_checksums(path: Path, asset: str) -> str:
    try:
        text = path.read_text(encoding="utf-8-sig")
    except OSError as exc:
        fail(f"cannot read checksum file {path}: {exc}")
    if not text.strip():
        fail(f"checksum file {path} is empty")

    seen: dict[str, str] = {}
    for line_number, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        match = CHECKSUM_LINE.fullmatch(line)
        if not match:
            fail(f"{path}:{line_number}: expected '<64 hex digits>  <filename>'")
        digest, filename = match.group(1).lower(), match.group(2).strip()
        previous = seen.get(filename)
        if previous is not None and previous != digest:
            fail(f"{path}:{line_number}: conflicting SHA-256 entries for {filename}")
        seen[filename] = digest

    if asset not in seen:
        fail(f"{path} has no checksum for required asset {asset}")
    if set(seen[asset]) == {"0"}:
        fail(f"{path}: refusing the all-zero placeholder digest for {asset}")
    return seen[asset]


def atomic_write(path: Path, content: str) -> None:
    with tempfile.NamedTemporaryFile(
        mode="w", encoding="utf-8", newline="\n", prefix=f".{path.name}.", suffix=".tmp", dir=path.parent, delete=False
    ) as handle:
        temporary = Path(handle.name)
        handle.write(content)
    try:
        os.replace(temporary, path)
    except BaseException:
        temporary.unlink(missing_ok=True)
        raise


def render(version: str, digest: str) -> dict[str, object]:
    repository_url = f"https://github.com/{REPO}"
    asset = f"kostacon-v{version}-{WINDOWS_TARGET}.zip"
    return {
        "version": version,
        "description": "KoStacon testnet full node and wallet (unaudited; coins have no real value).",
        "homepage": repository_url,
        "license": "Apache-2.0",
        "notes": "TESTNET ONLY and unaudited. The kostacon shim opens the local wallet GUI and dispatches node, wallet, devnet, doctor and verification commands.",
        "architecture": {
            "64bit": {
                "url": f"https://github.com/{REPO}/releases/download/v{version}/{asset}",
                "hash": digest,
                "bin": [["kostacon.exe", "kostacon"]],
            }
        },
        "checkver": {"github": repository_url},
        "autoupdate": {
            "architecture": {
                "64bit": {
                    "url": "https://github.com/{repo}/releases/download/v$version/kostacon-v$version-{target}.zip".format(
                        repo=REPO, target=WINDOWS_TARGET
                    )
                }
            }
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--version", required=True, help="release version, for example 0.8.0")
    parser.add_argument("--checksums", required=True, type=Path, help="release SHA256SUMS file")
    parser.add_argument("--out-dir", required=True, type=Path, help="directory for the generated JSON manifest")
    parser.add_argument("--manifest-name", default="kostacon", help="output basename without .json (default: kostacon)")
    args = parser.parse_args()

    if not VERSION_RE.fullmatch(args.version):
        fail("--version must contain two to four dot-separated numeric components, for example 0.8.0")
    if not MANIFEST_NAME_RE.fullmatch(args.manifest_name):
        fail("--manifest-name must be a lower-case file basename containing only letters, digits, '.', '_' or '-'")

    asset = f"kostacon-v{args.version}-{WINDOWS_TARGET}.zip"
    digest = parse_checksums(args.checksums, asset)
    manifest = render(args.version, digest)
    content = json.dumps(manifest, indent=2, ensure_ascii=False) + "\n"

    try:
        args.out_dir.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        fail(f"cannot create output directory {args.out_dir}: {exc}")
    if not args.out_dir.is_dir():
        fail(f"output path {args.out_dir} is not a directory")
    target = args.out_dir / f"{args.manifest_name}.json"
    try:
        atomic_write(target, content)
    except OSError as exc:
        fail(f"cannot write {target}: {exc}")

    print(target)
    print(f"SHA-256 for {asset}: {digest.upper()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
