"""Generate the sEDA application icon (assets/seda.ico, seda_64.rgba, seda_256.png).

Run from the repository root: python scripts/make_icon.py
Requires Pillow (PIL) and a TrueType font (Arial Bold on Windows).
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont


def find_font(size: int):
    candidates = [
        Path("C:/Windows/Fonts/arialbd.ttf"),
        Path("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
        Path("/System/Library/Fonts/Supplemental/Arial Bold.ttf"),
    ]
    for c in candidates:
        if c.is_file():
            return ImageFont.truetype(str(c), size)
    return ImageFont.load_default()


def render(size: int = 256) -> Image.Image:
    s = 4  # supersampling
    S = size * s
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # rounded dark background
    d.rounded_rectangle([6 * s, 6 * s, S - 6 * s, S - 6 * s], radius=48 * s, fill=(15, 23, 42, 255))
    # green border
    d.rounded_rectangle([10 * s, 10 * s, S - 10 * s, S - 10 * s], radius=44 * s, outline=(34, 197, 94, 255), width=8 * s)
    # copper traces from corner pads to the central chip
    trace = (74, 222, 128, 255)
    w = 10 * s
    pads = [(52, 52), (204, 52), (52, 204), (204, 204)]
    for (px, py) in pads:
        cx = 128 if px < 128 else 128
        cy = 128 if py < 128 else 128
        d.line([px * s, py * s, px * s, cy * s], fill=trace, width=w)
        d.line([px * s, cy * s, cx * s, cy * s], fill=trace, width=w)
    # central PCB chip
    d.rounded_rectangle([78 * s, 78 * s, 178 * s, 178 * s], radius=18 * s, fill=(22, 163, 74, 255), outline=(134, 239, 172, 255), width=5 * s)
    # letter S
    font = find_font(78 * s)
    text = "S"
    box = d.textbbox((0, 0), text, font=font)
    tw, th = box[2] - box[0], box[3] - box[1]
    d.text(((S - tw) / 2 - box[0], (S - th) / 2 - box[1] - 2 * s), text, font=font, fill=(248, 250, 252, 255))
    # gold pads
    gold = (244, 197, 66, 255)
    for (px, py) in pads:
        r = 15 * s
        d.ellipse([px * s - r, py * s - r, px * s + r, py * s + r], fill=gold, outline=(15, 23, 42, 255), width=4 * s)
        r2 = 5 * s
        d.ellipse([px * s - r2, py * s - r2, px * s + r2, py * s + r2], fill=(15, 23, 42, 255))
    return img.resize((size, size), Image.LANCZOS)


def main():
    root = Path(__file__).resolve().parent.parent
    out = root / "crates" / "seda-cli" / "assets"
    out.mkdir(parents=True, exist_ok=True)
    img = render(256)
    img.save(out / "seda_256.png")
    img.save(out / "seda.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    small = render(64)
    (out / "seda_64.rgba").write_bytes(small.tobytes())
    print("wrote", out / "seda.ico", (out / "seda.ico").stat().st_size, "bytes")


if __name__ == "__main__":
    main()
