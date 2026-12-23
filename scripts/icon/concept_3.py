"""Concept 3 - "Rune over the Well".

The rune Naudiz (the N-rune) laid in a single golden thread, resting on the
dark still water of the Well of Urdr, with slow ripples spreading outward.
"""
import math

import numpy as np

from iconlib import (finish, C, S, Field, X, Y, base_tile, blur, hex2rgb, mix,
                     resample, save, shift, smoothstep, tube)

HW = 30
STAVE = [(512, 250), (512, 774)]
BRANCH = [(404, 424), (620, 600)]
GOLD_HI = hex2rgb("#ffe1a0")
GOLD = hex2rgb("#e7b04f")
GOLD_LO = hex2rgb("#a8661c")


def line(a, b):
    return resample(np.array([a, b], float), 1.0)


def main():
    cv, sdf, mask, col = base_tile("#14353a", "#06121a", glow_hex="#1d5a5c",
                                   glow_pos=(0.5, 0.5), glow_r=0.55, glow_op=0.55)
    cx, cy = C, 512
    r = np.sqrt((X - cx) ** 2 + ((Y - cy) * 1.0) ** 2)

    # well rim: darker toward the tile edge (depth), lighter water in the middle
    col = col * (1 - 0.35 * smoothstep(250, 560, r))[..., None]

    # ripples: thin rings with a bright crest and dark trough
    rip = np.zeros((S, S), np.float32)
    for k, rad in enumerate((210, 300, 396)):
        w = 7 + 2.2 * k
        crest = np.exp(-((r - rad) / w) ** 2)
        trough = np.exp(-((r - rad - w * 1.6) / (w * 1.1)) ** 2)
        fade = 1.0 * (1 - k / 4.5)
        # light falls from the upper left: crests brighter on that side
        side = 0.6 + 0.4 * (-(X - cx) * 0.55 - (Y - cy) * 0.85) / np.maximum(r, 1)
        rip += fade * (crest * side - 0.55 * trough)
    col = col + (rip * 0.07)[..., None] * hex2rgb("#bfeee6")
    col = np.clip(col, 0, 1)

    stave = Field(line(*STAVE), margin=70)
    branch = Field(line(*BRANCH), margin=70)
    a_st = np.clip(0.5 - (stave.d - HW), 0, 1)
    a_br = np.clip(0.5 - (branch.d - HW), 0, 1)
    union = np.maximum(a_st, a_br)

    # warm glow reflected on the water, then a soft cast shadow
    glow = blur(union, 46)
    col = col + (glow * 0.55)[..., None] * hex2rgb("#d9902f")
    glow2 = blur(union, 14)
    col = col + (glow2 * 0.25)[..., None] * hex2rgb("#ffc566")
    col = col * (1 - 0.45 * blur(shift(union, 6, 16), 12))[..., None]
    col = np.clip(col, 0, 1)

    def gold_tube(f, a):
        """Polished gold bar with a flat face and rounded bevels, shaded with
        a simple studio environment (bright from the top-left)."""
        r = np.clip(f.d / HW, 0, 1)
        e = np.clip((r - 0.42) / 0.58, 0, 1)
        nx, ny = f.ux * e, f.uy * e
        nz = np.sqrt(np.clip(1 - e * e, 0, 1))
        facing = -(nx * 0.55 + ny * 0.83)          # +1 facing the light
        # face: soft diagonal sweep across the whole glyph
        sweep = smoothstep(260, 860, X * 0.35 + Y * 0.94)
        face = mix(GOLD_HI, hex2rgb("#c8882c"), 0.1 + 0.9 * sweep)
        bevel = mix(GOLD_LO * 0.7, hex2rgb("#fff0c8"), smoothstep(-0.9, 0.9, facing))
        base = mix(face, bevel, smoothstep(0.0, 0.5, e))
        hv = np.array([-0.25, -0.38, 0.89], np.float32)
        spec = np.clip(nx * hv[0] + ny * hv[1] + nz * hv[2], 0, 1) ** 60 * 0.55
        rim = smoothstep(0.85, 1.0, r) * 0.25    # thin dark edge for definition
        rgb = base * (1 - rim)[..., None] + spec[..., None]
        return np.clip(rgb, 0, 1)

    col = mix(col, gold_tube(stave, a_st), a_st)
    # branch passes over the stave: contact shadow first
    col = col * (1 - 0.45 * blur(shift(a_br, 3, 9), 7) * a_st)[..., None]
    col = mix(col, gold_tube(branch, a_br), a_br)

    col = finish(col, sdf)
    cv.over(col, mask)
    save(cv.to_image(), "concept-3.png")


if __name__ == "__main__":
    main()
