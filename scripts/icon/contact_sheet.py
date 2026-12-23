"""Contact sheet: each concept at 512/128/64/32 px on dark and light."""
import os

from PIL import Image, ImageDraw, ImageFont

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
DIR = os.path.join(ROOT, "apps/desktop/src-tauri/icons/candidates")
SIZES = [512, 128, 64, 32]
PAD = 24
LABEL_W = 60


def font(sz):
    for p in ("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
              "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"):
        if os.path.exists(p):
            return ImageFont.truetype(p, sz)
    return ImageFont.load_default()


def main():
    icons = [Image.open(os.path.join(DIR, f"concept-{i}.png")).convert("RGBA") for i in (1, 2, 3)]
    half_w = sum(SIZES) + PAD * (len(SIZES) + 1)
    row_h = SIZES[0] + 2 * PAD
    W = LABEL_W + 2 * half_w
    H = row_h * len(icons)
    sheet = Image.new("RGBA", (W, H), (0, 0, 0, 255))
    d = ImageDraw.Draw(sheet)
    d.rectangle([LABEL_W, 0, LABEL_W + half_w - 1, H], fill=(0x1E, 0x1E, 0x1E, 255))
    d.rectangle([LABEL_W + half_w, 0, W, H], fill=(0xF2, 0xF2, 0xF2, 255))
    d.rectangle([0, 0, LABEL_W - 1, H], fill=(0x80, 0x80, 0x80, 255))
    f = font(40)
    for r, icon in enumerate(icons):
        y0 = r * row_h
        d.text((LABEL_W // 2, y0 + row_h // 2), str(r + 1), fill=(255, 255, 255, 255), font=f, anchor="mm")
        for side in range(2):
            x = LABEL_W + side * half_w + PAD
            for s in SIZES:
                im = icon.resize((s, s), Image.LANCZOS)
                sheet.alpha_composite(im, (x, y0 + PAD + (SIZES[0] - s) // 2))
                x += s + PAD
    out = os.path.join(DIR, "sheet.png")
    sheet.convert("RGB").save(out, optimize=True)
    print("wrote", out, sheet.size)


if __name__ == "__main__":
    main()
