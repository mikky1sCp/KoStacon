#!/usr/bin/env python3
"""Render KoStacon TUI headless ANSI frames to a terminal-style animated GIF.

This is an offline demo-asset generator, not part of the wallet runtime. It
uses Pillow (PIL) and a monospace system font. The frames come from the real
`kostacon-wallet-tui` renderer via `examples/demo_frames.rs`; no terminal
recorder, browser, network or real wallet is involved.

Usage (from the repository root):
    cargo run --offline --locked -p kostacon-wallet-tui \
        --example demo_frames -- target/tui-demo-frames
    python scripts/tui_frames_to_gif.py target/tui-demo-frames \
        --out docs/demo/tui-demo.gif --poster docs/demo/tui-dashboard.png

Requires: Python 3.9+ and Pillow (`pip install pillow`). On Windows the default
font is Consolas from C:\\Windows\\Fonts; pass --font/--bold-font elsewhere.
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path

try:
    from PIL import Image, ImageDraw, ImageFont
except ImportError as exc:  # pragma: no cover - user-facing helper
    print("Pillow is required: pip install pillow", file=sys.stderr)
    raise SystemExit(2) from exc

ANSI_RE = re.compile(r"\x1b\[([0-9;]*)m")

DARK_BG = (10, 15, 28)
DARK_FG = (219, 228, 238)
LIGHT_BG = (244, 247, 252)
LIGHT_FG = (15, 23, 42)

# Standard xterm palette approximations for SGR 30..37/40..47/90..97/100..107.
STD = [
    (0, 0, 0), (205, 49, 49), (13, 188, 121), (229, 229, 16),
    (36, 114, 200), (188, 63, 188), (17, 168, 205), (229, 229, 229),
    (102, 102, 102), (241, 76, 76), (35, 209, 139), (245, 245, 67),
    (59, 142, 234), (214, 112, 214), (41, 184, 219), (255, 255, 255),
]


@dataclass
class Cell:
    char: str
    fg: tuple[int, int, int]
    bg: tuple[int, int, int]
    bold: bool = False


def rgb_from_256(n: int) -> tuple[int, int, int]:
    if n < 16:
        return STD[n]
    if n >= 232:
        v = 8 + (n - 232) * 10
        return (v, v, v)
    n -= 16
    r, g, b = n // 36, (n // 6) % 6, n % 6
    levels = [0, 95, 135, 175, 215, 255]
    return (levels[r], levels[g], levels[b])


def parse_line(line: str, default_fg, default_bg) -> list[Cell]:
    """Parse the SGR subset emitted by kostacon-wallet-tui (plus common extras)."""
    cells: list[Cell] = []
    fg, bg, bold = default_fg, default_bg, False
    pos = 0
    for match in ANSI_RE.finditer(line):
        for ch in line[pos:match.start()]:
            cells.append(Cell(ch, fg, bg, bold))
        params = [int(p) if p else 0 for p in match.group(1).split(";")]
        i = 0
        while i < len(params):
            p = params[i]
            if p == 0:
                fg, bg, bold = default_fg, default_bg, False
            elif p == 1:
                bold = True
            elif p == 2:
                # Dim: blend the foreground toward the background (approximate).
                fg = tuple((a + b) // 2 for a, b in zip(fg, bg))
            elif p == 22:
                bold = False
            elif 30 <= p <= 37:
                fg = STD[p - 30]
            elif p == 39:
                fg = default_fg
            elif 40 <= p <= 47:
                bg = STD[p - 40]
            elif p == 49:
                bg = default_bg
            elif 90 <= p <= 97:
                fg = STD[p - 90 + 8]
            elif 100 <= p <= 107:
                bg = STD[p - 100 + 8]
            elif p in (38, 48):
                target = "fg" if p == 38 else "bg"
                if i + 1 < len(params) and params[i + 1] == 2 and i + 4 < len(params):
                    color = (params[i + 2], params[i + 3], params[i + 4])
                    if target == "fg":
                        fg = color
                    else:
                        bg = color
                    i += 4
                elif i + 1 < len(params) and params[i + 1] == 5 and i + 2 < len(params):
                    color = rgb_from_256(params[i + 2])
                    if target == "fg":
                        fg = color
                    else:
                        bg = color
                    i += 2
            i += 1
        pos = match.end()
    for ch in line[pos:]:
        cells.append(Cell(ch, fg, bg, bold))
    return cells


def load_font(path: str | None, size: int, bold: bool) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    candidates = []
    if path:
        candidates.append(path)
    if bold:
        candidates += [
            r"C:\Windows\Fonts\consolab.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "/System/Library/Fonts/Menlo.ttc",
        ]
    candidates += [
        r"C:\Windows\Fonts\consola.ttf",
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationMono-Regular.ttf",
        "/System/Library/Fonts/Menlo.ttc",
    ]
    for candidate in candidates:
        if Path(candidate).is_file():
            try:
                return ImageFont.truetype(candidate, size)
            except OSError:
                continue
    return ImageFont.load_default()


def draw_frame(
    frame_path: Path,
    regular_font,
    bold_font,
    *,
    outer_bg=(7, 10, 18),
    padding: int = 16,
    title_bar: int = 36,
) -> Image.Image:
    text = frame_path.read_text(encoding="utf-8")
    lines = text.splitlines()
    light = "light" in frame_path.stem.lower()
    default_fg = LIGHT_FG if light else DARK_FG
    default_bg = LIGHT_BG if light else DARK_BG
    rows = [parse_line(line, default_fg, default_bg) for line in lines]
    cols = max((len(row) for row in rows), default=1)
    # Measure a monospace cell from the regular face. Some fonts report a
    # fractional advance; ceil to keep columns aligned.
    sample = "M"
    cell_w = int(regular_font.getlength(sample)) if hasattr(regular_font, "getlength") else 9
    cell_w = max(cell_w, 8)
    bbox = regular_font.getbbox("Ag") if hasattr(regular_font, "getbbox") else (0, 0, 0, 14)
    ascent = -bbox[1] if bbox[1] < 0 else 0
    cell_h = max((bbox[3] - bbox[1]) if bbox[3] > bbox[1] else 18, 14) + 3

    content_w = cols * cell_w
    content_h = len(rows) * cell_h
    width = content_w + padding * 2
    height = content_h + padding * 2 + title_bar
    image = Image.new("RGB", (width, height), outer_bg)
    draw = ImageDraw.Draw(image)

    # Terminal title bar.
    draw.rectangle([0, 0, width, title_bar], fill=(18, 24, 39))
    for i, color in enumerate([(248, 113, 113), (251, 191, 36), (74, 222, 128)]):
        cx = 20 + i * 20
        draw.ellipse([cx - 6, title_bar // 2 - 6, cx + 6, title_bar // 2 + 6], fill=color)
    title = "kostacon-wallet-tui"
    caption = f"{frame_path.stem}   ·   {cols}×{len(rows)}"
    draw.text((padding + 72, title_bar // 2 - 8), title, font=bold_font, fill=(226, 232, 240))
    if hasattr(bold_font, "getlength"):
        title_w = bold_font.getlength(title)
        draw.text(
            (padding + 72 + title_w + 20, title_bar // 2 - 8),
            caption,
            font=regular_font,
            fill=(148, 163, 184),
        )

    top = padding + title_bar
    for r, row in enumerate(rows):
        y0 = top + r * cell_h
        # Fill the entire row first; missing trailing cells use the default.
        for c in range(cols):
            cell = row[c] if c < len(row) else Cell(" ", default_fg, default_bg)
            x0 = padding + c * cell_w
            x1 = x0 + cell_w
            draw.rectangle([x0, y0, x1, y0 + cell_h], fill=cell.bg)
        for c, cell in enumerate(row):
            x0 = padding + c * cell_w
            ch = cell.char
            if ch == " ":
                continue
            # Draw block glyphs geometrically so QR modules stay crisp and
            # square regardless of the monospace font's block-glyph coverage.
            if ch in "▀▄█":
                top_half = y0
                mid = y0 + cell_h // 2
                bottom_half = y0 + cell_h
                if ch in "▀█":
                    draw.rectangle([x0, top_half, x0 + cell_w, mid], fill=cell.fg)
                if ch in "▄█":
                    draw.rectangle([x0, mid, x0 + cell_w, bottom_half], fill=cell.fg)
                continue
            font = bold_font if cell.bold else regular_font
            draw.text((x0, y0 + ascent), ch, font=font, fill=cell.fg)
    return image


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("frames_dir", type=Path)
    parser.add_argument("--out", type=Path, default=Path("docs/demo/tui-demo.gif"))
    parser.add_argument("--poster", type=Path, default=None)
    parser.add_argument("--font", default=None, help="path to a regular monospace TTF/OTF")
    parser.add_argument("--bold-font", default=None, help="path to a bold monospace TTF/OTF")
    parser.add_argument("--font-size", type=int, default=15)
    parser.add_argument("--duration-ms", type=int, default=2200)
    parser.add_argument("--first-duration-ms", type=int, default=3200)
    parser.add_argument("--last-duration-ms", type=int, default=3600)
    parser.add_argument("--only", default=None, help="comma-separated frame stems/prefixes to include")
    args = parser.parse_args()

    regular = load_font(args.font, args.font_size, bold=False)
    bold = load_font(args.bold_font or args.font, args.font_size, bold=True)
    frame_paths = sorted(args.frames_dir.glob("*.ansi"))
    if args.only:
        wanted = [part.strip() for part in args.only.split(",") if part.strip()]
        frame_paths = [p for p in frame_paths if any(p.stem == w or p.stem.startswith(w) for w in wanted)]
    if not frame_paths:
        print(f"no .ansi frames found in {args.frames_dir}", file=sys.stderr)
        return 1

    images = [draw_frame(path, regular, bold, title_bar=36, padding=16) for path in frame_paths]
    # All frames have the same terminal size in the demo generator; assert it
    # so an accidental mixed-size frame is caught early.
    if len({im.size for im in images}) != 1:
        print("frame sizes differ; regenerate with a single WIDTH/HEIGHT", file=sys.stderr)
        return 1

    args.out.parent.mkdir(parents=True, exist_ok=True)
    if args.poster:
        args.poster.parent.mkdir(parents=True, exist_ok=True)
        images[0].save(args.poster)
        print(f"poster: {args.poster} ({images[0].size[0]}x{images[0].size[1]})")
    durations = []
    for index in range(len(images)):
        if index == 0:
            durations.append(args.first_duration_ms)
        elif index == len(images) - 1:
            durations.append(args.last_duration_ms)
        else:
            durations.append(args.duration_ms)
    # Convert explicitly to a shared adaptive palette to avoid flicker, then
    # save as a looping GIF.
    palette_source = images[0].quantize(colors=128, method=Image.Quantize.MEDIANCUT)
    paletted = [im.quantize(palette=palette_source, dither=Image.Dither.NONE) for im in images]
    paletted[0].save(
        args.out,
        save_all=True,
        append_images=paletted[1:],
        duration=durations,
        loop=0,
        optimize=False,
        disposal=2,
    )
    print(f"gif: {args.out} ({len(images)} frames, {images[0].size[0]}x{images[0].size[1]})")
    print("frames: " + ", ".join(p.stem for p in frame_paths))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
