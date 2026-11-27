"""Process the pig artwork into animation sprite frames for the desktop pet.

Pipeline:
  1. Remove the pink background (two-tone: light pink + darker rose circle)
     via edge-seeded flood classification, then eat the anti-alias halo.
  2. Drop the watermark (keep only the largest connected foreground component).
  3. Crop to the pig, then synthesize animation frames:
       idle, blink, tilt-left, tilt-right, squash(happy)
     All frames share ONE canvas, anchored bottom-center so feet stay planted.
  4. Binarize alpha (color-key rendering needs hard edges), fill transparent
     pixels with magenta (0xFF00FF), quantize to a palette PNG (small embed).
"""
import os
from collections import deque

from PIL import Image, ImageDraw

SRC = r"C:\WoS_AI\pi-agent\assets\pig_src.png"
OUT = r"C:\WoS_AI\pi-agent\assets\frames"
MAGENTA = (255, 0, 255)
TARGET_H = 300  # sprite canvas height in px (2x the default on-screen size)

os.makedirs(OUT, exist_ok=True)

img = Image.open(SRC).convert("RGB")
W, H = img.size
px = img.load()


def dist(a, b):
    return ((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2 + (a[2] - b[2]) ** 2) ** 0.5


# --- 1. background classification -----------------------------------------
# Two background tones sampled from corners/edges (avoid the watermark strip).
c_light = px[W - 3, 5]
c_rose = px[3, 5]
# if both corners happen to be the same tone, grab rose from left-middle
if dist(c_light, c_rose) < 20:
    c_rose = px[3, H // 2]

TOL = 48
HALO_TOL = 78


def is_bg_color(p):
    return dist(p, c_light) < TOL or dist(p, c_rose) < TOL


fg = [[True] * W for _ in range(H)]  # True = foreground (pig) until proven bg

# flood from every border pixel that looks like background
seen = [[False] * W for _ in range(H)]
dq = deque()
for x in range(W):
    for y in (0, 1, H - 1, H - 2):
        if is_bg_color(px[x, y]) and not seen[y][x]:
            seen[y][x] = True
            fg[y][x] = False
            dq.append((x, y))
for y in range(H):
    for x in (0, 1, W - 1, W - 2):
        if is_bg_color(px[x, y]) and not seen[y][x]:
            seen[y][x] = True
            fg[y][x] = False
            dq.append((x, y))

while dq:
    x, y = dq.popleft()
    for nx, ny in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
        if 0 <= nx < W and 0 <= ny < H and not seen[ny][nx]:
            if is_bg_color(px[nx, ny]):
                seen[ny][nx] = True
                fg[ny][nx] = False
                dq.append((nx, ny))

# eat the anti-alias halo: two dilation passes of bg into fg, but only where
# the pixel is fairly close to a bg tone (never touches the dark outline)
for _ in range(2):
    border = []
    for y in range(1, H - 1):
        row = fg[y]
        for x in range(1, W - 1):
            if row[x] and (not fg[y][x - 1] or not fg[y][x + 1]
                           or not fg[y - 1][x] or not fg[y + 1][x]):
                p = px[x, y]
                if dist(p, c_light) < HALO_TOL or dist(p, c_rose) < HALO_TOL:
                    border.append((x, y))
    for x, y in border:
        fg[y][x] = False

# --- 2. keep largest connected foreground component (drops watermark) -----
lab = [[0] * W for _ in range(H)]
best_id, best_n = 0, 0
cur = 0
for y in range(H):
    for x in range(W):
        if fg[y][x] and lab[y][x] == 0:
            cur += 1
            n = 0
            dq.append((x, y))
            lab[y][x] = cur
            while dq:
                cx, cy = dq.popleft()
                n += 1
                for nx, ny in ((cx + 1, cy), (cx - 1, cy), (cx, cy + 1), (cx, cy - 1)):
                    if 0 <= nx < W and 0 <= ny < H and fg[ny][nx] and lab[ny][nx] == 0:
                        lab[ny][nx] = cur
                        dq.append((nx, ny))
            if n > best_n:
                best_n, best_id = n, cur

alpha = [[255 if lab[y][x] == best_id else 0 for x in range(W)] for y in range(H)]

# --- 3. crop to content ----------------------------------------------------
min_x, max_x, min_y, max_y = W, -1, H, -1
for y in range(H):
    for x in range(W):
        if alpha[y][x]:
            if x < min_x: min_x = x
            if x > max_x: max_x = x
            if y < min_y: min_y = y
            if y > max_y: max_y = y
print(f"pig bbox: x {min_x}..{max_x}  y {min_y}..{max_y}  ({max_x-min_x+1}x{max_y-min_y+1})")

pig_rgba = Image.new("RGBA", (max_x - min_x + 1, max_y - min_y + 1))
pp = pig_rgba.load()
for y in range(pig_rgba.height):
    for x in range(pig_rgba.width):
        sx, sy = x + min_x, y + min_y
        pp[x, y] = px[sx, sy][0], px[sx, sy][1], px[sx, sy][2], alpha[sy][sx]

# scale so the pig body is TARGET_H tall
scale = TARGET_H / pig_rgba.height
new_w = max(1, int(round(pig_rgba.width * scale)))
pig_rgba = pig_rgba.resize((new_w, TARGET_H), Image.LANCZOS)

# body colour = most common colour in the middle band (for blink eyelids)
from collections import Counter
cnt = Counter()
for y in range(int(TARGET_H * 0.55), int(TARGET_H * 0.75), 3):
    for x in range(0, new_w, 3):
        r, g, b, a = pig_rgba.getpixel((x, y))
        if a > 200:
            cnt[(r // 8 * 8, g // 8 * 8, b // 8 * 8)] += 1
body = cnt.most_common(1)[0][0]
outline = (62, 35, 35)
print("body colour:", body)


# --- frame synthesis -------------------------------------------------------
def binarize_and_fill(rgba: Image.Image) -> Image.Image:
    """hard alpha edges + magenta fill, returned as P-mode PNG-ready RGB"""
    out = Image.new("RGB", rgba.size, MAGENTA)
    src = rgba.load()
    dst = out.load()
    w, h = rgba.size
    for y in range(h):
        for x in range(w):
            r, g, b, a = src[x, y]
            if a >= 128:
                dst[x, y] = (r, g, b)
    return out


def make_blink(base: Image.Image) -> Image.Image:
    """cover the two white eye blobs with body-colour lids + lash arcs"""
    w, h = base.size
    p = base.load()
    # find near-white pixels in the upper half -> eye whites
    xs_l, xs_r = [], []
    for y in range(0, int(h * 0.55)):
        for x in range(w):
            r, g, b, a = p[x, y]
            if a > 200 and r > 235 and g > 235 and b > 235:
                (xs_l if x < w / 2 else xs_r).append((x, y))
    out = base.copy()
    d = ImageDraw.Draw(out)
    for pts in (xs_l, xs_r):
        if not pts:
            continue
        xs = [q[0] for q in pts]
        ys = [q[1] for q in pts]
        ex0, ex1, ey0, ey1 = min(xs), max(xs), min(ys), max(ys)
        cx, cy = (ex0 + ex1) / 2, (ey0 + ey1) / 2
        rw, rh = (ex1 - ex0) / 2 + 2, (ey1 - ey0) / 2 + 2
        d.ellipse([cx - rw, cy - rh, cx + rw, cy + rh], fill=body + (255,))
        # closed-eye lash: a downward arc across the lid
        d.arc([cx - rw * 0.8, cy - rh * 0.5, cx + rw * 0.8, cy + rh * 0.9],
              start=15, end=165, fill=outline + (255,), width=max(3, int(rh * 0.22)))
    return out


def anchored_canvas(frames: dict, pad=14):
    """one shared canvas, every frame anchored bottom-center"""
    cw = max(f.width for f in frames.values()) + pad * 2
    ch = max(f.height for f in frames.values()) + pad * 2
    canvas = {}
    for name, f in frames.items():
        c = Image.new("RGBA", (cw, ch), (0, 0, 0, 0))
        ox = (cw - f.width) // 2
        oy = ch - pad - f.height  # bottom aligned
        c.paste(f, (ox, oy), f)
        canvas[name] = c
    return canvas


idle = pig_rgba
blink = make_blink(pig_rgba)
tilt_l = pig_rgba.rotate(4, resample=Image.BICUBIC, expand=True)
tilt_r = pig_rgba.rotate(-4, resample=Image.BICUBIC, expand=True)
sw, sh = pig_rgba.size
squash = pig_rgba.resize((int(sw * 1.07), int(sh * 0.93)), Image.LANCZOS)

canvas = anchored_canvas({
    "idle": idle, "blink": blink, "tilt_l": tilt_l,
    "tilt_r": tilt_r, "squash": squash,
})
print("canvas:", list(canvas.values())[0].size)

# NOTE: no palette quantization — the magenta color-key must stay EXACT
# (255,0,255) or the layered-window transparency breaks. Flat magenta areas
# compress to almost nothing in PNG anyway.
for name, c in canvas.items():
    rgb = binarize_and_fill(c)
    path = os.path.join(OUT, f"{name}.png")
    rgb.save(path, optimize=True)
    print(f"  {name}.png  {os.path.getsize(path)//1024} KB")

print("done")
