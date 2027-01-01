"""Draws the icons: two streams that meet and fill the tile, lit like
assets/liquid.frag. Needs Pillow and NumPy."""
from PIL import Image
import numpy as np
import os
S = 1024
NAVY = (0x12, 0x1A, 0x4A)
PHONE, WIFI = ((0xFF, 0x8F, 0x5E), (0xFF, 0x2F, 0x8E)), ((0x2F, 0xE6, 0xCD), (0x36, 0x70, 0xFF))
rgb = lambda c: np.array(c) / 255.0
step = lambda a, b, x: (lambda t: t * t * (3 - 2 * t))(np.clip((x - a) / (b - a), 0, 1))

def smin(a, b, k):
    h = np.maximum(k - abs(a - b), 0) / k
    return np.minimum(a, b) - h * h * k / 4

def liquid(x, y, r):
    """Distance to the liquid; x and y run from 0 to 1."""
    def stream(x0, x1):
        t = np.clip((y + 0.12) / 0.74, 0, 1)
        e = t * t * (3 - 2 * t)
        slope = (x1 - x0) * 6 * t * (1 - t) / 0.74
        return abs(x - x0 - (x1 - x0) * e) / np.sqrt(1 + slope ** 2) - r
    both = smin(stream(0.13, 0.5 - r * 0.9), stream(0.87, 0.5 + r * 0.9), 0.03)
    top = 0.68 + 0.012 * np.sin(x * 9 + 0.6)
    return smin(both, top - y, 0.16), top

def draw(small, tile=True):
    """Small sizes get thicker streams, or they would blur away."""
    r = 0.115 if small else 0.095
    y, x = np.mgrid[0:S, 0:S] / S
    d, top = liquid(x, y, r)
    gy, gx = np.gradient(d, 1 / S)
    deep = step(-0.10, 0.06, y - top)
    k = 1 - np.clip(-d / (r + (0.11 - r) * deep), 0, 1)
    long = np.maximum(np.hypot(gx, gy), 1)
    nx, ny = gx / long * k, gy / long * k
    nz = np.sqrt(np.maximum(1 - nx ** 2 - ny ** 2, 0.02))
    down = np.clip(y * 1.25 - 0.1 + 0.10 * np.sin(x * 11 + y * 7), 0, 1)[..., None]
    left, right = (rgb(c[0]) * (1 - down) + rgb(c[1]) * down for c in (PHONE, WIFI))
    m = step(-0.07, 0.07, x - 0.5 + 0.05 * np.sin(y * 16) * deep)[..., None]
    base = left * (1 - m) + right * m + 4 * m * (1 - m) * np.array([0.02, -0.10, 0.20])
    light = np.array([-0.45, -0.75, 0.62]); light /= np.linalg.norm(light)
    half = light + [0, 0, 1]; half /= np.linalg.norm(half)
    lit = np.clip(nx * light[0] + ny * light[1] + nz * light[2], 0, 1)
    gleam = np.clip(nx * half[0] + ny * half[1] + nz * half[2], 0, 1) ** 60
    col = base * (0.70 + 0.42 * lit)[..., None] + (gleam * 0.55)[..., None]
    a = np.clip(0.5 - d * S, 0, 1)[..., None]
    col = np.clip(col, 0, 1) * a + rgb(NAVY) * (1 - a)
    shape = np.ones((S, S))
    if tile:
        c, e = 0.23, 0.49
        qx, qy = abs(x - 0.5) - e + c, abs(y - 0.5) - e + c
        shape = np.clip(0.5 - (np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - c) * S, 0, 1)
    return Image.fromarray((np.dstack([col, shape]) * 255).round().astype("uint8"), "RGBA")

here = os.path.dirname(os.path.abspath(__file__))
res = os.path.join(here, "..", "android", "res")
big, tiny = draw(False), draw(True)
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
frames = [(tiny if s <= 48 else big).resize((s, s), Image.LANCZOS) for s in sizes]
frames[-1].save(os.path.join(here, "icon.ico"), sizes=[(s, s) for s in sizes], append_images=frames[:-1])
big.resize((256, 256), Image.LANCZOS).save(os.path.join(here, "icon.png"))  # window and README
big.resize((96, 96), Image.LANCZOS).save(os.path.join(res, "mipmap-xhdpi", "icon.png"))
# Android cuts its own shape out of the middle two thirds, so fill a larger square.
inner = draw(False, tile=False).convert("RGB").resize((288, 288), Image.LANCZOS)
pad = np.pad(np.asarray(inner), ((72, 72), (72, 72), (0, 0)), mode="edge")
os.makedirs(os.path.join(res, "drawable-xxxhdpi"), exist_ok=True)
Image.fromarray(pad).save(os.path.join(res, "drawable-xxxhdpi", "liquid.png"))
