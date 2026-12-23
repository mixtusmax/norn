"""Concept 1 - "Three-strand N".

One continuous N laid by three parallel threads - Urdr (amber), Verdandi
(teal) and Skuld (violet) - running side by side: many strands, one path.
Each thread is shaded as a twisted yarn tube.
"""
import math

import numpy as np

from iconlib import (finish, C, S, Field, X, Y, base_tile, blur, curvature_radius, hex2rgb,
                     mix, offset, resample, save, shift, smooth_path, smoothstep, tube)

GAP = 40          # centre-to-centre distance between threads
HW = 19           # thread half width
RADIUS = 68
COLORS = ["#f2b84b", "#38bfae", "#9a83f0"]


def fillet(a, p, b, r):
    """Circular fillet of radius r between a->p and p->b."""
    a, p, b = (np.array(v, float) for v in (a, p, b))
    u = (p - a) / np.linalg.norm(p - a)
    w = (b - p) / np.linalg.norm(b - p)
    turn = math.acos(float(np.clip(np.dot(u, w), -1, 1)))
    k = r * math.tan(turn / 2)
    p_in, p_out = p - u * k, p + w * k
    side = np.sign(u[0] * w[1] - u[1] * w[0])
    ctr = p_in + np.array([-u[1], u[0]]) * side * r
    a0 = math.atan2(p_in[1] - ctr[1], p_in[0] - ctr[0])
    ang = np.linspace(a0, a0 + side * turn, 200)
    return np.stack([ctr[0] + r * np.cos(ang), ctr[1] + r * np.sin(ang)], 1), k


def centerline(r=RADIUS):
    """N whose two turns are each a single half-round arch of radius r."""
    L, R, T, B = 318, 706, 262, 762
    w0 = 2 * r
    for _ in range(50):     # flat run = exactly the two tangent lengths
        pts = [(L, B), (L, T), (L + w0, T), (R - w0, B), (R, B), (R, T)]
        _, k1 = fillet(pts[0], pts[1], pts[2], r)
        _, k2 = fillet(pts[1], pts[2], pts[3], r)
        w0 = k1 + k2
    out = [np.array(pts[0], float)[None]]
    for i in range(1, 5):
        arc, _ = fillet(pts[i - 1], pts[i], pts[i + 1], r)
        out.append(arc)
    out.append(np.array(pts[5], float)[None])
    return resample(np.vstack(out), 1.0)


def main():
    cv, sdf, mask, col = base_tile("#242b42", "#0b0e16", glow_hex="#3b4c7c",
                                   glow_pos=(0.5, 0.15), glow_r=0.8, glow_op=0.45)
    vig = np.sqrt(((X - C) / 412) ** 2 + ((Y - C - 80) / 460) ** 2)
    col = col * (1 - 0.25 * smoothstep(0.6, 1.4, vig))[..., None]

    base = centerline()
    print("min centreline radius", curvature_radius(base)[5:-5].min())
    fields = []
    for i, c in zip((-1, 0, 1), COLORS):
        fields.append((Field(offset(base, i * GAP), margin=50), hex2rgb(c)))

    union = np.zeros((S, S), np.float32)
    for f, _ in fields:
        union = np.maximum(union, np.clip(0.5 - (f.d - HW), 0, 1))
    col = col * (1 - 0.55 * blur(shift(union, 0, 16), 18))[..., None]
    col = col * (1 - 0.30 * blur(shift(union, 0, 4), 4))[..., None]

    for f, c in fields:
        tone = mix(c * 0.9, np.minimum(c * 1.1, 1), 1 - f.t)
        # twisted-yarn ply lines: diagonal stripes along the thread
        arc = f.t * f.length
        ply = 0.5 + 0.5 * np.cos(2 * math.pi * (arc + f.s * 1.15) / 17.0)
        across = np.clip(np.abs(f.s) / HW, 0, 1)
        tex = 1 - 0.10 * ply * (1 - across ** 2)
        rgb, a = tube(f, HW, tone * tex[..., None], ambient=0.36, diffuse=0.72,
                      spec=0.30, shininess=16)
        col = mix(col, rgb, a)

    col = finish(col, sdf)
    cv.over(col, mask)
    save(cv.to_image(), "concept-1.png")


if __name__ == "__main__":
    main()
