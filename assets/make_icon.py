"""Draws assets/icon.ico and icon.png: two streams joining into one. Needs Pillow."""
from PIL import Image, ImageDraw, ImageFilter
import os
S = 1024
PINK, BLUE = (240, 78, 134), (24, 176, 198)

def curve(x0, x1, y0, y1, n=400):
    for i in range(n + 1):
        t = i / n; u = 1 - t; k = (y1 - y0) * 0.6
        yield (u**3*x0 + 3*u*u*t*x0 + 3*u*t*t*x1 + t**3*x1,
               u**3*y0 + 3*u*u*t*(y0+k) + 3*u*t*t*(y1-k) + t**3*y1)

def draw_small():
    """No tile: at taskbar size the streams need all the room."""
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0)); d = ImageDraw.Draw(out); r = 138
    for x0, x1, c in ((150, S/2 - r - 6, PINK), (S-150, S/2 + r + 6, BLUE)):
        for x, y in list(curve(x0, x1, 170, 640)) + [(x1, 640 + i) for i in range(225)]:
            d.ellipse((x-r, y-r, x+r, y+r), fill=c)
    return out

def draw():
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle((24, 24, S-24, S-24), 230, fill=255)
    ground = Image.new("RGB", (S, S))
    d = ImageDraw.Draw(ground)
    for y in range(S):
        t = y / S
        d.line((0, y, S, y), fill=tuple(int(a + (b-a)*t) for a, b in zip((28, 78, 92), (9, 32, 40))))
    r = 76
    top, join, end = 235, 640, 800
    for x0, x1, c in ((250, S/2 - r, PINK), (S-250, S/2 + r, BLUE)):
        for x, y in list(curve(x0, x1, top, join)) + [(x1, join + i) for i in range(end - join)]:
            d.ellipse((x-r, y-r, x+r, y+r), fill=c)
    shine = Image.new("L", (S, S), 0); g = ImageDraw.Draw(shine)
    for x0, x1 in ((250, S/2 - r), (S-250, S/2 + r)):
        for x, y in curve(x0 - 30, x1 - 30, top, join):
            g.ellipse((x-9, y-9, x+9, y+9), fill=150)
    ground.paste((255, 255, 255), mask=shine.filter(ImageFilter.GaussianBlur(5)))
    edge = Image.new("L", (S, S), 0)
    ImageDraw.Draw(edge).rounded_rectangle((32, 32, S-32, S-32), 222, outline=90, width=10)
    ground.paste((255, 255, 255), mask=edge)
    out = ground.convert("RGBA"); out.putalpha(mask)
    return out

here = os.path.dirname(os.path.abspath(__file__))
big, tiny = draw(), draw_small()
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
frames = [(tiny if s <= 48 else big).resize((s, s), Image.LANCZOS) for s in sizes]
frames[-1].save(os.path.join(here, "icon.ico"), sizes=[(s, s) for s in sizes], append_images=frames[:-1])
tiny.resize((128, 128), Image.LANCZOS).save(os.path.join(here, "icon.png"))  # window and taskbar
sheet = Image.new("RGB", (620, 280), (32, 32, 32)); x = 10
for f in reversed(frames):
    if f.width in (256, 128, 48, 32, 24, 16):
        sheet.paste(f, (x, 10), f); x += f.width + 14
sheet.save(os.environ.get("SHEET", os.path.join(here, "sheet.png")))
