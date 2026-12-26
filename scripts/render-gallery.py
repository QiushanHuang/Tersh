"""Render ui_gallery's actual cell buffers. Optional QA dependency: Pillow.

python scripts/render-gallery.py target/ui-gallery
"""
import json
import re
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

COLORS = dict(zip(
    ["Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "Gray",
     "DarkGray", "LightRed", "LightGreen", "LightYellow", "LightBlue",
     "LightMagenta", "LightCyan", "White"],
    ["#101820", "#e56f74", "#88c08c", "#e1ba75", "#739ed0", "#b68acf",
     "#78c7d0", "#c8ced6", "#536171", "#ff9396", "#a6dcaa", "#f1d692",
     "#9bb9e2", "#d0a8e9", "#a0e1e6", "#f4f6fb"],
))

def cell_color(value, default):
    match = re.fullmatch(r"Rgb\((\d+), (\d+), (\d+)\)", value)
    if match:
        return tuple(map(int, match.groups()))
    return COLORS.get(value, default)


FONT_PATHS = ["/System/Library/Fonts/Menlo.ttc",
              "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"]
font_path = next((p for p in FONT_PATHS if Path(p).exists()), "DejaVuSansMono.ttf")
font = ImageFont.truetype(font_path, 16)
bold = ImageFont.truetype(font_path, 16, index=1 if font_path.endswith(".ttc") else 0)
# Menlo lacks the braille block used by Ghostty meters and topology links.
# Mirror terminal fallback for those glyphs without a new font dependency.
symbols_path = Path("/System/Library/Fonts/Apple Symbols.ttf")
symbols = ImageFont.truetype(str(symbols_path), 14) if symbols_path.exists() else None
for path in Path(sys.argv[1]).glob("*.json"):
    data = json.loads(path.read_text())
    if "cells" not in data:
        continue
    width, height = data["width"], data["height"]
    image = Image.new("RGB", (width * 10 + 40, height * 21 + 75), "#101820")
    draw = ImageDraw.Draw(image)
    caption = f'TERSH / {path.stem} / DEMO'
    draw.text((20, 12), caption[:width], font=font, fill="#91a4b8")
    for index, cell in enumerate(data["cells"]):
        x, y = 20 + index % width * 10, 45 + index // width * 21
        fg, bg = cell_color(cell["fg"], "#d6dfe9"), cell_color(cell["bg"], "#101820")
        if cell["reverse"]:
            fg, bg = bg, fg
        draw.rectangle((x, y, x + 10, y + 21), fill=bg)
        glyph = cell["text"]
        if not glyph.strip():
            continue
        if 0x2500 <= ord(glyph[0]) <= 0x257F:
            # Menlo Bold has no box drawing glyphs. Match the terminal's
            # regular line geometry instead of drawing replacement squares.
            draw.text((x, y), glyph, font=font, fill=fg)
        elif symbols and 0x2800 <= ord(glyph[0]) <= 0x28FF:
            draw.text((x, y + 4), glyph, font=symbols, fill=fg)
        else:
            draw.text((x, y), glyph, font=bold if cell["bold"] else font, fill=fg)
        if cell.get("underline"):
            draw.line((x, y + 19, x + 9, y + 19), fill=fg)
    image.save(path.with_suffix(".png"))
