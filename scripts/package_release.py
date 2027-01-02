#!/usr/bin/env python3
"""Package a KoStacon release archive and SHA256SUMS for one target.

The release contains:
  kostacon / kostacon.exe              unified launcher and updater
  kostacon-release / .exe              local signature verification/signing helper
  kostacond / kostacond.exe            node daemon
  kostacon-node / kostacon-node.exe    alias of the node daemon
  kostacon-wallet-cli / .exe
  kostacon-wallet-tui / .exe
  kostacon-wallet-gui / .exe
  kostacon-devnet / .exe               one-command local devnet + faucet
  kostacon-doctor / .exe               diagnostics
  kostacon-faucet / .exe               testnet faucet service
  kostacon-explorer / .exe             testnet read-only explorer
  kostacon-testnet-health / .exe       testnet seed health probe
  README.md, QUICKSTART.md, USER_GUIDE.md, FAQ.md, SECURITY.md,
  TROUBLESHOOTING.md, BUG_BOUNTY.md, PROTOCOL_FREEZE.md, LICENSE
  install.sh (Unix) and install.ps1 + install.bat (Windows)

Usage:
  python3 scripts/package_release.py --target x86_64-unknown-linux-gnu \
      --bin-dir target/x86_64-unknown-linux-gnu/release --out dist
  python3 scripts/package_release.py --skip-build --target ... --bin-dir ...

When --skip-build is not passed, cargo builds the release binaries for the
current host target (cross compilation requires a toolchain already configured
for --target).
"""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BINS = [
    "kostacon",
    "kostacon-release",
    "kostacond",
    "kostacon-wallet-cli",
    "kostacon-wallet-tui",
    "kostacon-wallet-gui",
    "kostacon-devnet",
    "kostacon-doctor",
    "kostacon-faucet",
    "kostacon-explorer",
    "kostacon-testnet-health",
]
DOCS = [
    "README.md",
    "QUICKSTART.md",
    "USER_GUIDE.md",
    "FAQ.md",
    "SECURITY.md",
    "TROUBLESHOOTING.md",
    "BUG_BOUNTY.md",
    "PROTOCOL_FREEZE.md",
    "LICENSE",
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


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def build_binaries(target: str) -> None:
    # `--bin kostacond` restricts the whole invocation to that one binary, so
    # the node must be built separately from the devnet and wallet binaries.
    commands = [
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--target",
            target,
            "-p",
            "kostacon-node",
            "--bin",
            "kostacond",
        ],
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--target",
            target,
            "-p",
            "kostacon-dist",
            "--bin",
            "kostacon",
            "--bin",
            "kostacon-release",
        ],
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--target",
            target,
            "-p",
            "kostacon-devnet",
            "-p",
            "kostacon-wallet-cli",
            "-p",
            "kostacon-wallet-tui",
            "-p",
            "kostacon-wallet-gui",
            "-p",
            "kostacon-testnet",
        ],
    ]
    for cmd in commands:
        print("+", " ".join(cmd))
        subprocess.run(cmd, cwd=ROOT, check=True)


def stage_files(stage: Path, target: str, bin_dir: Path, version: str) -> list[str]:
    is_windows = "windows" in target
    exe = ".exe" if is_windows else ""
    for name in BINS:
        src = bin_dir / f"{name}{exe}"
        if not src.is_file():
            raise SystemExit(f"missing built binary: {src}")
        dst = stage / f"{name}{exe}"
        shutil.copy2(src, dst)
        if not is_windows:
            os.chmod(dst, 0o755)
    # Stable convenience alias for the node artifact name.
    node_alias = stage / f"kostacon-node{exe}"
    shutil.copy2(stage / f"kostacond{exe}", node_alias)

    for doc in DOCS:
        src = ROOT / doc
        if src.is_file():
            shutil.copy2(src, stage / doc)

    if is_windows:
        for name in ("install.ps1", "install.bat"):
            src = ROOT / name
            if src.is_file():
                shutil.copy2(src, stage / name)
    else:
        src = ROOT / "install.sh"
        if src.is_file():
            dst = stage / "install.sh"
            shutil.copy2(src, dst)
            os.chmod(dst, 0o755)

    # A short release metadata file makes archives self-describing offline.
    (stage / "RELEASE.txt").write_text(
        f"KoStacon v{version}\n"
        f"target: {target}\n"
        f"UNAUDITED TESTNET ONLY - not for real funds. Coins have no value.\n"
        f"Verify the archive against SHA256SUMS.\n"
        f"Checksums are SHA-256. Release archives are signed with minisign; verify "
        f"SHA256SUMS.minisig with keys/release-key.pub before trusting SHA256SUMS.\n"
        f"Install: install.sh (Unix) or install.ps1 / install.bat (Windows).\n"
        f"Next step: kostacon-devnet up && kostacon-doctor\n",
        encoding="utf-8",
    )
    return sorted(p.name for p in stage.iterdir())


def make_archive(stage: Path, out: Path, target: str, version: str) -> Path:
    is_windows = "windows" in target
    if is_windows:
        archive = out / f"kostacon-v{version}-{target}.zip"
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            for path in sorted(stage.iterdir()):
                info = zipfile.ZipInfo(path.name)
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = 0o644 << 16
                zf.writestr(info, path.read_bytes())
    else:
        archive = out / f"kostacon-v{version}-{target}.tar.gz"
        with tarfile.open(archive, "w:gz") as tf:
            for path in sorted(stage.iterdir()):
                tf.add(path, arcname=path.name)
    return archive


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True)
    parser.add_argument("--bin-dir")
    parser.add_argument("--out", default="dist")
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--version")
    args = parser.parse_args()

    version = args.version or workspace_version()
    target = args.target
    if not args.skip_build:
        build_binaries(target)
    if args.bin_dir:
        bin_dir = Path(args.bin_dir)
        if not bin_dir.is_absolute():
            bin_dir = ROOT / bin_dir
    else:
        bin_dir = ROOT / "target" / target / "release"
    if not bin_dir.is_dir():
        raise SystemExit(f"binary directory not found: {bin_dir}")

    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    out.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="kostacon-release-") as tmp:
        stage = Path(tmp)
        files = stage_files(stage, target, bin_dir, version)
        archive = make_archive(stage, out, target, version)
        digest = sha256_file(archive)
        sum_file = out / "SHA256SUMS"
        existing = []
        if sum_file.exists():
            existing = [
                line
                for line in sum_file.read_text(encoding="utf-8").splitlines()
                if line and not line.endswith(f"  {archive.name}") and not line.endswith(f" *{archive.name}")
            ]
        existing.append(f"{digest}  {archive.name}")
        sum_file.write_text("\n".join(existing) + "\n", encoding="utf-8")
        print(f"Archive: {archive}")
        print(f"SHA-256: {digest}")
        print(f"Files: {', '.join(files)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
