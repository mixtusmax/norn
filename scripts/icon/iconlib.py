"""Shared helpers for the Norn icon concept generators.

Everything is computed in float32 linear-ish sRGB space with analytic
anti-aliasing (signed distances -> coverage) and dithered on export, so
gradients do not band and edges stay crisp at every size.
"""
from __future__ import annotations

import math
import os

import numpy as np
from PIL import Image

S = 1024
TILE = 824
TILE_R = 185
C = S / 2

_rng = np.random.default_rng(7)

Y, X = np.mgrid[0:S, 0:S].astype(np.float32) + 0.5


# ---------------------------------------------------------------- colours
def hex2rgb(h: str) -> np.ndarray:
    h = h.lstrip("#")
    return np.array([int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)], np.float32)


def mix(a, b, t):
    t = np.asarray(t, np.float32)
    if t.ndim:
        t = t[..., None]
    return a * (1 - t) + b * t


def smoothstep(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0, 1)
    return t * t * (3 - 2 * t)


# ---------------------------------------------------------------- canvas
class Canvas:
    """Premultiplied RGBA float canvas."""

    def __init__(self):
        self.rgb = np.zeros((S, S, 3), np.float32)
        self.a = np.zeros((S, S), np.float32)

    def over(self, rgb, alpha):
        alpha = np.clip(alpha, 0, 1).astype(np.float32)
        if np.ndim(rgb) == 1:
            rgb = np.broadcast_to(rgb, (S, S, 3))
        self.rgb = rgb * alpha[..., None] + self.rgb * (1 - alpha[..., None])
        self.a = alpha + self.a * (1 - alpha)

    def to_image(self) -> Image.Image:
        a = np.clip(self.a, 0, 1)
        safe = np.where(a > 1e-5, a, 1)[..., None]
        rgb = self.rgb / safe
        noise = (_rng.random((S, S, 3), np.float32) + _rng.random((S, S, 3), np.float32) - 1) / 255
        rgb = np.clip(rgb + noise, 0, 1)
        an = np.clip(a + (_rng.random((S, S), np.float32) - 0.5) / 255 * (a > 0) * (a < 1), 0, 1)
        out = np.dstack([rgb * 255 + 0.5, an * 255 + 0.5]).astype(np.uint8)
        return Image.fromarray(out, "RGBA")


# ---------------------------------------------------------------- blur
def blur(img: np.ndarray, sigma: float) -> np.ndarray:
    """Gaussian blur via FFT (2D array, or HxWxC)."""
    if sigma <= 0:
        return img
    fy = np.fft.fftfreq(S)[:, None]
    fx = np.fft.rfftfreq(S)[None, :]
    k = np.exp(-2 * (math.pi ** 2) * (sigma ** 2) * (fx ** 2 + fy ** 2)).astype(np.float32)
    pad = int(3 * sigma)
    def one(ch):
        p = np.pad(ch, pad, mode="constant")
        n = p.shape[0]
        fy2 = np.fft.fftfreq(n)[:, None]
        fx2 = np.fft.rfftfreq(n)[None, :]
        kk = np.exp(-2 * (math.pi ** 2) * (sigma ** 2) * (fx2 ** 2 + fy2 ** 2))
        r = np.fft.irfft2(np.fft.rfft2(p) * kk, s=p.shape)
        return r[pad:pad + S, pad:pad + S].astype(np.float32)
    if img.ndim == 3:
        return np.dstack([one(img[..., i]) for i in range(img.shape[2])])
    return one(img)


def shift(a: np.ndarray, dx: int, dy: int) -> np.ndarray:
    out = np.zeros_like(a)
    ys = slice(max(dy, 0), S + min(dy, 0))
    yd = slice(max(-dy, 0), S + min(-dy, 0))
    xs = slice(max(dx, 0), S + min(dx, 0))
    xd = slice(max(-dx, 0), S + min(-dx, 0))
    out[ys, xs] = a[yd, xd]
    return out


# ---------------------------------------------------------------- tile
def tile_sdf(size=TILE, radius=TILE_R, cx=C, cy=C):
    """Signed distance (approx) of a continuous-corner rounded square.

    Corners use a superellipse blend (exponent ~2.8 over a 1.3x longer
    corner) which approximates Apple's continuous curvature squircle.
    """
    h = size / 2
    R = radius * 1.32
    p = 2.8
    qx = np.abs(X - cx) - (h - R)
    qy = np.abs(Y - cy) - (h - R)
    ox = np.maximum(qx, 0)
    oy = np.maximum(qy, 0)
    se = (ox ** p + oy ** p) ** (1 / p)
    inside = np.minimum(np.maximum(qx, qy), 0)
    return se + inside - R


def coverage(sdf):
    """Analytic anti-aliasing from a pixel-unit signed distance."""
    return np.clip(0.5 - sdf, 0, 1)


def drop_shadow(cv: Canvas, mask, layers=((0, 6, 6, 0.22), (0, 18, 28, 0.28))):
    for dx, dy, sigma, op in layers:
        sh = blur(shift(mask, dx, dy), sigma) * op
        cv.over(np.zeros(3, np.float32), sh)


def tile_edge_light(mask, sdf, top_col, bottom_col, width=2.5, strength=0.35):
    """Thin inner rim: lighter at top, darker at bottom."""
    rim = smoothstep(-width - 1.5, -0.5, sdf) * mask
    vert = np.clip((Y - (C - TILE / 2)) / TILE, 0, 1)
    col = mix(top_col, bottom_col, vert)
    return col, rim * strength


# ---------------------------------------------------------------- curves
def bezier(p0, p1, p2, p3, n=120):
    t = np.linspace(0, 1, n)[:, None]
    p0, p1, p2, p3 = map(lambda v: np.array(v, np.float64), (p0, p1, p2, p3))
    return ((1 - t) ** 3) * p0 + 3 * ((1 - t) ** 2) * t * p1 + 3 * (1 - t) * t * t * p2 + t ** 3 * p3


def chain(*segs):
    out = [segs[0]]
    for s in segs[1:]:
        out.append(s[1:])
    return np.vstack(out)


def resample(pts, step=2.0):
    d = np.sqrt(((pts[1:] - pts[:-1]) ** 2).sum(1))
    L = np.concatenate([[0], np.cumsum(d)])
    n = max(int(L[-1] / step), 2)
    s = np.linspace(0, L[-1], n)
    return np.stack([np.interp(s, L, pts[:, 0]), np.interp(s, L, pts[:, 1])], 1)


def smooth_path(pts, sigma, step=1.0):
    """Gaussian-smooth a polyline along arc length (ends extrapolated
    linearly) giving continuous-curvature corners."""
    p = resample(np.asarray(pts, float), step)
    n = int(4 * sigma / step)
    d0 = p[0] - p[1]
    d1 = p[-1] - p[-2]
    pre = p[0] + d0 * np.arange(n, 0, -1)[:, None]
    post = p[-1] + d1 * np.arange(1, n + 1)[:, None]
    q = np.vstack([pre, p, post])
    k = np.exp(-0.5 * (np.arange(-n, n + 1) * step / sigma) ** 2)
    k /= k.sum()
    out = np.stack([np.convolve(q[:, 0], k, "valid"), np.convolve(q[:, 1], k, "valid")], 1)
    return out


def curvature_radius(pts):
    d1 = np.gradient(pts, axis=0)
    d2 = np.gradient(d1, axis=0)
    num = np.abs(d1[:, 0] * d2[:, 1] - d1[:, 1] * d2[:, 0])
    den = (d1 ** 2).sum(1) ** 1.5
    return den / np.maximum(num, 1e-12)


def offset(pts, dist):
    """Offset a smooth polyline along its left normal."""
    t = np.gradient(pts, axis=0)
    t /= np.linalg.norm(t, axis=1, keepdims=True)
    n = np.stack([-t[:, 1], t[:, 0]], 1)
    return pts + n * dist


class Field:
    """Nearest-point field of a polyline: distance, unit vector from the
    curve to the pixel, and arc-length parameter (0..1)."""

    def __init__(self, pts, margin=80):
        pts = np.asarray(pts, np.float64)
        x0, y0 = pts.min(0) - margin
        x1, y1 = pts.max(0) + margin
        x0, y0 = max(int(x0), 0), max(int(y0), 0)
        x1, y1 = min(int(x1) + 1, S), min(int(y1) + 1, S)
        px = X[y0:y1, x0:x1].astype(np.float64)
        py = Y[y0:y1, x0:x1].astype(np.float64)
        seg = np.sqrt(((pts[1:] - pts[:-1]) ** 2).sum(1))
        L = np.concatenate([[0], np.cumsum(seg)])
        best = np.full(px.shape, 1e9)
        bt = np.zeros(px.shape)
        bqx = np.zeros(px.shape)
        bqy = np.zeros(px.shape)
        bsg = np.ones(px.shape)
        for i in range(len(pts) - 1):
            ax, ay = pts[i]
            bx, by = pts[i + 1]
            ex, ey = bx - ax, by - ay
            ll = ex * ex + ey * ey
            if ll == 0:
                continue
            t = np.clip(((px - ax) * ex + (py - ay) * ey) / ll, 0, 1)
            qx = ax + t * ex
            qy = ay + t * ey
            d2 = (px - qx) ** 2 + (py - qy) ** 2
            m = d2 < best
            best = np.where(m, d2, best)
            bt = np.where(m, (L[i] + t * seg[i]) / L[-1], bt)
            bqx = np.where(m, qx, bqx)
            bqy = np.where(m, qy, bqy)
            bsg = np.where(m, np.sign(ex * (py - ay) - ey * (px - ax) + 1e-9), bsg)
        d = np.sqrt(best)
        self.d = np.full((S, S), 1e4, np.float32)
        self.t = np.zeros((S, S), np.float32)
        self.ux = np.zeros((S, S), np.float32)
        self.uy = np.zeros((S, S), np.float32)
        sl = (slice(y0, y1), slice(x0, x1))
        self.d[sl] = d
        self.t[sl] = bt
        safe = np.maximum(d, 1e-6)
        self.ux[sl] = (px - bqx) / safe
        self.uy[sl] = (py - bqy) / safe
        self.s = np.zeros((S, S), np.float32)
        self.s[sl] = d * bsg
        self.length = L[-1]


LIGHT = np.array([-0.45, -0.65, 0.62], np.float32)
LIGHT /= np.linalg.norm(LIGHT)


def tube(field: Field, half_w, base, light=LIGHT, ambient=0.38, diffuse=0.75,
         spec=0.55, shininess=28, rim=0.0, rim_col=None, flat=0.0):
    """Shade a round tube (cylinder with spherical caps). Returns rgb, alpha."""
    r = np.clip(field.d / half_w, 0, 1)
    if flat:
        r = np.clip((r - flat) / (1 - flat), 0, 1)
    nz = np.sqrt(np.clip(1 - r * r, 0, 1))
    nx = field.ux * r
    ny = field.uy * r
    ndl = np.clip(nx * light[0] + ny * light[1] + nz * light[2], 0, 1)
    # Blinn half vector with viewer at +z
    hv = light + np.array([0, 0, 1], np.float32)
    hv /= np.linalg.norm(hv)
    ndh = np.clip(nx * hv[0] + ny * hv[1] + nz * hv[2], 0, 1)
    if np.ndim(base) == 1:
        base = np.broadcast_to(base, (S, S, 3))
    col = base * (ambient + diffuse * ndl)[..., None]
    col = col + (spec * ndh ** shininess)[..., None]
    if rim and rim_col is not None:
        col = col + (rim * (r ** 4))[..., None] * rim_col
    alpha = coverage(field.d - half_w)
    return np.clip(col, 0, 1.2), alpha


def save(img: Image.Image, name: str):
    root = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
    out = os.path.join(root, "apps/desktop/src-tauri/icons/candidates")
    os.makedirs(out, exist_ok=True)
    path = os.path.join(out, name)
    img.save(path, optimize=True)
    print("wrote", path)
    return path


def base_tile(top_hex, bottom_hex, glow_hex=None, glow_pos=(0.5, 0.3), glow_r=0.6, glow_op=0.5):
    """Canvas with shadowed tile filled with a vertical gradient + glow."""
    cv = Canvas()
    sdf = tile_sdf()
    mask = coverage(sdf)
    drop_shadow(cv, mask)
    v = np.clip((Y - (C - TILE / 2)) / TILE, 0, 1)
    col = mix(hex2rgb(top_hex), hex2rgb(bottom_hex), v)
    if glow_hex:
        gx = C - TILE / 2 + glow_pos[0] * TILE
        gy = C - TILE / 2 + glow_pos[1] * TILE
        rr = np.sqrt((X - gx) ** 2 + (Y - gy) ** 2) / (glow_r * TILE)
        g = np.exp(-(rr ** 2) * 2.2) * glow_op
        col = mix(col, hex2rgb(glow_hex), g)
    return cv, sdf, mask, col


def finish(col, sdf, top=0.22, bottom=0.18):
    """Subtle inner rim: a thin highlight along the top edge, a faint dark
    line along the bottom edge - gives the tile a physical edge."""
    rim = smoothstep(-4.0, -0.5, sdf)
    v = np.clip((Y - (C - TILE / 2)) / TILE, 0, 1)
    up = (1 - smoothstep(0.0, 0.55, v)) * rim * top
    down = smoothstep(0.6, 1.0, v) * rim * bottom
    col = col + up[..., None] * (1 - col)
    col = col * (1 - down)[..., None]
    return col
