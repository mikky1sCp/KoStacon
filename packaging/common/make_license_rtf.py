#!/usr/bin/env python3
"""Render the repository LICENSE into an RTF file for the Windows installer.

The WiX UI license dialog reads ``WixUILicenseRtf``.  The root LICENSE is the
canonical license text, so it is embedded verbatim, preceded by a short
testnet/audit warning that every KoStacon installer should show.

Usage (from the repository root):

    python packaging/common/make_license_rtf.py
    python packaging/common/make_license_rtf.py --license LICENSE --out packaging/windows/License.rtf
"""

from __future__ import annotations

import argparse
from pathlib import Path


ROOT_DEFAULT = Path(__file__).resolve().parents[2]


def rtf_escape(text: str) -> str:
    out: list[str] = []
    for ch in text:
        code = ord(ch)
        if ch in "\\{}":
            out.append("\\" + ch)
        elif ch == "\t":
            out.append("\\tab ")
        elif 32 <= code < 127:
            out.append(ch)
        elif code <= 0xFFFF:
            out.append(f"\\u{code if code < 32768 else code - 65536}?")
        else:
            # RTF \u escapes are 16-bit; encode astral characters as UTF-16
            # surrogate pairs.
            code -= 0x10000
            for unit in (0xD800 + (code >> 10), 0xDC00 + (code & 0x3FF)):
                out.append(f"\\u{unit - 65536}?")
    return "".join(out)


def paragraph(text: str, *, bold: bool = False, size: int = 16) -> str:
    weight = "\\b " if bold else ""
    return f"\\pard\\f0\\fs{size}\\sl240\\slmult1 {weight}{rtf_escape(text)}\\b0\\par\n"


def render_license(license_text: str, version: str) -> str:
    lines = [
        "{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0\\fmodern\\fcharset0 Courier New;}}\\viewkind4\\uc1",
        paragraph(f"KoStacon v{version} - Software License"),
        paragraph("UNAUDITED TESTNET ONLY - NOT FOR REAL FUNDS. Testnet coins have no value."),
        paragraph("KoStacon is distributed under the license below. The same text ships as LICENSE in the release archive and in the source tree."),
        paragraph(""),
    ]
    for line in license_text.replace("\r\n", "\n").replace("\r", "\n").split("\n"):
        lines.append(paragraph(line))
    lines.append("}")
    return "".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--license", default=str(ROOT_DEFAULT / "LICENSE"), help="source license text (default: repository LICENSE)")
    parser.add_argument("--out", default=str(ROOT_DEFAULT / "packaging" / "windows" / "License.rtf"), help="RTF output path")
    parser.add_argument("--version", default="0.8.0", help="version shown in the heading")
    args = parser.parse_args()

    license_path = Path(args.license)
    if not license_path.is_file():
        raise SystemExit(f"license text not found: {license_path}")
    text = license_path.read_text(encoding="utf-8")
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(render_license(text, args.version), encoding="ascii")
    print(f"wrote {out} ({out.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
