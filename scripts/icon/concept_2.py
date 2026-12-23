"""Concept 2 - "The Whorl".

Three threads (past, present, future) sweep in from beyond the frame, pass
through a golden spindle whorl and leave as one three-ply cord: many
agents' work spun into a single result.  Light ivory tile.
"""
import math

import numpy as np

from iconlib import (finish, S, Field, X, Y, base_tile, bezier, blur, chain, hex2rgb,
                     mix, resample, save, shift, smoothstep, tube, LIGHT)

COLORS = [hex2rgb("#e3992a"), hex2rgb("#139f91"), hex2rgb("#7a5ddb")]
RCX, RCY = 512, 532          # whorl centre
RX, RY, RHW = 150, 48, 25    # whorl ellipse radii and tube half width
THW = 22                     # thread half width
SPACING = 46
PLY_A, PLY_HW, PLY_P = 24, 29, 124   # rope: amplitude, ply half width, period


def thread_path(i):
    dx = (i - 1) * SPACING
    x0 = 512 + (i - 1) * 330 + (70 if i == 1 else 0)
    c1 = (x0 - (i - 1) * 40 + (-10 if i == 1 else 0), 250)
    p = bezier((x0, 30), c1, (512 + dx, 300), (512 + dx, 450), 220)
    tail = np.linspace((512 + dx, 450), (512 + dx, 576), 60)
    return resample(chain(p, tail), 1.0)


def ellipse(n=900):
    a = np.linspace(0, 2 * math.pi, n)
    return np.stack([RCX + RX * np.cos(a), RCY + RY * np.sin(a)], 1)


def shade(nx, ny, nz, base, ambient, diffuse, spec, shin):
    ndl = np.clip(nx * LIGHT[0] + ny * LIGHT[1] + nz * LIGHT[2], 0, 1)
    hv = LIGHT + np.array([0, 0, 1], np.float32)
    hv /= np.linalg.norm(hv)
    ndh = np.clip(nx * hv[0] + ny * hv[1] + nz * hv[2], 0, 1)
    return base * (ambient + diffuse * ndl)[..., None] + (spec * ndh ** shin)[..., None]


def rope(y0, y1, cx=512):
    """Three-ply rope running vertically; returns rgb, alpha."""
    u = Y - y0
    v = X - cx
    plies = []
    for i in range(3):
        ph = 2 * math.pi * (u / PLY_P) + 2 * math.pi * i / 3
        vc = PLY_A * np.sin(ph)
        z = np.cos(ph)
        # ply axis is slanted: its local half width shrinks slightly with slope
        slope = PLY_A * 2 * math.pi / PLY_P * np.cos(ph)
        cosang = 1 / np.sqrt(1 + slope ** 2)
        dist = (v - vc) * cosang
        r = np.clip(dist / PLY_HW, -1, 1)
        nz = np.sqrt(np.clip(1 - r * r, 0, 1))
        nx = r * cosang
        ny = -r * slope * cosang
        depth = 0.62 + 0.38 * (z + 1) / 2
        rgb = shade(nx, ny, nz, COLORS[i] * depth[..., None], 0.42, 0.7, 0.32 * depth, 18)
        a = np.clip(0.5 - (np.abs(dist) - PLY_HW), 0, 1) * (Y >= y0) * (Y <= y1)
        plies.append((z, rgb, a))
    zs = np.stack([p[0] for p in plies])
    order = np.argsort(zs, axis=0)           # back to front
    out = np.zeros((S, S, 3), np.float32)
    alpha = np.zeros((S, S), np.float32)
    for rank in range(3):
        idx = order[rank]
        rgb = np.zeros((S, S, 3), np.float32)
        a = np.zeros((S, S), np.float32)
        for i in range(3):
            m = idx == i
            rgb[m] = plies[i][1][m]
            a[m] = plies[i][2][m]
        # soft occlusion where a front ply overlaps a back one
        out = out * (1 - a[..., None]) + rgb * a[..., None]
        alpha = a + alpha * (1 - a)
    return out / np.maximum(alpha, 1e-5)[..., None], alpha


def main():
    cv, sdf, mask, col = base_tile("#fcfaf4", "#e4d7c2", glow_hex="#ffffff",
                                   glow_pos=(0.3, 0.1), glow_r=0.7, glow_op=0.7)
    rr = np.sqrt(((X - RCX) / 320) ** 2 + ((Y - RCY) / 280) ** 2)
    col = mix(col, hex2rgb("#f1ddb6"), 0.35 * np.exp(-rr ** 2 * 2))

    threads = [Field(thread_path(i), margin=40) for i in range(3)]
    th_alpha = [np.clip(0.5 - (f.d - THW), 0, 1) for f in threads]
    ring = Field(ellipse(), margin=40)
    ring_a = np.clip(0.5 - (ring.d - RHW), 0, 1)
    back = Y < RCY
    ring_back, ring_front = ring_a * back, ring_a * (~back)
    rope_rgb, rope_a = rope(RCY + 40, 1024)

    union = np.maximum.reduce(th_alpha + [ring_a, rope_a])
    col = col * (1 - 0.20 * blur(shift(union, 0, 20), 22))[..., None]
    col = col * (1 - 0.16 * blur(shift(union, 0, 5), 5))[..., None]

    ang = np.arctan2((Y - RCY) / RY, (X - RCX) / RX)
    gold = mix(hex2rgb("#a8701c"), hex2rgb("#f7dc93"), 0.5 + 0.5 * np.sin(ang - 0.5))
    ring_rgb, _ = tube(ring, RHW, gold, ambient=0.5, diffuse=0.6, spec=0.85, shininess=36)

    col = mix(col, ring_rgb, ring_back)
    for f, c, a in zip(threads, COLORS, th_alpha):
        rgb, _ = tube(f, THW, c, ambient=0.42, diffuse=0.7, spec=0.32, shininess=18)
        col = mix(col, rgb, a)
    col = mix(col, rope_rgb, rope_a)

    under = np.maximum.reduce(th_alpha + [rope_a])
    col = col * (1 - 0.4 * blur(shift(ring_front, 0, 7), 6) * under)[..., None]
    col = mix(col, ring_rgb, ring_front)

    col = finish(col, sdf, top=0.5, bottom=0.22)
    cv.over(col, mask)
    save(cv.to_image(), "concept-2.png")


if __name__ == "__main__":
    main()
