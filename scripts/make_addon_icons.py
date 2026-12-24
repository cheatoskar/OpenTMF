"""Draws the pictures of the add-ons (crates/tmf-launcher/assets/addons/icons/<id>.png): own work, computed, no other pictures in it.
python make_addon_icons.py <folder>"""
import sys, os
import numpy as np
from PIL import Image

N, OUT = 768, 256
v = (np.arange(N) + .5) / N * 2 - 1
X, Y = np.meshgrid(v, -v)
R, A = np.hypot(X, Y), np.arctan2(Y, X)
c3 = lambda r, g, b: np.array([r, g, b], float)
sm = lambda a, b, x: (lambda t: t * t * (3 - 2 * t))(np.clip((x - a) / (b - a), 0, 1))
g = lambda d, w: np.exp(-(d / w) ** 2)
mul = lambda f, c: f[..., None] * c

def blur(im, r):
    f = np.fft.fftfreq(2 * N)
    k = np.exp(-2 * (np.pi * r) ** 2 * (f[:, None] ** 2 + f[None, :N + 1] ** 2))
    return np.stack([np.fft.irfft2(np.fft.rfft2(im[..., c], (2 * N, 2 * N)) * k, (2 * N, 2 * N))[:N, :N] for c in range(3)], -1)

def noise(x, y, seed=0):
    rng = np.random.default_rng(seed); t = rng.random((256, 256))
    xi, yi = np.floor(x).astype(int), np.floor(y).astype(int); fx, fy = x - xi, y - yi
    fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
    p = lambda i, j: t[(yi + j) % 256, (xi + i) % 256]
    return (p(0, 0) * (1 - fx) + p(1, 0) * fx) * (1 - fy) + (p(0, 1) * (1 - fx) + p(1, 1) * fx) * fy

def fbm(x, y, seed=0):
    return sum(noise(x * 2 ** k, y * 2 ** k, seed + k) * .5 ** (k + 1) for k in range(4))

def space(tint, seed, stars=70):
    im = mul(.020 * np.exp(-R * 1.3), tint) + c3(.0015, .0018, .0035)
    rng = np.random.default_rng(seed)
    for _ in range(stars):
        x, y, s, b = *(rng.random(2) * 2 - 1), rng.uniform(.004, .008), rng.uniform(.25, 1)
        im += mul(b * np.exp(-((X - x) ** 2 + (Y - y) ** 2) / s ** 2), c3(1, 1, 1))
    return im

def finish(im, bloom=.55):
    im = im + blur(np.clip(im, 0, 4), 10) * bloom * .7 + blur(np.clip(im, 0, 4), 38) * bloom * .22
    im = 1 - np.exp(-1.45 * np.clip(im, 0, None))
    return Image.fromarray((np.clip(im, 0, 1) ** (1 / 1.75) * 255).astype(np.uint8)).resize((OUT, OUT), Image.LANCZOS)

BLUE, ORANGE = c3(.10, .45, 1.9), c3(1.9, .62, .08)

def portal():
    im = space(c3(.25, .4, 1), 3)
    a = np.radians(-14); x, y = X * np.cos(a) - Y * np.sin(a), X * np.sin(a) + Y * np.cos(a)
    e = np.hypot(x / .50, y / .70); ang = np.arctan2(y / .70, x / .50); d = (e - 1) * .58
    side = sm(-.35, .35, x + .20 * np.sin(ang * 3 + 1))
    col = mul(1 - side, BLUE) + mul(side, ORANGE)
    swirl = .45 + 1.1 * fbm(ang * 2.6 + 12 - d * 9, e * 5 + 4, 5)
    # disc of light around the ring, seen from the side
    disc = np.hypot(x / 1.0, (y + .02) / .22)
    im += col * (g(disc - .80, .26) * swirl * .85 * sm(.98, 1.12, e))[..., None]
    im *= sm(.90, 1.02, e)[..., None]
    im += col * ((g(d, .10) * swirl * .85 + g(d, .042) * 1.0) * np.where(d < 0, sm(-.16, -.02, d), 1))[..., None]
    im += mul(g(d, .013) * 1.7, c3(1, 1, 1))
    return finish(im)

def kart():
    im = space(c3(.45, .3, 1), 8, 45)
    a = np.radians(20); x0, y0 = X - .16, Y + .02
    x, y = x0 * np.cos(a) + y0 * np.sin(a), (-x0 * np.sin(a) + y0 * np.cos(a)) / .60
    r, t = np.hypot(x, y) / .62, np.arctan2(y, x)
    green = c3(.12, 1.5, .28)
    # trail behind it
    along = -x; tail = sm(-.1, .5, along) * np.exp(-np.clip(along, 0, None) * 1.1)
    im += mul(tail * g(y, .42) * (.35 + 1.3 * fbm(x * 1.6, y * 9 + 20, 3)) * 1.5, green)
    thick = np.hypot(x, y + .13) / .62
    im = np.where(((thick < 1) & (r >= 1))[..., None], c3(.05, .055, .07) + .10 * sm(.2, 1, x)[..., None], im)
    spoke = np.abs((t + .25) / (2 * np.pi / 5) % 1 - .5) * 2
    light = .55 + .45 * np.cos(t - 2.2)
    f = np.zeros((N, N, 3)) + c3(.015, .02, .025)
    f = np.where((spoke > .50)[..., None], mul(.12 + .62 * light * (1 - .4 * r), green * .7), f)
    f = np.where(((spoke > .44) & (spoke <= .50))[..., None], mul(.5 + light, c3(.5, .75, .55)), f)
    f = np.where((r > .76)[..., None], mul(.06 + .85 * light ** 2 + .5 * g(r - .88, .035), c3(.80, .86, .95)), f)
    f = np.where((r < .27)[..., None], mul(.10 + .7 * light + 1.2 * g(np.hypot(x + .05, y - .07), .05), c3(.85, .9, 1)), f)
    f = np.where((r < .14)[..., None], mul(.6 + light, green), f)
    m = 1 - sm(.985, 1.0, r); im = im * (1 - m[..., None]) + f * m[..., None]
    im += mul(g((r - 1.0) * .6, .035) * .8, green)
    rng = np.random.default_rng(4)
    for _ in range(26):
        q, w = rng.uniform(.35, 1.2), rng.uniform(-.55, .55)
        px, py = .16 - q * np.cos(a) - w * .3, -.02 - q * np.sin(a) + w * .55
        dx, dy = X - px, Y - py; l, k = dx * np.cos(a) + dy * np.sin(a), -dx * np.sin(a) + dy * np.cos(a)
        im += mul(np.exp(-(l / .05) ** 2 - (k / .009) ** 2) * rng.uniform(.6, 2.2), c3(1.2, 1.3, .5))
    return finish(im, .4)

def firstperson():
    im = space(c3(.1, .8, .9), 11, 40); h = .10
    im *= (Y > h)[..., None]
    sky = c3(.10, .95, 1.1)
    im += mul(g(np.where(Y > h, Y - h, 0), .16) * np.exp(-np.abs(X) * 1.4) * (Y > h) * .75, sky)
    z = .16 / np.clip(h - Y, 1e-3, None); gx = X * z * 1.9; road = Y < h
    fade = np.exp(-z * .22)
    im += mul(road * (.010 + .022 * fade), c3(.45, .7, .8))
    for e in (-1.05, 1.05):
        im += mul(road * g((gx - e) / z, .030) * (.7 + 1.6 * fade), c3(.25, 1.5, 1.6))
    im += mul(road * g(gx / z, .020) * ((z * 1.1 + .2) % 1 < .55) * 1.6, c3(1.2, 1.35, 1.3))
    ray = noise(A * 14 + 40, R * 0 + 3.3, 2) ** 5
    im += mul(ray * sm(.35, 1.1, np.hypot(X, Y - h)) * .8 * (Y > h - .04), sky)
    im += mul(g(np.hypot(X, (Y - h) * 1.3), .10) * 3.2, c3(.9, 1.2, 1.2))
    # opening of the helmet
    q = (np.abs(X / .93) ** 3.2 + np.abs((Y - .04) / .70) ** 3.2) ** (1 / 3.2)
    im = im * (1 - sm(.97, 1.0, q))[..., None] + mul(sm(.97, 1.0, q) * (.006 + .022 * sm(-1, 1, Y)), c3(.45, .75, .85))
    im += mul(g(q - .985, .013) * (.35 + .9 * sm(-.6, .9, Y)), c3(.4, 1.1, 1.2))
    return finish(im)

def coop():
    im = space(c3(.9, .35, .5), 21)
    for s, col, hot in ((1, c3(1.9, .42, .10), c3(1.4, 1.1, .5)), (-1, c3(.08, .60, 1.9), c3(.7, 1.2, 1.4))):
        x, y = X * s, Y * s; hx, hy = .44, .16
        t = np.arctan2(y, x); t0 = np.arctan2(hy, hx)
        back = (t - t0) % (2 * np.pi); arc = back / np.pi
        rad = .47 + .10 * arc
        w = .19 * np.clip(1.08 - arc, .02, 1) ** .8
        tail = g(R - rad, w) * np.clip(1 - arc, 0, 1) ** .9 * (arc < 1)
        im += mul(tail * (.35 + 1.5 * fbm(back * 2.4 - R * 3, R * 9 + 7 * s + 30, 6)) * 1.5 * sm(0, .16, arc), col)
        q = np.hypot(x - hx, y - hy)
        im += mul(g(q, .20) * 1.0, col) + mul(g(q, .105) * 1.9, hot)
    return finish(im, .5)

def collision():
    im = space(c3(1, .45, .15), 31, 40); hot, red = c3(1.6, 1.05, .45), c3(1.8, .42, .06)
    for s in (-1, 1):
        x = X * s
        im += mul(sm(.02, .25, x) * np.exp(-x * .9) * g(Y - .02 * s, .05 + .15 * np.clip(x, 0, 1)) *
                  (.3 + 1.5 * fbm(x * 2, Y * 12 + 9, 7 + s)) * 1.6, red if s < 0 else c3(.45, .7, 1.7))
    ray = noise(A * 5.5 + 50, R * .4 + 2, 14) ** 3 * 2.2
    im += mul(ray * np.exp(-R * 3.4) * 1.5, hot)
    im += mul(g(np.hypot(X * 1.9, Y * .95), .13) * 3 + g(np.hypot(X * 6, Y), .30) * 1.3, c3(1.3, 1.1, .8))
    rng = np.random.default_rng(12)
    for _ in range(34):
        a, q = rng.uniform(0, 2 * np.pi), rng.uniform(.34, .92); s = rng.uniform(.6, 1.4)
        dx, dy = X - q * np.cos(a), Y - q * np.sin(a)
        l, k = dx * np.cos(a) + dy * np.sin(a), -dx * np.sin(a) + dy * np.cos(a)
        im += mul(np.exp(-(l / (.06 * s)) ** 2 - (k / (.011 * s)) ** 2) * 2.2, hot)
    return finish(im)

def track3d():
    im = space(c3(.7, .3, 1), 41); green = c3(1.05, .30, 1.9)
    n = 1500; t = np.linspace(0, 1, n)
    u = np.clip((t - .27) / .46, 0, 1); an = u * 2 * np.pi
    px = np.where(t < .27, -1.5 + t / .27 * 1.5, np.where(t > .73, (t - .73) / .27 * 1.5, .46 * np.sin(an)))
    py = -.44 + .46 * (1 - np.cos(an)); pz = (t - .5) * 1.15
    p = np.stack([px, py, pz], -1); d = np.gradient(p, axis=0)
    up = np.stack([-np.sin(an), np.cos(an), 0 * an], -1)
    side = np.cross(d, up); side /= np.linalg.norm(side, axis=1)[:, None]
    ca, sa, cb, sb = np.cos(.62), np.sin(.62), np.cos(.26), np.sin(.26)
    def view(q):
        x, z = q[:, 0] * ca + q[:, 2] * sa, -q[:, 0] * sa + q[:, 2] * ca
        y, z = q[:, 1] * cb - z * sb, q[:, 1] * sb + z * cb
        k = 3.1 / (3.1 - z); return np.stack([x * k * 1.28 + .02, y * k * 1.28 + .02, z], -1)
    depth = np.full((N, N), -9.0); col = np.zeros((N, N, 3)); W = .235
    for w in np.linspace(-1, 1, 190):
        q = view(p + side * (w * W))
        f = np.repeat(q, 3, 0); f[1::3] = (q + np.roll(q, -1, 0)) / 2; f[2::3] = f[1::3]; f[-3:] = f[-4]
        ix, iy = ((f[:, 0] + 1) / 2 * N).astype(int), ((1 - f[:, 1]) / 2 * N).astype(int)
        shade = .5 + .5 * np.repeat(up[:, 1], 3)
        c = mul(.018 + .075 * shade, c3(.72, .66, .95))
        if abs(w) > .84: c = np.tile(green * 1.25, (len(f), 1))
        elif abs(w) < .05: c = np.where((np.repeat(t, 3) * 34 % 1 < .5)[:, None], c3(1.1, 1.2, 1.1), c)
        for ox in (0, 1):
            for oy in (0, 1):
                a, b = ix + ox, iy + oy; ok = (a >= 0) & (a < N) & (b >= 0) & (b < N)
                a, b, z, cc = a[ok], b[ok], f[ok, 2], c[ok]
                m = z > depth[b, a] - .002; depth[b[m], a[m]] = z[m]; col[b[m], a[m]] = cc[m]
    im = np.where((depth > -9)[..., None], col, im)
    return finish(im, .5)

def football():
    im = space(c3(.2, 1, .5), 51, 45); cx, cy, rr = .12, .08, .60; green = c3(.15, 1.5, .55)
    a = np.radians(28); lx, ly = (X - cx) * np.cos(a) + (Y - cy) * np.sin(a), -(X - cx) * np.sin(a) + (Y - cy) * np.cos(a)
    im += mul(sm(.05, .6, -lx) * np.exp(-np.clip(-lx, 0, None) * .9) * g(ly, .44) * (.2 + 1.5 * fbm(lx * 1.3, ly * 8 + 30, 9)) * 1.4, green)
    x, y = (X - cx) / rr, (Y - cy) / rr; r2 = x * x + y * y; z = np.sqrt(np.clip(1 - r2, 0, 1)); n = np.stack([x, y, z], -1)
    f = (1 + 5 ** .5) / 2
    ico = np.array([(0, i, j * f) for i in (-1, 1) for j in (-1, 1)] + [(i, j * f, 0) for i in (-1, 1) for j in (-1, 1)] + [(j * f, 0, i) for i in (-1, 1) for j in (-1, 1)], float)
    ico /= np.linalg.norm(ico[0]); inv = 1 / f
    dod = np.array([(i, j, k) for i in (-1, 1) for j in (-1, 1) for k in (-1, 1)] + [(i * inv, 0, j * f) for i in (-1, 1) for j in (-1, 1)]
                   + [(0, j * f, i * inv) for i in (-1, 1) for j in (-1, 1)] + [(j * f, i * inv, 0) for i in (-1, 1) for j in (-1, 1)], float)
    dod /= np.linalg.norm(dod[0])
    q = lambda ax, w: (lambda c, s: np.array(dict(x=[[1, 0, 0], [0, c, -s], [0, s, c]], y=[[c, 0, s], [0, 1, 0], [-s, 0, c]])[ax]))(np.cos(w), np.sin(w))
    m = n @ (q('x', .42) @ q('y', -.33))
    pent, hexa = m @ ico.T, np.sort(m @ dod.T, -1)
    # planes of the truncated icosahedron: pentagons lie a little further out than hexagons
    P = pent.max(-1) / .9393; H = hexa[..., -1] / .9149
    black = sm(-.004, .004, P - H); seam = g(hexa[..., -1] - hexa[..., -2], .016) * (1 - black)
    L = np.array([-.45, .72, .53]); lam = np.clip(n @ L, 0, 1); rim = (1 - z) ** 2.4
    base = mul(1 - black, c3(.95, .98, 1)) + mul(black, c3(.02, .025, .035))
    s = base * (.03 + .80 * lam * (1 - .75 * seam))[..., None] + mul(rim * 1.1 * sm(-.9, .7, x - y * .4), green)
    s += mul(np.clip(n @ (np.array([-.24, .39, .89])), 0, 1) ** 60 * .9, c3(1, 1, 1))
    k = 1 - sm(.985, 1.0, np.sqrt(r2)); im = im * (1 - k[..., None]) + s * k[..., None]
    return finish(im, .35)

def machines():
    im = space(c3(1, .75, .2), 61, 0); lightc = c3(.35, 1.1, 1.7); gap = .20
    floor = Y < -.62
    ray = .35 + .9 * noise(np.arctan2(Y + .1, X) * 9 + 30, R * 0 + 1, 8)
    im += mul(g(np.clip(np.abs(X) - gap, 0, None), .05) * (.55 + .8 * np.exp(-((Y + .05) / .45) ** 2)) * (~floor) * (Y < .62), c3(.35, .95, 1.5))
    x = np.abs(X); door = (x > gap) & (x < .86) & (Y < .62) & ~floor
    lit = np.exp(-(x - gap) * 3.2)
    panel = .022 + .020 * (Y + .6) + .10 * lit
    groove = np.minimum(np.abs((Y + .62) % .413 - .0), np.abs(x - .56)) < .012
    p = mul(np.where(groove, .004, panel), c3(.62, .72, .86))
    edge = x < gap + .16; stripe = ((x + Y) * 5.2 % 1) < .5
    p = np.where(edge[..., None], np.where(stripe[..., None], mul(.20 + .75 * lit, c3(1.5, .85, .04)), c3(.004, .004, .006)), p)
    im = np.where(door[..., None], p, im)
    frame = ((x >= .86) & (x < .97) & (Y < .74) & ~floor) | ((x < .97) & (Y >= .62) & (Y < .74))
    im = np.where(frame[..., None], mul(.020 + .045 * sm(-.6, .8, Y), c3(.7, .8, .95)), im)
    im += mul(g(np.hypot(np.clip(x - .30, 0, None), Y - .68), .018) * 2, c3(.2, 1.6, .5))
    fl = np.exp(-np.clip(x - gap - (-.62 - Y) * .75, 0, None) * 9) * np.exp((Y + .62) * 1.6)
    im = np.where(floor[..., None], mul(.004 + .55 * fl, lightc), im)
    im += mul(g(x, .34) * ray * .10 * (Y < .62), lightc)
    return finish(im, .5)

def draw(k):
    return globals()[k]()

if __name__ == '__main__':
    out = sys.argv[1]; os.makedirs(out, exist_ok=True)
    pick = sys.argv[2:] or ['kart', 'portal', 'coop', 'firstperson', 'track3d', 'collision', 'football', 'machines']
    from concurrent.futures import ProcessPoolExecutor
    with ProcessPoolExecutor(3) as pool:
        for k, im in zip(pick, pool.map(draw, pick)):
            im.save(f'{out}/{k}.png', optimize=True)
