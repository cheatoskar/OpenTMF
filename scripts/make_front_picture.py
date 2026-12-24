"""Draws the first page's picture in the main menu (assets/brand/opentmf-front.jpg): own work, computed, with the app icon.
Without an icon: only the light, for the launcher's start (assets/brand/opentmf-light.jpg).
python make_front_picture.py <out.jpg> [icon-1024.png]"""
import sys
import numpy as np
from PIL import Image

W, H, S = 960, 540, 2
x = (np.arange(W * S) + .5) / S - W / 2
y = (np.arange(H * S) + .5) / S - H / 2
X, Y = np.meshgrid(x, y)
rng = np.random.default_rng(11)
g = lambda d, w: np.exp(-(d / w) ** 2)
sm = lambda a, b, t: (lambda u: u * u * (3 - 2 * u))(np.clip((t - a) / (b - a), 0, 1))
mul = lambda f, *c: f[..., None] * np.array(c, float)

R, A = np.hypot(X, Y * 1.15), np.arctan2(Y * 1.15, X)
im = mul(np.ones_like(X), .035, .028, .085) + mul(g(R, 420), .10, .065, .27) + mul(g(X + 330, 300) * g(Y - 190, 220), .02, .08, .20)
im += mul(g(X - 340, 280) * g(Y + 190, 200), .11, .03, .17)
# Streaks of light that rush past the logo.
for _ in range(190):
    a, r0, n = rng.uniform(-np.pi, np.pi), rng.uniform(130, 430), rng.uniform(50, 260)
    d = np.abs(np.angle(np.exp(1j * (A - a)))) * R
    along = sm(r0, r0 + n * .75, R) * (1 - sm(r0 + n * .85, r0 + n, R))
    w = rng.uniform(.5, 1.7) * (.35 + R / 420)
    c = [(.49, .38, 1.), (.66, .60, 1.), (.30, .62, 1.), (1., 1., 1.)][rng.choice(4, p=[.45, .27, .18, .10])]
    im += mul((g(d, w) + .16 * g(d, w * 6)) * along * rng.uniform(.18, .85), *c)
half, icon = 104, sys.argv[2] if len(sys.argv) > 2 else None
box = np.hypot(np.maximum(np.abs(X) - half + 25, 0), np.maximum(np.abs(Y) - half + 25, 0)) - 25
if icon:
    im += mul(np.exp(-np.maximum(box, 0) / 34) * .55 + np.exp(-np.maximum(box, 0) / 9) * .5, .43, .33, .95)
im *= (1 - .45 * sm(330, 620, R))[..., None]
im = Image.fromarray((np.clip(1 - np.exp(-1.25 * im), 0, 1) ** .9 * 255 + .5).astype(np.uint8)).convert("RGBA")
if icon:
    icon = Image.open(icon).convert("RGBA").resize((2 * half * S,) * 2, Image.LANCZOS)
    im.alpha_composite(icon, ((W // 2 - half) * S, (H // 2 - half) * S))
    im = im.resize((W, H), Image.LANCZOS)
im.convert("RGB").save(sys.argv[1], quality=90 if icon else 84)
