# -*- coding: utf-8 -*-
"""Generate the Inno Setup wizard small image (138x140 BMP) from the sEDA icon.

Usage: python scripts/make_wizard_image.py
Writes scripts/installer/wizard-small.bmp (24-bit BMP, as required by Inno Setup).
"""
import pathlib
import sys

from PIL import Image, ImageDraw

ROOT = pathlib.Path(__file__).resolve().parent.parent
LOGO = ROOT / "crates" / "seda-cli" / "assets" / "seda_256.png"
OUT = ROOT / "scripts" / "installer" / "wizard-small.bmp"


def main():
    OUT.parent.mkdir(parents=True, exist_ok=True)
    logo = Image.open(LOGO).convert("RGBA")
    w, h = 138, 140
    img = Image.new("RGB", (w, h), (15, 20, 28))
    draw = ImageDraw.Draw(img)
    # subtle vertical gradient
    for y in range(h):
        t = y / max(1, h - 1)
        c = (int(15 + 6 * t), int(20 + 8 * t), int(28 + 12 * t))
        draw.line([(0, y), (w, y)], fill=c)
    # rounded logo tile
    tile = logo.resize((96, 96), Image.LANCZOS)
    x0, y0 = (w - 96) // 2, (h - 96) // 2
    img.paste(tile, (x0, y0), tile)
    # caption bar
    draw.rectangle([0, h - 18, w, h], fill=(12, 17, 25))
    draw.text((10, h - 15), "sEDA", fill=(120, 190, 255))
    draw.text((44, h - 15), "Studio", fill=(138, 152, 171))
    img.save(OUT, "BMP")
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes, {w}x{h})")


if __name__ == "__main__":
    main()
