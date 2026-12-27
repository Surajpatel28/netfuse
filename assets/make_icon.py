"""Draws assets/icon.ico and icon.png: the split speed bar. Needs Pillow."""
from PIL import Image, ImageDraw
import os
S = 1024
TILE, AMBER, BLUE = "#1D1E20", "#FFB65E", "#78AEFF"

def draw(small):
    """Small sizes get a taller bar, or it would be a thin smudge."""
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0)); d = ImageDraw.Draw(out)
    d.rounded_rectangle((24, 24, S-24, S-24), 200, fill=TILE)
    x0, x1, h, gap = (130, S-130, 210, 30) if small else (190, S-190, 130, 20)
    split, y0, y1 = x0 + (x1-x0) * 0.42, S/2 - h, S/2 + h
    d.rounded_rectangle((x0, y0, split - gap, y1), 60, fill=AMBER)
    d.rounded_rectangle((split + gap, y0, x1, y1), 60, fill=BLUE)
    return out

here = os.path.dirname(os.path.abspath(__file__))
big, tiny = draw(False), draw(True)
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
frames = [(tiny if s <= 48 else big).resize((s, s), Image.LANCZOS) for s in sizes]
frames[-1].save(os.path.join(here, "icon.ico"), sizes=[(s, s) for s in sizes], append_images=frames[:-1])
tiny.resize((128, 128), Image.LANCZOS).save(os.path.join(here, "icon.png"))  # window and taskbar
big.resize((96, 96), Image.LANCZOS).save(os.path.join(here, "..", "android", "res", "mipmap-xhdpi", "icon.png"))
