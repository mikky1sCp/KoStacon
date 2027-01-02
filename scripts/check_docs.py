#!/usr/bin/env python3
"""Documentation link checker for KoStacon.

Checks that required user-facing files exist and that every local Markdown link
or image reference in those files (and optionally docs/*.md) resolves to an
existing file. External http(s), mailto and pure anchor links are skipped.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent

REQUIRED = [
    "README.md",
    "QUICKSTART.md",
    "USER_GUIDE.md",
    "FAQ.md",
    "SECURITY.md",
    "TROUBLESHOOTING.md",
    "RELEASE_NOTES_TEMPLATE.md",
    "CHANGELOG.md",
    "keys/release-key.pub",
    "BENCHMARKS.md",
    "PRIVACY_ANALYSIS.md",
    "BUG_BOUNTY.md",
    "PROTOCOL_FREEZE.md",
    "docs/SPEC.md",
    "docs/THREAT_MODEL.md",
    "docs/INVARIANTS.md",
    "docs/TRACEABILITY.md",
    "docs/AUDIT_PACKAGE.md",
    "docs/AUDIT_REPORT.md",
    "docs/FORMAL_VERIFICATION.md",
    "docs/BUG_BOUNTY.md",
    "docs/PROTOCOL_FREEZE.md",
    "docs/TESTNET.md",
    "docs/TEST_PLAN.md",
    "docs/BENCHMARKS.md",
    "docs/PRIVACY_ANALYSIS.md",
    "docs/MIGRATION.md",
    "docs/HARDWARE_WALLET.md",
    "docs/VERIFY_RELEASES.md",
    "website/index.html",
    "website/status.html",
    "website/README.md",
    "install.sh",
    "install.ps1",
    "install.bat",
    "docker-compose.yml",
    "docker-compose.testnet.yml",
    "docker/Dockerfile.node",
    "docker/Dockerfile.wallet",
    "docker/Dockerfile.testnet",
    ".github/workflows/ci.yml",
    ".github/workflows/release.yml",
    ".github/workflows/pages.yml",
]

LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
REF_RE = re.compile(r"^\s*\[[^\]]+\]:\s*(\S+)", re.M)


def check_file(path: Path) -> list[str]:
    errors: list[str] = []
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        errors.append(f"{path.relative_to(ROOT)}: not valid UTF-8")
        return errors
    targets: list[str] = []
    # Ignore fenced code blocks: snippets such as PowerShell type literals
    # (`[IO.File]::WriteAllBytes(...)`) can look like reference-style links.
    in_fence = False
    fence = ""
    for line in text.splitlines():
        stripped = line.lstrip()
        marker = stripped[:3]
        if marker in ("```", "~~~"):
            if not in_fence:
                in_fence = True
                fence = marker
            elif stripped.startswith(fence):
                in_fence = False
            continue
        if in_fence:
            continue
        for match in LINK_RE.finditer(line):
            targets.append(match.group(1))
        match = REF_RE.match(line)
        if match:
            targets.append(match.group(1))
    for raw in targets:
        if not raw or raw.startswith(("#", "http://", "https://", "mailto:", "tel:", "data:")):
            continue
        target = raw.split("#", 1)[0]
        if not target:
            continue
        target = unquote(target).replace("\\", "/")
        if target.startswith("/"):
            errors.append(f"{path.relative_to(ROOT)}: absolute local link not allowed: {raw}")
            continue
        resolved = (path.parent / target).resolve()
        try:
            resolved.relative_to(ROOT.resolve())
        except ValueError:
            errors.append(f"{path.relative_to(ROOT)}: link escapes repository: {raw}")
            continue
        if not resolved.exists():
            errors.append(f"{path.relative_to(ROOT)}: broken link: {raw}")
    return errors


def main() -> int:
    errors: list[str] = []
    for rel in REQUIRED:
        if not (ROOT / rel).is_file():
            errors.append(f"required file is missing: {rel}")

    files = [
        ROOT / name
        for name in (
            "README.md",
            "QUICKSTART.md",
            "USER_GUIDE.md",
            "FAQ.md",
            "SECURITY.md",
            "TROUBLESHOOTING.md",
            "RELEASE_NOTES_TEMPLATE.md",
            "CHANGELOG.md",
            "website/README.md",
            "packaging/linux/README.md",
            "packaging/windows/README.md",
            "packaging/macos/README.md",
            "packaging/winget/README.md",
            "packaging/scoop/README.md",
        )
        if (ROOT / name).is_file()
    ]
    # Check the docs directory as well, excluding historical archived READMEs
    # that intentionally reference removed files.
    docs_dir = ROOT / "docs"
    if docs_dir.is_dir():
        for path in sorted(docs_dir.glob("*.md")):
            if path.name.startswith("README_v"):
                continue
            files.append(path)

    for path in files:
        errors.extend(check_file(path))

    if errors:
        print("documentation check failed:", file=sys.stderr)
        for error in errors:
            print(f"  - {error}", file=sys.stderr)
        return 1
    print(f"documentation OK: {len(files)} files checked, all required files and local links present")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
