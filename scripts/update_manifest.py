#!/usr/bin/env python3
"""Build (and optionally sign) the KoStacon update manifest from release archives.

The signed manifest lists individual binaries, their SHA-256 and size, and a
download URL for each per-target per-binary asset. The release workflow copies
the per-binary assets produced with ``--upload-dir`` next to the archives so the
URLs resolve from GitHub Releases (and from ``releases/latest/download`` for the
manifest itself).

Usage:
  python3 scripts/update_manifest.py --dist dist --version 0.8.0 \
      --base-url https://github.com/mikky1sCp/KoStacon/releases/download \
      --upload-dir dist/update-assets --out dist/update-manifest.json \
      --signing-key release.key --release-tool target/release/kostacon-release
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import subprocess
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# component values follow crates/kostacon-dist/src/manifest.rs
BIN_COMPONENTS = {
    "kostacon": "all",
    "kostacond": "node",
    "kostacon-node": "node",
    "kostacon-doctor": "node",
    "kostacon-wallet-gui": "wallet",
    "kostacon-wallet-cli": "wallet",
    "kostacon-wallet-tui": "wallet",
    "kostacon-devnet": "wallet",
    "kostacon-faucet": "cli",
    "kostacon-explorer": "cli",
    "kostacon-testnet-health": "cli",
    "kostacon-release": "cli",
}
TARGETS = [
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
]


def workspace_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    in_section = False
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("["):
            in_section = s == "[workspace.package]"
            continue
        if in_section and s.startswith("version"):
            return s.split("=", 1)[1].strip().strip('"')
    raise SystemExit("workspace.package.version not found")


def archive_members(path: Path) -> dict[str, bytes]:
    """Return {plain file name: bytes} for top-level files in an archive."""
    out: dict[str, bytes] = {}
    name = path.name
    if name.endswith(".zip"):
        with zipfile.ZipFile(path) as zf:
            for info in zf.infolist():
                if info.is_dir():
                    continue
                base = Path(info.filename).name
                out[base] = zf.read(info)
        return out
    with tarfile.open(path, "r:gz") as tf:
        for member in tf.getmembers():
            if not member.isfile():
                continue
            base = Path(member.name).name
            handle = tf.extractfile(member)
            if handle is not None:
                out[base] = handle.read()
    return out


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def find_archives(dist: Path, version: str) -> dict[str, Path]:
    found: dict[str, Path] = {}
    for target in TARGETS:
        for suffix in (".tar.gz", ".zip"):
            candidate = dist / f"kostacon-v{version}-{target}{suffix}"
            if candidate.is_file():
                found[target] = candidate
                break
    if not found:
        raise SystemExit(f"no release archives for version {version} found in {dist}")
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist", default="dist")
    parser.add_argument("--out", default="dist/update-manifest.json")
    parser.add_argument("--upload-dir", help="Directory to receive per-binary release assets")
    parser.add_argument("--version")
    parser.add_argument(
        "--base-url",
        default="https://github.com/mikky1sCp/KoStacon/releases/download",
    )
    parser.add_argument("--channel", default="stable", choices=["stable", "beta"])
    parser.add_argument("--protocol-version", default="0.7.0")
    parser.add_argument("--min-compatible-version", default="0.7.0")
    parser.add_argument("--published-at")
    parser.add_argument("--notes-url")
    parser.add_argument("--signing-key", help="Path to the 64-hex-char Ed25519 seed file")
    parser.add_argument(
        "--release-tool",
        default=str(ROOT / "target" / "release" / "kostacon-release"),
    )
    parser.add_argument("--signature", help="Output path for the detached .minisig")
    args = parser.parse_args()

    dist = Path(args.dist)
    if not dist.is_absolute():
        dist = ROOT / dist
    version = args.version or workspace_version()
    published_at = args.published_at or dt.datetime.now(dt.timezone.utc).strftime(
        "%Y-%m-%dT%H:%M:%SZ"
    )
    base_url = args.base_url.rstrip("/")
    archives = find_archives(dist, version)

    upload_dir = None
    if args.upload_dir:
        upload_dir = Path(args.upload_dir)
        if not upload_dir.is_absolute():
            upload_dir = ROOT / upload_dir
        upload_dir.mkdir(parents=True, exist_ok=True)

    artifacts = []
    for target in sorted(archives):
        members = archive_members(archives[target])
        if "kostacon" not in members and "kostacon.exe" not in members:
            raise SystemExit(f"{archives[target].name}: missing kostacon launcher")
        if "kostacond" not in members and "kostacond.exe" not in members:
            raise SystemExit(f"{archives[target].name}: missing kostacond node binary")
        for member_name in sorted(members):
            base = member_name[:-4] if member_name.endswith(".exe") else member_name
            component = BIN_COMPONENTS.get(base)
            if component is None:
                continue
            data = members[member_name]
            asset_name = f"kostacon-v{version}-{target}-{member_name}"
            if upload_dir is not None:
                (upload_dir / asset_name).write_bytes(data)
            artifacts.append(
                {
                    "component": component,
                    "target": target,
                    "binary": member_name,
                    "url": f"{base_url}/v{version}/{asset_name}",
                    "sha256": sha256_bytes(data),
                    "size": len(data),
                }
            )

    artifacts.sort(key=lambda item: (item["target"], item["binary"]))
    manifest = {
        "schema": 1,
        "version": version,
        "channel": args.channel,
        "protocol_version": args.protocol_version,
        "min_compatible_version": args.min_compatible_version,
        "published_at": published_at,
        "notes_url": args.notes_url,
        "artifacts": artifacts,
    }
    # Removing a null key keeps the manifest tidy; serde treats notes_url as optional.
    if manifest["notes_url"] is None:
        del manifest["notes_url"]

    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"manifest: {out} ({len(artifacts)} artifacts across {len(archives)} targets)")

    if args.signing_key:
        tool = Path(args.release_tool)
        if not tool.is_absolute():
            tool = ROOT / tool
        if not tool.is_file():
            raise SystemExit(
                f"release signing tool not found: {tool} (build with: cargo build --release -p kostacon-dist --bin kostacon-release)"
            )
        sig = Path(args.signature) if args.signature else out.with_name(out.name + ".minisig")
        if not sig.is_absolute():
            sig = ROOT / sig
        subprocess.run(
            [
                str(tool),
                "sign",
                "--key",
                str(Path(args.signing_key).resolve()),
                "--signature",
                str(sig),
                "--comment",
                f"timestamp:{int(dt.datetime.now(dt.timezone.utc).timestamp())}\tfile:{out.name}\tv{version}",
                str(out),
            ],
            check=True,
        )
        print(f"signature: {sig}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
