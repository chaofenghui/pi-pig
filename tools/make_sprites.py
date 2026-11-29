"""Draw a kawaii chibi pig from scratch (vector shapes, supersampled).

Replaces the old photo-derived sprite: bigger head, huge sparkly eyes,
blush cheeks, tiny snout, stubby feet, soft outlines, pastel palette.
Synthesizes the five animation frames the pet core expects:
  idle, blink, tilt_l, tilt_r, squash(happy)
All frames share ONE canvas anchored bottom-center so feet stay planted.

Outputs:
  assets/frames/*.png          magenta color-key (Windows layered window)
  android/assets/frames/*.png  real alpha (Android bitmap)
"""
import math
import os

from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT_WIN = os.path.join(ROOT, "assets", "frames")
OUT_AND = os.path.join(ROOT, "android", "assets", "frames")
os.makedirs(OUT_WIN, exist_ok=True)
os.makedirs(OUT_AND, exist_ok=True)

SS = 3                      # supersample factor
CW, CH = 340, 360           # final canvas
W, H = CW * SS, CH * SS
MAGENTA = (255, 0, 255)

BODY = (255, 205, 214)
BODY_DARK = (247, 178, 192)
BELLY = (255, 228, 233)
OUTLINE = (140, 82, 96)
SNOUT = (250, 168, 186)
NOSTRIL = (196, 106, 128)
BLUSH = (255, 150, 170)
EYE = (66, 44, 54)
MOUTH = (166, 92, 110)
INNER_EAR = (250, 160, 180)


def s(v):
    return int(round(v * SS))


def ell(d, cx, cy, rx, ry, fill, outline=None, ow=0):
    d.ellipse([s(cx - rx), s(cy - ry), s(cx + rx), s(cy + ry)],
              fill=fill, outline=outline, width=s(ow) if ow else 0)


def draw_pig(blink=False, happy=False):
    """Return an RGBA image of the pig on transparent bg, canvas W×H."""
    img = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    cx = CW / 2

    # ── tail (little curl behind, right side) ──
    d.arc([s(cx + 96), s(238), s(cx + 132), s(272)], 200, 420,
          fill=OUTLINE, width=s(4))
    d.arc([s(cx + 100), s(242), s(cx + 128), s(268)], 200, 420,
          fill=BODY_DARK, width=s(2))

    # ── feet (stubby, behind body bottom) ──
    for fx in (cx - 52, cx + 52):
        ell(d, fx, 330, 26, 16, BODY_DARK, OUTLINE, 3)

    # ── body (pear shape) ──
    ell(d, cx, 268, 96, 78, BODY, OUTLINE, 4)
    ell(d, cx, 284, 62, 48, BELLY)

    # ── arms (tiny nubs) ──
    ell(d, cx - 92, 262, 18, 26, BODY, OUTLINE, 3)
    ell(d, cx + 92, 262, 18, 26, BODY, OUTLINE, 3)

    # ── ears (rounded triangles via polygon + ellipse caps) ──
    for side in (-1, 1):
        ex = cx + side * 66
        pts = [(s(ex - 26), s(96)), (s(ex + 26), s(96)),
               (s(ex + side * 10), s(34))]
        d.polygon(pts, fill=BODY, outline=OUTLINE, width=s(3))
        ell(d, ex + side * 8, 52, 14, 16, BODY)
        ell(d, ex + side * 6, 66, 12, 16, INNER_EAR)

    # ── head (big!) ──
    ell(d, cx, 150, 108, 96, BODY, OUTLINE, 4)

    # ── blush ──
    ell(d, cx - 74, 186, 20, 12, BLUSH)
    ell(d, cx + 74, 186, 20, 12, BLUSH)

    # ── eyes ──
    if blink or happy:
        # closed happy arcs  ^ ^
        for side in (-1, 1):
            ex = cx + side * 46
            d.arc([s(ex - 18), s(150), s(ex + 18), s(182)],
                  200, 340, fill=EYE, width=s(6))
    else:
        for side in (-1, 1):
            ex = cx + side * 46
            ell(d, ex, 164, 17, 21, EYE)
            ell(d, ex - 5, 156, 6, 7, (255, 255, 255))     # big sparkle
            ell(d, ex + 6, 172, 3, 3, (255, 255, 255))     # small sparkle

    # ── snout ──
    ell(d, cx, 196, 30, 21, SNOUT, OUTLINE, 3)
    ell(d, cx - 11, 196, 5, 8, NOSTRIL)
    ell(d, cx + 11, 196, 5, 8, NOSTRIL)

    # ── mouth (little w smile under snout) ──
    d.arc([s(cx - 16), s(214), s(cx), s(228)], 20, 160, fill=MOUTH, width=s(3))
    d.arc([s(cx), s(214), s(cx + 16), s(228)], 20, 160, fill=MOUTH, width=s(3))

    return img.resize((CW, CH), Image.LANCZOS)


def anchored(frames, pad=10):
    """One shared canvas, every frame anchored bottom-center."""
    w = max(f.width for f in frames.values()) + pad * 2
    h = max(f.height for f in frames.values()) + pad * 2
    out = {}
    for name, f in frames.items():
        c = Image.new("RGBA", (w, h), (0, 0, 0, 0))
        c.paste(f, ((w - f.width) // 2, h - pad - f.height), f)
        out[name] = c
    return out


idle = draw_pig()
blink = draw_pig(blink=True)
happy = draw_pig(happy=True)
tilt_l = idle.rotate(5, resample=Image.BICUBIC, expand=True)
tilt_r = idle.rotate(-5, resample=Image.BICUBIC, expand=True)
sw, sh = idle.size
squash = happy.resize((int(sw * 1.06), int(sh * 0.94)), Image.LANCZOS)

canvas = anchored({"idle": idle, "blink": blink, "tilt_l": tilt_l,
                   "tilt_r": tilt_r, "squash": squash})
print("canvas:", list(canvas.values())[0].size)

for name, c in canvas.items():
    # Android: real alpha
    c.save(os.path.join(OUT_AND, f"{name}.png"), optimize=True)
    # Windows: hard alpha + magenta color-key
    rgb = Image.new("RGB", c.size, MAGENTA)
    px = c.load()
    rp = rgb.load()
    for y in range(c.height):
        for x in range(c.width):
            r, g, b, a = px[x, y]
            if a >= 128:
                rp[x, y] = (r, g, b)
    rgb.save(os.path.join(OUT_WIN, f"{name}.png"), optimize=True)
    print(f"  {name}.png")

print("done")