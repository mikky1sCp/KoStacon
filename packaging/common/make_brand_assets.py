#!/usr/bin/env python3
"""Generate the KoStacon brand assets used by the native installers.

The mark is derived from the wallet GUI favicon
(``crates/kostacon-wallet-gui/src/assets/favicon.svg``): a dark navy rounded
tile, a mint hexagon and a dark "K" cut-out.  The checked-in outputs live in
``packaging/common/assets`` so release builds do not need Pillow.

Usage (from the repository root, requires Pillow):

    python packaging/common/make_brand_assets.py

Outputs:
    assets/kostacon-1024.png   master icon (RGBA)
    assets/kostacon.ico        Windows icon (16..256 px)
    assets/kostacon.icns       macOS icon (PNG-based ICNS entries)
    assets/wix-banner.bmp      WiX WixUIBannerBmp   (493x58, 24-bit)
    assets/wix-dialog.bmp      WiX WixUIDialogBmp   (493x312, 24-bit)
"""

from __future__ import annotations

import io
import struct
import sys
from pathlib import Path

try:
    from PIL import Image, ImageDraw, ImageFont
except ImportError:  # pragma: no cover - maintainer tool only
    sys.exit("Pillow is required: python -m pip install Pillow")


HERE = Path(__file__).resolve().parent
ASSETS = HERE / "assets"

NAVY = (15, 27, 45, 255)
NAVY_DEEP = (10, 19, 34, 255)
MINT = (52, 211, 153, 255)
MINT_DIM = (37, 150, 112, 255)
K_DARK = (4, 34, 26, 255)
WHITE = (255, 255, 255, 255)


def _font(size: int, bold: bool = True) -> ImageFont.FreeTypeFont:
    candidates = [
        "C:/Windows/Fonts/seguisb.ttf" if bold else "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/segoeuib.ttf" if bold else "C:/Windows/Fonts/segoeui.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf" if bold else "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/Library/Fonts/Arial Bold.ttf" if bold else "/Library/Fonts/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf" if bold else "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf" if bold else "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    ]
    for name in candidates:
        try:
            return ImageFont.truetype(name, size)
        except OSError:
            continue
    try:
        return ImageFont.load_default(size=size)  # Pillow >= 10.1
    except TypeError:  # pragma: no cover - very old Pillow
        return ImageFont.load_default()


def _hex_points(cx: float, cy: float, radius: float) -> list[tuple[float, float]]:
    """Pointy-top hexagon, matching the favicon orientation."""
    import math

    return [
        (cx + radius * math.cos(math.radians(-90 + 60 * i)),
         cy + radius * math.sin(math.radians(-90 + 60 * i)))
        for i in range(6)
    ]


def _draw_mark(draw: ImageDraw.ImageDraw, cx: float, cy: float, radius: float,
               hex_fill=MINT, k_fill=K_DARK) -> None:
    """Draw the hexagon + K mark (no tile) centred on (cx, cy)."""
    draw.polygon(_hex_points(cx, cy, radius), fill=hex_fill)
    r = radius
    # Vertical stem.
    draw.rectangle([cx - 0.34 * r, cy - 0.52 * r, cx - 0.16 * r, cy + 0.52 * r], fill=k_fill)
    # Upper and lower diagonal arms.
    draw.polygon([
        (cx - 0.16 * r, cy + 0.06 * r),
        (cx + 0.12 * r, cy - 0.52 * r),
        (cx + 0.38 * r, cy - 0.52 * r),
        (cx - 0.16 * r, cy + 0.30 * r),
    ], fill=k_fill)
    draw.polygon([
        (cx - 0.16 * r, cy - 0.06 * r),
        (cx + 0.12 * r, cy + 0.52 * r),
        (cx + 0.38 * r, cy + 0.52 * r),
        (cx - 0.16 * r, cy - 0.30 * r),
    ], fill=k_fill)


def make_app_icon() -> Image.Image:
    """1024x1024 RGBA master icon, drawn at 2x and downsampled."""
    scale = 2
    size = 1024 * scale
    tile = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(tile)
    margin = 48 * scale
    d.rounded_rectangle([margin, margin, size - margin, size - margin],
                        radius=220 * scale, fill=NAVY)
    # Soft vertical sheen so small sizes still read as a tile.
    sheen = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    sd = ImageDraw.Draw(sheen)
    sd.rounded_rectangle([margin, margin, size - margin, int(size * 0.56)],
                         radius=220 * scale, fill=(255, 255, 255, 10))
    tile = Image.alpha_composite(tile, sheen)
    d = ImageDraw.Draw(tile)
    d.rounded_rectangle([margin + 10 * scale, margin + 10 * scale, size - margin - 10 * scale, size - margin - 10 * scale],
                        radius=210 * scale, outline=(52, 211, 153, 70), width=4 * scale)
    _draw_mark(d, size / 2, size / 2, 318 * scale)
    return tile.resize((1024, 1024), Image.LANCZOS)


def write_ico(master: Image.Image, path: Path) -> None:
    master.save(path, format="ICO",
                sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])


def write_icns(master: Image.Image, path: Path) -> None:
    """Write a PNG-based ICNS container (supported by macOS 10.7+).

    Pillow's ICNS writer shells out to ``iconutil`` and only works on macOS;
    building the container directly keeps this script usable on any maintainer
    machine.  Entries cover 16..1024 px including the @2x variants.
    """
    entries = [
        ("icp4", 16), ("icp5", 32), ("icp6", 64),
        ("ic07", 128), ("ic08", 256), ("ic09", 512), ("ic10", 1024),
        ("ic11", 32), ("ic12", 64), ("ic13", 256), ("ic14", 512),
    ]
    chunks: list[bytes] = []
    for kind, size in entries:
        buf = io.BytesIO()
        master.resize((size, size), Image.LANCZOS).save(buf, format="PNG", optimize=True)
        data = buf.getvalue()
        chunks.append(kind.encode("ascii") + struct.pack(">I", len(data) + 8) + data)
    body = b"".join(chunks)
    path.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)


def _vertical_gradient(width: int, height: int, top: tuple[int, int, int], bottom: tuple[int, int, int]) -> Image.Image:
    img = Image.new("RGB", (width, height))
    px = img.load()
    for y in range(height):
        t = y / max(height - 1, 1)
        colour = tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        for x in range(width):
            px[x, y] = colour
    return img


def _draw_text_centered(draw: ImageDraw.ImageDraw, cx: float, cy: float, text: str,
                        font: ImageFont.FreeTypeFont, fill) -> None:
    box = draw.textbbox((0, 0), text, font=font)
    draw.text((cx - (box[0] + box[2]) / 2, cy - (box[1] + box[3]) / 2), text, font=font, fill=fill)


def _faint_hex_pattern(draw: ImageDraw.ImageDraw, width: int, height: int, colour, step: int = 74) -> None:
    """Subtle honeycomb outlines on the right side of a dialog background."""
    for row, cy in enumerate(range(-20, height + 40, step)):
        for cx in range(int(width * 0.42) + (row % 2) * (step // 2), width + step, step):
            pts = _hex_points(cx, cy, 27)
            draw.line(pts + [pts[0]], fill=colour, width=2)


def make_banner() -> Image.Image:
    """WixUIBannerBmp: 493x58. Title text overlays the left ~300 px, so the
    brand pill lives on the right and the left stays a light, clean gradient."""
    ss = 2
    w, h = 493 * ss, 58 * ss
    img = _vertical_gradient(w, h, (247, 251, 249), (226, 241, 235)).convert("RGBA")
    d = ImageDraw.Draw(img, "RGBA")
    # Faint honeycomb behind the pill.
    _faint_hex_pattern(d, w, h, (15, 27, 45, 16), step=46)
    d.rounded_rectangle([318 * ss, 7 * ss, 486 * ss, 51 * ss], radius=12 * ss, fill=NAVY)
    _draw_mark(d, 342 * ss, 29 * ss, 15.5 * ss)
    font = _font(22 * ss, bold=True)
    box = d.textbbox((0, 0), "KoStacon", font=font)
    ty = 29 * ss - (box[1] + box[3]) / 2
    d.text((364 * ss, ty), "KoStacon", font=font, fill=WHITE)
    return img.convert("RGB").resize((493, 58), Image.LANCZOS)


def make_dialog() -> Image.Image:
    """WixUIDialogBmp: 493x312. Dialog titles/body text are dark and drawn over
    the left/right top areas, so the artwork is light there and confined to a
    navy brand panel on the left plus faint honeycomb on the right."""
    ss = 2
    w, h = 493 * ss, 312 * ss
    img = _vertical_gradient(w, h, (250, 252, 251), (231, 242, 237)).convert("RGBA")
    d = ImageDraw.Draw(img, "RGBA")
    _faint_hex_pattern(d, w, h, (15, 27, 45, 20), step=86)
    panel_w = 156 * ss
    panel = _vertical_gradient(panel_w, h, (12, 23, 40), (19, 48, 58))
    img.paste(panel, (0, 0))
    d = ImageDraw.Draw(img, "RGBA")
    # Thin mint seam between the brand panel and the content area.
    d.rectangle([panel_w, 0, panel_w + 3 * ss, h], fill=MINT)
    _draw_mark(d, panel_w / 2, 118 * ss, 46 * ss)
    _draw_text_centered(d, panel_w / 2, 190 * ss, "KoStacon", _font(19 * ss, bold=True), WHITE)
    _draw_text_centered(d, panel_w / 2, 215 * ss, "TESTNET ONLY", _font(10 * ss, bold=True), MINT)
    _draw_text_centered(d, panel_w / 2, 286 * ss, "coins have no value", _font(10 * ss, bold=False), (158, 181, 188, 255))
    return img.convert("RGB").resize((493, 312), Image.LANCZOS)


def main() -> int:
    ASSETS.mkdir(parents=True, exist_ok=True)
    master = make_app_icon()
    master.save(ASSETS / "kostacon-1024.png", format="PNG", optimize=True)
    write_ico(master, ASSETS / "kostacon.ico")
    write_icns(master, ASSETS / "kostacon.icns")
    make_banner().save(ASSETS / "wix-banner.bmp", format="BMP")
    make_dialog().save(ASSETS / "wix-dialog.bmp", format="BMP")
    for name in ("kostacon-1024.png", "kostacon.ico", "kostacon.icns", "wix-banner.bmp", "wix-dialog.bmp"):
        path = ASSETS / name
        print(f"wrote {path.relative_to(HERE.parent)} ({path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
