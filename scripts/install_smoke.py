#!/usr/bin/env python3
"""End-to-end smoke test for install.sh / install.ps1 using a local release.

Serves a locally built release archive over loopback HTTP, signs SHA256SUMS
with an ephemeral test key, and runs the real installer script (via the
documented KOSTACON_RELEASE_PUBLIC_KEY override) to verify:

  * --dry-run does not install anything;
  * default install verifies signature + checksum and installs all components;
  * the installed launcher/release tool verify signatures;
  * re-running the installer is idempotent;
  * --component node|wallet|cli install only the selected tools;
  * a tampered archive (valid signature) is rejected on SHA-256 mismatch;
  * a tampered SHA256SUMS (invalid signature) is rejected;
  * a missing SHA256SUMS.minisig is rejected before installation.

It never touches the user PATH (passes --no-modify-path / -NoModifyPath) and
works in a temporary directory. Requires a built kostacon-release helper and
a packaged release archive. Windows PowerShell or pwsh is used for install.ps1.
"""

from __future__ import annotations

import argparse
import functools
import http.server
import os
import shutil
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

BINARIES = [
    "kostacon",
    "kostacon-release",
    "kostacond",
    "kostacon-node",
    "kostacon-wallet-gui",
    "kostacon-wallet-cli",
    "kostacon-wallet-tui",
    "kostacon-devnet",
    "kostacon-doctor",
    "kostacon-faucet",
    "kostacon-explorer",
    "kostacon-testnet-health",
]

COMPONENT_BINARIES = {
    "all": BINARIES,
    "node": ["kostacon", "kostacond", "kostacon-node", "kostacon-doctor"],
    "wallet": [
        "kostacon",
        "kostacon-wallet-gui",
        "kostacon-wallet-cli",
        "kostacon-wallet-tui",
        "kostacon-devnet",
        "kostacon-doctor",
    ],
    "cli": [
        "kostacon",
        "kostacon-wallet-cli",
        "kostacon-wallet-tui",
        "kostacon-devnet",
        "kostacon-doctor",
        "kostacon-faucet",
        "kostacon-explorer",
        "kostacon-testnet-health",
        "kostacon-release",
    ],
}


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format, *args):  # noqa: A002 - stdlib signature
        pass


def fail(message: str) -> None:
    raise SystemExit(f"install smoke FAILED: {message}")


def run_checked(cmd: list[str], cwd: Path, env: dict[str, str] | None = None) -> str:
    proc = subprocess.run(
        cmd,
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        fail(f"command failed ({proc.returncode}): {' '.join(map(str, cmd))}\n{proc.stdout}")
    return proc.stdout


def public_key_body(public_file: Path) -> str:
    lines = [line.strip() for line in public_file.read_text(encoding="utf-8").splitlines() if line.strip()]
    if len(lines) < 2 or not lines[1].startswith("RW"):
        fail(f"unexpected public key file contents: {public_file}")
    return lines[1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--installer", required=True, type=Path)
    parser.add_argument("--dist", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--tool", required=True, type=Path, help="kostacon-release binary")
    parser.add_argument("--work-dir", type=Path, help="parent directory for temporary files")
    args = parser.parse_args()

    installer = args.installer.resolve()
    if not installer.is_file():
        fail(f"installer not found: {installer}")
    tool = args.tool.resolve()
    if not tool.is_file():
        fail(f"kostacon-release tool not found: {tool}")
    dist = args.dist.resolve()
    version = args.version.lstrip("v")
    is_windows = os.name == "nt" or installer.suffix.lower() == ".ps1"
    is_ps1 = installer.suffix.lower() == ".ps1"
    exe = ".exe" if is_windows else ""

    archives = sorted(
        p
        for p in dist.iterdir()
        if p.name.startswith(f"kostacon-v{version}-")
        and (p.name.endswith(".tar.gz") or p.name.endswith(".zip"))
    )
    if len(archives) != 1:
        fail(f"expected exactly one release archive for v{version} in {dist}, found {[p.name for p in archives]}")
    archive = archives[0]
    sums_source = dist / "SHA256SUMS"
    if not sums_source.is_file():
        fail(f"missing {sums_source}")

    work_parent = args.work_dir
    if work_parent is not None:
        work_parent.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="kostacon-install-smoke-", dir=work_parent))
    server = None
    try:
        key = work / "test-release.key"
        pub_file = work / "test-release.pub"
        run_checked(
            [str(tool), "keygen", "--secret-out", str(key), "--public-out", str(pub_file), "--force"],
            cwd=work,
        )
        public_key = public_key_body(pub_file)

        serve_root = work / "serve"
        release_dir = serve_root / f"v{version}"
        release_dir.mkdir(parents=True)
        served_archive = release_dir / archive.name
        shutil.copy2(archive, served_archive)
        served_sums = release_dir / "SHA256SUMS"
        shutil.copy2(sums_source, served_sums)
        served_sig = release_dir / "SHA256SUMS.minisig"
        run_checked(
            [
                str(tool),
                "sign",
                "--key",
                str(key),
                "--signature",
                str(served_sig),
                str(served_sums),
            ],
            cwd=work,
        )

        handler = functools.partial(QuietHandler, directory=str(serve_root))
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        port = server.server_address[1]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        base_url = f"http://127.0.0.1:{port}"
        print(f"[smoke] serving {archive.name} at {base_url}")

        base_env = os.environ.copy()
        base_env["KOSTACON_RELEASE_PUBLIC_KEY"] = public_key
        # Keep any update-related user state isolated from this test.
        base_env["KOSTACON_HOME"] = str(work / "home")

        shell_cmd: list[str] = []
        if is_ps1:
            ps = shutil.which("pwsh") or shutil.which("powershell")
            if not ps:
                fail("PowerShell (pwsh or powershell) was not found")
            shell_cmd = [ps, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(installer)]
        else:
            sh = shutil.which("sh")
            if not sh:
                fail("sh was not found")
            shell_cmd = [sh, str(installer)]

        def installer_cmd(bin_dir: Path, component: str | None = None, dry_run: bool = False) -> list[str]:
            cmd = list(shell_cmd)
            if is_ps1:
                cmd += [
                    "-Version",
                    version,
                    "-BaseUrl",
                    base_url,
                    "-BinDir",
                    str(bin_dir),
                    "-NoModifyPath",
                ]
                if component:
                    cmd += ["-Component", component]
                if dry_run:
                    cmd += ["-DryRun"]
            else:
                cmd += [
                    "--version",
                    version,
                    "--base-url",
                    base_url,
                    "--bin-dir",
                    str(bin_dir),
                    "--no-modify-path",
                ]
                if component:
                    cmd += ["--component", component]
                if dry_run:
                    cmd += ["--dry-run"]
            return cmd

        def run_installer(
            bin_dir: Path,
            component: str | None = None,
            dry_run: bool = False,
            expect_success: bool = True,
            expect_text: list[str] | None = None,
        ) -> str:
            cmd = installer_cmd(bin_dir, component, dry_run)
            proc = subprocess.run(
                cmd,
                cwd=work,
                env=base_env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
            output = proc.stdout
            if expect_success and proc.returncode != 0:
                fail(f"installer failed ({proc.returncode}): {' '.join(cmd)}\n{output}")
            if not expect_success and proc.returncode == 0:
                fail(f"installer unexpectedly succeeded: {' '.join(cmd)}\n{output}")
            for needle in expect_text or []:
                if needle not in output:
                    fail(f"installer output did not contain {needle!r}:\n{output}")
            return output

        def present(bin_dir: Path) -> set[str]:
            if not bin_dir.is_dir():
                return set()
            return {p.name for p in bin_dir.iterdir() if p.is_file()}

        # 1. Dry run must not create/install files.
        dry_dir = work / "bin-dry"
        dry_out = run_installer(dry_dir, dry_run=True, expect_text=[version, archive.name])
        if present(dry_dir):
            fail(f"dry run installed files: {sorted(present(dry_dir))}")
        if "component" not in dry_out.lower():
            fail(f"dry run output lacked component information:\n{dry_out}")
        print("[smoke] dry-run OK")

        # 2. Full install.
        all_dir = work / "bin-all"
        run_installer(all_dir, component="all", expect_text=["minisign signature verified", "SHA-256 verified"])
        expected_all = {f"{name}{exe}" for name in COMPONENT_BINARIES["all"]}
        if present(all_dir) != expected_all:
            fail(f"full install files mismatch: got {sorted(present(all_dir))}, expected {sorted(expected_all)}")
        version_out = run_checked([str(all_dir / f"kostacon{exe}"), "--version"], cwd=work, env=base_env)
        for needle in (f"kostacon {version}", "protocol: 0.7.0", "audit: unaudited", "TESTNET"):
            if needle not in version_out:
                fail(f"installed kostacon --version missing {needle!r}:\n{version_out}")
        run_checked([str(all_dir / f"kostacon{exe}"), "--help"], cwd=work, env=base_env)
        run_checked([str(all_dir / f"kostacon-release{exe}"), "--version"], cwd=work, env=base_env)
        # Installed tools must verify the test signature with an explicit key.
        run_checked(
            [
                str(all_dir / f"kostacon{exe}"),
                "verify",
                str(served_sums),
                "--signature",
                str(served_sig),
                "--key",
                str(pub_file),
            ],
            cwd=work,
            env=base_env,
        )
        run_checked(
            [
                str(all_dir / f"kostacon-release{exe}"),
                "verify",
                "--key",
                str(pub_file),
                "--signature",
                str(served_sig),
                str(served_sums),
            ],
            cwd=work,
            env=base_env,
        )
        print("[smoke] full install + verification OK")

        # 3. Idempotent re-run.
        run_installer(all_dir, component="all")
        if present(all_dir) != expected_all:
            fail(f"re-run changed installed files: {sorted(present(all_dir))}")
        print("[smoke] idempotent re-run OK")

        # 4. Component selection.
        for component in ("node", "wallet", "cli"):
            comp_dir = work / f"bin-{component}"
            run_installer(comp_dir, component=component)
            expected = {f"{name}{exe}" for name in COMPONENT_BINARIES[component]}
            if present(comp_dir) != expected:
                fail(
                    f"component {component} files mismatch: got {sorted(present(comp_dir))}, "
                    f"expected {sorted(expected)}"
                )
            print(f"[smoke] component {component} OK")

        # 5. Tampered archive with valid signature -> checksum rejection.
        good_archive_bytes = served_archive.read_bytes()
        served_archive.write_bytes(good_archive_bytes + b"\0tampered")
        tamper_dir = work / "bin-tamper-archive"
        run_installer(tamper_dir, expect_success=False, expect_text=["SHA-256 mismatch"])
        if present(tamper_dir):
            fail(f"tampered archive was installed: {sorted(present(tamper_dir))}")
        served_archive.write_bytes(good_archive_bytes)
        print("[smoke] tampered archive rejected OK")

        # 6. Tampered SHA256SUMS (signature mismatch) -> signature rejection.
        good_sums_bytes = served_sums.read_bytes()
        served_sums.write_bytes(good_sums_bytes.replace(b"\n", b"\n# tampered\n", 1))
        badsums_dir = work / "bin-badsums"
        run_installer(badsums_dir, expect_success=False)
        if present(badsums_dir):
            fail(f"installer accepted a tampered SHA256SUMS and installed: {sorted(present(badsums_dir))}")
        served_sums.write_bytes(good_sums_bytes)
        print("[smoke] tampered SHA256SUMS rejected OK")

        # 7. Missing signature -> fail closed before installation.
        served_sig.unlink()
        nosig_dir = work / "bin-nosig"
        run_installer(nosig_dir, expect_success=False)
        if present(nosig_dir):
            fail(f"installer succeeded without a signature: {sorted(present(nosig_dir))}")
        print("[smoke] missing signature rejected OK")

        print(f"install smoke OK: {installer.name} v{version} ({archive.name})")
        return 0
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()
        if not os.environ.get("KOSTACON_KEEP_SMOKE"):
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
