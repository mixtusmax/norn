"""Draws the Norn app icon: three interwoven threads (past, present, future).

Usage: python3 scripts/make-icon.py apps/desktop/src-tauri/icons/source.png
Then:  cd apps/desktop && cargo tauri icon src-tauri/icons/source.png
"""
import math
import sys

from PIL import Image, ImageDraw

SIZE = 1024
SS = 3  # supersampling factor
S = SIZE * SS

BG = (20, 22, 28, 255)
THREADS = [
    (217, 164, 65),   # Urd: what has been
    (79, 179, 169),   # Verdandi: what is becoming
    (143, 122, 230),  # Skuld: what shall be
]

img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle([0, 0, S - 1, S - 1], radius=int(S * 0.22), fill=BG)

top, bottom = S * 0.18, S * 0.82
cx, amp = S / 2, S * 0.17
width = int(S * 0.055)
steps = 400


def point(i, t):
    y = top + (bottom - top) * t
    phase = 2 * math.pi * i / 3
    # The threads braid and narrow toward the bottom, where they meet.
    x = cx + amp * (1 - 0.65 * t) * math.sin(2 * math.pi * 1.25 * t + phase)
    return x, y


def depth(i, t):
    return math.cos(2 * math.pi * 1.25 * t + 2 * math.pi * i / 3)


# Draw segment by segment, back to front, so the threads weave over and under.
segments = []
for i, color in enumerate(THREADS):
    pts = [point(i, k / steps) for k in range(steps + 1)]
    for k in range(steps):
        segments.append((depth(i, (k + 0.5) / steps), pts[k], pts[k + 1], color))
segments.sort(key=lambda s: s[0])
for _, a, b, color in segments:
    d.line([a, b], fill=color + (255,), width=width)
    r = width / 2
    d.ellipse([b[0] - r, b[1] - r, b[0] + r, b[1] + r], fill=color + (255,))

img = img.resize((SIZE, SIZE), Image.LANCZOS)
img.save(sys.argv[1] if len(sys.argv) > 1 else "icon.png")
