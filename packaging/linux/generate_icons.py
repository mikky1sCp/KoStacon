#!/usr/bin/env python3
"""Regenerate the committed KoStacon Wallet PNG icons (maintainer utility).

The design mirrors crates/kostacon-wallet-gui/src/assets/favicon.svg: a rounded
navy tile, emerald hexagon and dark K glyph. Builds do not need Pillow; the
resulting PNG files are committed under packaging/linux/icons/.
"""

from __future__ import annotations

import argparse
from pathlib import Path

from PIL import Image, ImageDraw

SIZES = (64, 128, 256, 512)
BACKGROUND = "#0f1b2d"
HEXAGON = "#34d399"
GLYPH = "#04221a"


def drawing(size: int) -> Image.Image:
    # Draw at 8x the source viewBox and downsample for clean, antialiased edges.
    scale = size * 8 // 64
    canvas = size * 8
    image = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle((0, 0, canvas - 1, canvas - 1), radius=16 * scale, fill=BACKGROUND)
    draw.polygon(
        [(x * scale, y * scale) for x, y in ((32, 8), (52, 19), (52, 45), (32, 56), (12, 45), (12, 19))],
        fill=HEXAGON,
    )
    draw.polygon(
        [
            (x * scale, y * scale)
            for x, y in (
                (24, 20), (24, 44), (29, 44), (29, 33), (39, 44), (46, 44),
                (34, 31), (45, 20), (38, 20), (29, 30), (29, 20),
            )
        ],
        fill=GLYPH,
    )
    return image.resize((size, size), Image.Resampling.LANCZOS)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path(__file__).resolve().parent / "icons",
        help="destination directory (default: packaging/linux/icons)",
    )
    args = parser.parse_args()
    args.out_dir.mkdir(parents=True, exist_ok=True)
    for size in SIZES:
        target = args.out_dir / f"kostacon-wallet-{size}.png"
        drawing(size).save(target, format="PNG", optimize=True)
        print(target)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
