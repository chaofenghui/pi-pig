"""Locate facial landmarks in the pig sprite so GDI accessories can be placed.

Reports positions as NORMALIZED fractions of the canvas (x/w, y/h), which is what
main.rs needs: it draws the sprite into an arbitrary rect, so absolute pixels are
useless but fractions scale correctly.

Method: find connected components of near-white pixels (the eye sclera) and of
dark pixels that are ENCLOSED by body (the pupils), rather than thresholding
globally — a global dark-pixel test also matches the body outline and gives
nonsense centroids.
"""
import sys
from collections import deque
from pathlib import Path

from PIL import Image

FRAMES = Path(__file__).resolve().parent.parent / "assets" / "frames"
MAGENTA = (255, 0, 255)


def close(a, b, tol):
    return all(abs(x - y) <= t for x, y, t in zip(a, b, tol))


def components(mask, w, h, min_size=20):
    """Flood-fill connected components of True pixels in `mask`."""
    seen = [[False] * w for _ in range(h)]
    out = []
    for sy in range(h):
        for sx in range(w):
            if not mask[sy][sx] or seen[sy][sx]:
                continue
            q = deque([(sx, sy)])
            seen[sy][sx] = True
            pts = []
            while q:
                x, y = q.popleft()
                pts.append((x, y))
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = x + dx, y + dy
                    if 0 <= nx < w and 0 <= ny < h and mask[ny][nx] and not seen[ny][nx]:
                        seen[ny][nx] = True
                        q.append((nx, ny))
            if len(pts) >= min_size:
                out.append(pts)
    return out


def bbox(pts):
    xs = [p[0] for p in pts]
    ys = [p[1] for p in pts]
    return min(xs), min(ys), max(xs), max(ys)


def centroid(pts):
    return sum(p[0] for p in pts) / len(pts), sum(p[1] for p in pts) / len(pts)


def analyze(path):
    img = Image.open(path).convert("RGB")
    w, h = img.size
    px = img.load()

    is_bg = [[False] * w for _ in range(h)]
    is_white = [[False] * w for _ in range(h)]
    is_dark = [[False] * w for _ in range(h)]
    is_body = [[False] * w for _ in range(h)]

    for y in range(h):
        for x in range(w):
            c = px[x, y]
            if close(c, MAGENTA, (6, 6, 6)):
                is_bg[y][x] = True
                continue
            r, g, b = c
            if close(c, (248, 216, 208), (14, 16, 16)):
                is_body[y][x] = True
            if r > 235 and g > 235 and b > 235:
                is_white[y][x] = True
            elif r < 90 and g < 80 and b < 80:
                is_dark[y][x] = True

    print(f"=== {path.name}  canvas {w}x{h} ===")

    body_pts = [(x, y) for y in range(h) for x in range(w) if is_body[y][x]]
    if body_pts:
        bb = bbox(body_pts)
        print(f"  body      n={len(body_pts):6d} bbox=({bb[0]},{bb[1]})-({bb[2]},{bb[3]})"
              f"  norm_top_y={bb[1]/h:.3f} norm_cx={(bb[0]+bb[2])/2/w:.3f}")

    # Eye sclera: white components in the upper 60% of the canvas, roughly round
    whites = components(is_white, w, h, min_size=40)
    eyes = []
    for pts in whites:
        cx, cy = centroid(pts)
        if cy / h > 0.60:
            continue  # too low to be an eye (snout highlight etc.)
        x0, y0, x1, y1 = bbox(pts)
        bw, bh = x1 - x0 + 1, y1 - y0 + 1
        aspect = bw / max(bh, 1)
        if 0.5 < aspect < 2.0 and 8 < bw < w * 0.3:
            eyes.append((cx, cy, bw, bh, len(pts)))
    eyes.sort()
    for i, (cx, cy, bw, bh, n) in enumerate(eyes):
        side = "LEFT " if i == 0 else "RIGHT"
        print(f"  eye {side} n={n:5d} center=({cx:.1f},{cy:.1f}) norm=({cx/w:.3f},{cy/h:.3f})"
              f" size={bw}x{bh} norm_r={bw/2/w:.3f}")

    # Pupils: dark components that sit inside an eye's white region
    darks = components(is_dark, w, h, min_size=15)
    pupils = []
    for pts in darks:
        cx, cy = centroid(pts)
        for (ex, ey, bw, bh, _) in eyes:
            if abs(cx - ex) < bw and abs(cy - ey) < bh:
                pupils.append((cx, cy, len(pts)))
                break
    pupils.sort()
    for i, (cx, cy, n) in enumerate(pupils):
        side = "LEFT " if i == 0 else "RIGHT"
        print(f"  pupil {side} n={n:5d} center=({cx:.1f},{cy:.1f}) norm=({cx/w:.3f},{cy/h:.3f})")

    if len(eyes) == 2:
        lx, ly = eyes[0][0], eyes[0][1]
        rx, ry = eyes[1][0], eyes[1][1]
        print(f"  -> eye midpoint norm=({(lx+rx)/2/w:.3f},{(ly+ry)/2/h:.3f})"
              f"  separation norm_dx={(rx-lx)/w:.3f}")
        print(f"  -> eye radius norm={((eyes[0][2]+eyes[1][2])/4)/w:.3f}")
    return w, h


if __name__ == "__main__":
    targets = sys.argv[1:] or [str(FRAMES / "idle.png")]
    for t in targets:
        p = Path(t)
        if p.exists():
            analyze(p)
            print()
        else:
            print(f"missing: {p}")
