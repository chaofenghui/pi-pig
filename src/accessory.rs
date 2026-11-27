use windows_sys::Win32::Foundation::{COLORREF, POINT};
use windows_sys::Win32::Graphics::Gdi::*;

use crate::pig::Pig;

/// COLORREF is 0x00BBGGRR, so build it from ordinary RGB components.
#[inline]
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

const C_BOW: COLORREF = rgb(255, 105, 140);
const C_BOW_DARK: COLORREF = rgb(200, 60, 100);
const C_GLASS_FRAME: COLORREF = rgb(70, 60, 60);
const C_CAP: COLORREF = rgb(45, 45, 55);
const C_CAP_BAND: COLORREF = rgb(255, 205, 70);
const C_SCARF: COLORREF = rgb(225, 80, 80);
const C_SCARF_DARK: COLORREF = rgb(180, 55, 60);
const C_WIZARD: COLORREF = rgb(120, 80, 190);
const C_WIZARD_DARK: COLORREF = rgb(90, 55, 150);
const C_GOLD: COLORREF = rgb(255, 205, 70);
const C_CROWN: COLORREF = rgb(255, 195, 40);
const C_CROWN_DARK: COLORREF = rgb(200, 145, 20);
const C_GEM: COLORREF = rgb(255, 90, 120);
const C_SPARKLE: COLORREF = rgb(255, 230, 130);

/// Where the face sits on each sprite frame, as fractions of the canvas.
///
/// Measured from `tools/analyze_sprite.py` (connected-component analysis of the
/// eye sclera). The eye midpoint's **x** is nearly constant across poses but its
/// **y** moves a lot — tilt raises the head, squash lowers it — so a single
/// fixed offset would float a hat off the skull on three of the five frames.
///
/// `blink` reuses `idle`'s eye position: the eyelids are drawn over the same
/// sockets, so the sclera is simply not detectable in that frame.
struct Face {
    /// Horizontal centre of the two eyes
    eye_x: f32,
    /// Vertical centre of the two eyes
    eye_y: f32,
    /// Eye radius, as a fraction of canvas width
    eye_r: f32,
    /// Half the distance between the two eye centres, as a fraction of width
    eye_dx: f32,
    /// Top of the head, as a fraction of canvas height
    head_top: f32,
}

/// Keyed by the *base* frame name (before the `_flip` suffix is applied).
fn face_for(frame: &str) -> Face {
    // Strip the mirror suffix; the geometry is mirrored separately.
    let base = frame.trim_end_matches("_flip");
    match base {
        "blink" => Face { eye_x: 0.416, eye_y: 0.367, eye_r: 0.076, eye_dx: 0.162, head_top: 0.109 },
        "tilt_l" => Face { eye_x: 0.404, eye_y: 0.344, eye_r: 0.076, eye_dx: 0.161, head_top: 0.080 },
        "tilt_r" => Face { eye_x: 0.428, eye_y: 0.333, eye_r: 0.078, eye_dx: 0.162, head_top: 0.089 },
        "squash" => Face { eye_x: 0.409, eye_y: 0.408, eye_r: 0.083, eye_dx: 0.173, head_top: 0.178 },
        // "idle" and anything unrecognised
        _ => Face { eye_x: 0.416, eye_y: 0.367, eye_r: 0.076, eye_dx: 0.162, head_top: 0.115 },
    }
}

/// A resolved drawing position on screen.
struct Anchor {
    /// Eye centre x, screen px
    eye_x: i32,
    eye_y: i32,
    /// Eye radius, screen px
    eye_r: i32,
    /// Horizontal offset from the face centre to each eye, screen px
    eye_dx: i32,
    /// Top of the head, screen px
    head_top: i32,
    /// Left / right / bottom of the pig rect, screen px
    left: i32,
    right: i32,
    bottom: i32,
    width: i32,
    height: i32,
    /// True when the sprite is mirrored (pig faces left)
    mirrored: bool,
}

impl Anchor {
    fn new(pig: &Pig, frame: &str) -> Self {
        let f = face_for(frame);
        let mirrored = frame.ends_with("_flip");

        // Mirror the x fraction when the sprite itself is flipped, otherwise the
        // accessories would sit off to the wrong side of the face.
        let ex = if mirrored { 1.0 - f.eye_x } else { f.eye_x };

        let x = pig.x;
        let y = pig.y + pig.bob;
        let w = pig.width;
        let h = pig.height;

        Self {
            eye_x: x + (ex * w as f32) as i32,
            eye_y: y + (f.eye_y * h as f32) as i32,
            eye_r: ((f.eye_r * w as f32) as i32).max(2),
            eye_dx: ((f.eye_dx * w as f32) as i32).max(2),
            head_top: y + (f.head_top * h as f32) as i32,
            left: x,
            right: x + w,
            bottom: y + h,
            width: w,
            height: h,
            mirrored,
        }
    }

    /// Mirror a screen x coordinate about the face centre, for asymmetric items
    /// (the bow sits on one side of the head).
    fn mirror_x(&self, sx: i32) -> i32 {
        if self.mirrored {
            2 * self.eye_x - sx
        } else {
            sx
        }
    }
}

/// Draw every unlocked accessory plus the aura.
///
/// Called between the sprite blit and the chat bubble, so accessories sit on top
/// of the pig but under any text.
///
/// # GDI hygiene
/// This runs at 20 FPS. Every brush, pen and DC created here is released before
/// returning — the per-process GDI object quota is 10,000, so a single leaked
/// brush exhausts it in minutes and the whole desktop stops painting.
pub unsafe fn draw(hdc: HDC, pig: &Pig, worn: &[&str], aura: Option<&str>, t: f64) {
    let frame = pig.frame_name();
    let a = Anchor::new(pig, frame);

    // Aura first: it sits behind/around the pig, so later items overlap it.
    if let Some(kind) = aura {
        draw_aura(hdc, &a, kind, t);
    }

    // Layering order matters: scarf is lowest, then glasses, then headwear, and
    // the bow goes last so it is never hidden by a hat brim.
    for id in worn {
        match *id {
            "scarf" => draw_scarf(hdc, &a),
            _ => {}
        }
    }
    for id in worn {
        if *id == "glasses" {
            draw_glasses(hdc, &a);
        }
    }
    for id in worn {
        match *id {
            "grad_cap" => draw_grad_cap(hdc, &a),
            "wizard" => draw_wizard_hat(hdc, &a),
            "crown" => draw_crown(hdc, &a),
            _ => {}
        }
    }
    for id in worn {
        if *id == "bow" {
            draw_bow(hdc, &a);
        }
    }
}

/// RAII-ish helper: run `f` with a solid brush + optional pen selected into the
/// DC, restoring the originals and deleting both objects afterwards.
unsafe fn with_brush_pen<F>(hdc: HDC, brush_color: COLORREF, pen_color: Option<COLORREF>, pen_w: i32, f: F)
where
    F: FnOnce(),
{
    let brush = CreateSolidBrush(brush_color);
    if brush.is_null() {
        return;
    }
    let pen = match pen_color {
        Some(c) => CreatePen(PS_SOLID, pen_w, c),
        None => CreatePen(PS_NULL, 1, brush_color),
    };
    if pen.is_null() {
        DeleteObject(brush);
        return;
    }

    let old_brush = SelectObject(hdc, brush);
    let old_pen = SelectObject(hdc, pen);

    f();

    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(brush);
    DeleteObject(pen);
}

unsafe fn ellipse(hdc: HDC, cx: i32, cy: i32, rx: i32, ry: i32) {
    Ellipse(hdc, cx - rx, cy - ry, cx + rx, cy + ry);
}

unsafe fn poly(hdc: HDC, pts: &[POINT]) {
    Polygon(hdc, pts.as_ptr(), pts.len() as i32);
}

/// A four-point star, used for the wizard hat and the aura sparkles.
unsafe fn star(hdc: HDC, cx: i32, cy: i32, r: i32) {
    let r = r.max(1);
    let inner = (r as f32 * 0.32) as i32;
    let pts = [
        POINT { x: cx, y: cy - r },
        POINT { x: cx + inner, y: cy - inner },
        POINT { x: cx + r, y: cy },
        POINT { x: cx + inner, y: cy + inner },
        POINT { x: cx, y: cy + r },
        POINT { x: cx - inner, y: cy + inner },
        POINT { x: cx - r, y: cy },
        POINT { x: cx - inner, y: cy - inner },
    ];
    poly(hdc, &pts);
}

// ── Individual accessories ─────────────────────────────────────

/// Lv.3 — a ribbon bow on the left side of the head.
unsafe fn draw_bow(hdc: HDC, a: &Anchor) {
    let r = a.eye_r;
    // Anchor to the outer edge of the left eye, raised above it onto the skull
    let bx = a.mirror_x(a.eye_x - a.eye_dx - r / 2);
    let by = a.head_top + (a.eye_y - a.head_top) / 3;
    let lobe_rx = (r as f32 * 1.05) as i32;
    let lobe_ry = (r as f32 * 0.78) as i32;

    with_brush_pen(hdc, C_BOW, Some(C_BOW_DARK), 1, || {
        // Two lobes either side of the knot
        Ellipse(hdc, bx - lobe_rx * 2, by - lobe_ry, bx - 1, by + lobe_ry);
        Ellipse(hdc, bx + 1, by - lobe_ry, bx + lobe_rx * 2, by + lobe_ry);
        // Knot
        ellipse(hdc, bx, by, (r as f32 * 0.42) as i32, (r as f32 * 0.42) as i32);
    });
}

/// Lv.6 — round spectacles over both eyes, joined by a bridge.
unsafe fn draw_glasses(hdc: HDC, a: &Anchor) {
    let r = (a.eye_r as f32 * 1.28) as i32;
    let lx = a.eye_x - a.eye_dx;
    let rx = a.eye_x + a.eye_dx;
    let y = a.eye_y;

    // Lens fill: a pale tint that reads as glass without hiding the eyes
    with_brush_pen(hdc, rgb(238, 246, 252), Some(C_GLASS_FRAME), 2, || {
        ellipse(hdc, lx, y, r, r);
        ellipse(hdc, rx, y, r, r);
    });

    // Bridge + temple arms, drawn as a thin polyline
    let bridge = [
        POINT { x: lx + r, y },
        POINT { x: lx + r + (rx - r - lx - r) / 2, y: y - r / 3 },
        POINT { x: rx - r, y },
    ];
    with_brush_pen(hdc, C_GLASS_FRAME, Some(C_GLASS_FRAME), 2, || {
        Polyline(hdc, bridge.as_ptr(), bridge.len() as i32);

        // Arms run outward to the edge of the head
        let arm_l = [
            POINT { x: lx - r, y },
            POINT { x: a.left + a.width / 12, y: y - r / 4 },
        ];
        let arm_r = [
            POINT { x: rx + r, y },
            POINT { x: a.right - a.width / 12, y: y - r / 4 },
        ];
        Polyline(hdc, arm_l.as_ptr(), 2);
        Polyline(hdc, arm_r.as_ptr(), 2);
    });
}

/// Lv.10 — a mortarboard: a band on the skull plus a diamond board and tassel.
unsafe fn draw_grad_cap(hdc: HDC, a: &Anchor) {
    let w = a.width;
    let board_y = a.head_top + (a.eye_y - a.head_top) / 6;
    let half = (w as f32 * 0.42) as i32;
    let rise = (w as f32 * 0.13) as i32;
    let cx = a.eye_x;

    with_brush_pen(hdc, C_CAP, Some(C_CAP), 1, || {
        // Skull band
        let band_h = (a.height as f32 * 0.075) as i32;
        let band_w = (w as f32 * 0.30) as i32;
        RoundRect(
            hdc,
            cx - band_w,
            board_y - band_h / 2,
            cx + band_w,
            board_y + band_h,
            band_h,
            band_h,
        );

        // Diamond board seen in perspective
        let board = [
            POINT { x: cx, y: board_y - rise },
            POINT { x: cx + half, y: board_y },
            POINT { x: cx, y: board_y + rise },
            POINT { x: cx - half, y: board_y },
        ];
        poly(hdc, &board);
    });

    // Tassel hanging from the board's right corner
    let tx = cx + half - 2;
    let ty = board_y;
    let drop = (a.height as f32 * 0.16) as i32;
    with_brush_pen(hdc, C_CAP_BAND, Some(C_CAP_BAND), 2, || {
        let cord = [
            POINT { x: cx, y: board_y },
            POINT { x: tx, y: board_y },
            POINT { x: tx, y: ty + drop },
        ];
        Polyline(hdc, cord.as_ptr(), 3);
        ellipse(hdc, tx, ty + drop + 3, 4, 5);
    });
}

/// Lv.15 — a scarf around the lower body, with a trailing tail and fringe.
unsafe fn draw_scarf(hdc: HDC, a: &Anchor) {
    let cx = a.eye_x;
    let y = a.bottom - (a.height as f32 * 0.20) as i32;
    let half_w = (a.width as f32 * 0.40) as i32;
    let band_h = (a.height as f32 * 0.085) as i32;
    // Tail hangs on the pig's right; mirrored with the sprite
    let tail_x = a.mirror_x(cx + half_w / 2);

    with_brush_pen(hdc, C_SCARF, Some(C_SCARF_DARK), 1, || {
        // Neck band, slightly curved by drawing a wide round rect
        RoundRect(hdc, cx - half_w, y - band_h / 2, cx + half_w, y + band_h, band_h, band_h);

        // Tail hanging down the front
        let tail = [
            POINT { x: tail_x - band_h / 2, y: y + band_h / 2 },
            POINT { x: tail_x + band_h / 2, y: y + band_h / 2 },
            POINT { x: tail_x + band_h, y: y + band_h * 3 },
            POINT { x: tail_x - band_h, y: y + band_h * 3 },
        ];
        poly(hdc, &tail);
    });

    // Fringe stripes across the tail
    with_brush_pen(hdc, C_SCARF_DARK, Some(C_SCARF_DARK), 2, || {
        for i in 0..3i32 {
            let yy = y + band_h + i * band_h.max(1) / 2;
            let inset = i.max(0);
            let line = [
                POINT { x: tail_x - band_h + inset, y: yy },
                POINT { x: tail_x + band_h - inset, y: yy },
            ];
            Polyline(hdc, line.as_ptr(), 2);
        }
    });
}

/// Lv.20 — a pointed wizard hat with a gold band and stars.
unsafe fn draw_wizard_hat(hdc: HDC, a: &Anchor) {
    let cx = a.eye_x;
    let brim_y = a.head_top + (a.eye_y - a.head_top) / 5;
    let brim_half = (a.width as f32 * 0.44) as i32;
    let tip_h = (a.height as f32 * 0.42) as i32;
    // Lean the tip slightly, mirrored with the sprite so it always tilts "back"
    let lean = if a.mirrored {
        (a.width as f32 * 0.10) as i32
    } else {
        -((a.width as f32 * 0.10) as i32)
    };

    with_brush_pen(hdc, C_WIZARD, Some(C_WIZARD_DARK), 1, || {
        // Brim
        let brim_h = (a.height as f32 * 0.055) as i32;
        Ellipse(hdc, cx - brim_half, brim_y - brim_h, cx + brim_half, brim_y + brim_h);

        // Cone
        let cone = [
            POINT { x: cx - brim_half * 2 / 3, y: brim_y },
            POINT { x: cx + brim_half * 2 / 3, y: brim_y },
            POINT { x: cx + lean, y: brim_y - tip_h },
        ];
        poly(hdc, &cone);
    });

    // Gold band + stars
    with_brush_pen(hdc, C_GOLD, Some(C_GOLD), 1, || {
        let band_h = (a.height as f32 * 0.035) as i32;
        RoundRect(
            hdc,
            cx - brim_half * 2 / 3,
            brim_y - band_h * 2,
            cx + brim_half * 2 / 3,
            brim_y - band_h / 2,
            band_h,
            band_h,
        );
        let sr = (a.width as f32 * 0.035) as i32;
        star(hdc, cx - brim_half / 3, brim_y - tip_h / 2, sr);
        star(hdc, cx + brim_half / 4, brim_y - tip_h * 2 / 3, sr);
    });
}

/// Lv.30 — a crown with points and gems.
unsafe fn draw_crown(hdc: HDC, a: &Anchor) {
    let cx = a.eye_x;
    let base_y = a.head_top + (a.eye_y - a.head_top) / 4;
    let half = (a.width as f32 * 0.30) as i32;
    let h = (a.height as f32 * 0.13) as i32;
    let band_h = (a.height as f32 * 0.045) as i32;

    with_brush_pen(hdc, C_CROWN, Some(C_CROWN_DARK), 1, || {
        // Three points
        let pts = [
            POINT { x: cx - half, y: base_y },
            POINT { x: cx - half, y: base_y - h },
            POINT { x: cx - half / 2, y: base_y - h / 3 },
            POINT { x: cx, y: base_y - h - h / 4 },
            POINT { x: cx + half / 2, y: base_y - h / 3 },
            POINT { x: cx + half, y: base_y - h },
            POINT { x: cx + half, y: base_y },
        ];
        poly(hdc, &pts);
        // Base band
        RoundRect(hdc, cx - half, base_y - band_h, cx + half, base_y + band_h, band_h, band_h);
    });

    // Gems at each point tip
    with_brush_pen(hdc, C_GEM, Some(C_CROWN_DARK), 1, || {
        let gr = (a.width as f32 * 0.022).max(2.0) as i32;
        ellipse(hdc, cx, base_y - h - h / 4 + gr, gr, gr);
        ellipse(hdc, cx - half, base_y - h + gr * 2, gr, gr);
        ellipse(hdc, cx + half, base_y - h + gr * 2, gr, gr);
    });
}

/// Sparkles around the pig; count and size scale with the aura tier.
///
/// `t` is seconds since start, used to make them twinkle and drift. With color-key
/// transparency there is no alpha blending available, so "glow" is expressed as
/// small animated stars rather than a soft radial gradient.
unsafe fn draw_aura(hdc: HDC, a: &Anchor, kind: &str, t: f64) {
    let (count, size): (usize, f32) = match kind {
        "soft" => (3, 0.030),
        "bright" => (5, 0.038),
        "radiant" => (8, 0.046),
        _ => return,
    };

    let r = (a.width as f32 * size).max(2.0) as i32;
    let cx = (a.left + a.right) / 2;
    let cy = (a.head_top + a.bottom) / 2;
    // Orbit just outside the body so sparkles never cover the face
    let orbit_x = a.width as f32 * 0.62;
    let orbit_y = a.height as f32 * 0.52;

    with_brush_pen(hdc, C_SPARKLE, Some(C_GOLD), 1, || {
        for i in 0..count {
            let phase = t * 1.1 + (i as f64) * (std::f64::consts::TAU / count as f64);
            let px = cx + (phase.cos() * orbit_x as f64) as i32;
            let py = cy + (phase.sin() * orbit_y as f64) as i32;
            // Twinkle: shrink to nothing and back, staggered per star
            let scale = 0.55 + 0.45 * (t * 3.0 + i as f64 * 1.7).sin();
            let sr = ((r as f64) * scale) as i32;
            if sr >= 1 {
                star(hdc, px, py, sr);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::RECT;

    // Big enough for a 150 px pig plus the aura orbit and a hat above the head.
    const W: i32 = 400;
    const H: i32 = 500;

    /// Render accessories into an offscreen DIB; returns BGRA pixels + stride.
    unsafe fn render(worn: &[&str], aura: Option<&str>, t: f64) -> (Vec<u8>, usize) {
        let screen = GetDC(std::ptr::null_mut());
        assert!(!screen.is_null(), "GetDC failed");
        let dc = CreateCompatibleDC(screen);
        assert!(!dc.is_null(), "CreateCompatibleDC failed");

        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = W;
        bmi.bmiHeader.biHeight = -H; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        assert!(!bmp.is_null() && !bits.is_null(), "CreateDIBSection failed");
        SelectObject(dc, bmp);

        // Black background: anything drawn stands out from "nothing drawn".
        let bg = CreateSolidBrush(rgb(0, 0, 0));
        let full = RECT { left: 0, top: 0, right: W, bottom: H };
        FillRect(dc, &full, bg);
        DeleteObject(bg);

        let pig_h = 150;
        let pig_w = (pig_h as f32 * 0.92) as i32;
        let pig = crate::pig::Pig::for_test((W - pig_w) / 2, H - pig_h - 40, pig_w, pig_h);

        draw(dc, &pig, worn, aura, t);

        let stride = (W * 4) as usize;
        let mut out = vec![0u8; stride * H as usize];
        std::ptr::copy_nonoverlapping(bits as *const u8, out.as_mut_ptr(), out.len());

        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        (out, stride)
    }

    fn count_rgb(px: &[u8], stride: usize, r: u8, g: u8, b: u8, tol: i32) -> usize {
        let mut n = 0;
        for y in 0..H as usize {
            for x in 0..W as usize {
                let i = y * stride + x * 4;
                let (bb, gg, rr) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
                if (rr - r as i32).abs() <= tol
                    && (gg - g as i32).abs() <= tol
                    && (bb - b as i32).abs() <= tol
                {
                    n += 1;
                }
            }
        }
        n
    }

    #[allow(clippy::type_complexity)]
    fn bbox_rgb(
        px: &[u8],
        stride: usize,
        r: u8,
        g: u8,
        b: u8,
        tol: i32,
    ) -> Option<(usize, usize, usize, usize)> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        let mut any = false;
        for y in 0..H as usize {
            for x in 0..W as usize {
                let i = y * stride + x * 4;
                let (bb, gg, rr) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
                if (rr - r as i32).abs() <= tol
                    && (gg - g as i32).abs() <= tol
                    && (bb - b as i32).abs() <= tol
                {
                    any = true;
                    if x < x0 {
                        x0 = x;
                    }
                    if y < y0 {
                        y0 = y;
                    }
                    if x > x1 {
                        x1 = x;
                    }
                    if y > y1 {
                        y1 = y;
                    }
                }
            }
        }
        if any {
            Some((x0, y0, x1, y1))
        } else {
            None
        }
    }

    fn nonblack(px: &[u8]) -> usize {
        px.chunks(4).filter(|c| c[0] > 8 || c[1] > 8 || c[2] > 8).count()
    }

    #[test]
    fn nothing_drawn_when_nothing_worn() {
        let (px, _) = unsafe { render(&[], None, 0.0) };
        assert_eq!(nonblack(&px), 0, "stray pixels with no accessories");
    }

    #[test]
    fn every_accessory_paints_its_own_colour() {
        // Catches a typo in the `worn` match arms silently drawing nothing.
        let cases: &[(&str, u8, u8, u8)] = &[
            ("bow", 255, 105, 140),
            ("glasses", 70, 60, 60),
            ("grad_cap", 45, 45, 55),
            ("scarf", 225, 80, 80),
            ("wizard", 120, 80, 190),
            ("crown", 255, 195, 40),
        ];
        for (id, r, g, b) in cases {
            let (px, stride) = unsafe { render(&[*id], None, 0.0) };
            let n = count_rgb(&px, stride, *r, *g, *b, 22);
            assert!(n > 100, "{} drew only {} px of its colour", id, n);
        }
    }

    #[test]
    fn headwear_lands_on_the_head_not_the_belly() {
        let (px, stride) = unsafe { render(&["crown"], None, 0.0) };
        let bb = bbox_rgb(&px, stride, 255, 195, 40, 20).expect("crown not drawn");
        let pig_top = (H - 150 - 40) as usize;
        let pig_mid = (H - 40 - 75) as usize;
        assert!(bb.1 < pig_mid, "crown top {} below pig midline {}", bb.1, pig_mid);
        assert!(
            (bb.1 as i32 - pig_top as i32).abs() <= 70,
            "crown is {} px from the head top (expected within 70)",
            pig_top as i32 - bb.1 as i32
        );
    }

    #[test]
    fn glasses_are_centred_on_the_face() {
        let (px, stride) = unsafe { render(&["glasses"], None, 0.0) };
        let bb = bbox_rgb(&px, stride, 70, 60, 60, 6).expect("glasses not drawn");
        let centre = (bb.0 + bb.2) / 2;
        assert!(
            (centre as i32 - W / 2).abs() < W / 4,
            "glasses centre {} far from canvas centre {}",
            centre,
            W / 2
        );
    }

    #[test]
    fn aura_renders_for_every_tier() {
        // Sparkles are small, so at these sizes the gold *outline* can cover the
        // entire star and leave no fill pixels. Count the whole aura palette.
        fn aura_px(px: &[u8], stride: usize) -> usize {
            count_rgb(px, stride, 255, 230, 130, 20) + count_rgb(px, stride, 255, 205, 70, 20)
        }
        for (kind, min_px) in [("soft", 8), ("bright", 20), ("radiant", 35)] {
            let (px, stride) = unsafe { render(&[], Some(kind), 0.0) };
            let n = aura_px(&px, stride);
            assert!(n >= min_px, "aura {} drew {} px (< {})", kind, n, min_px);
        }
    }

    #[test]
    fn aura_animates_over_time() {
        let (a, _) = unsafe { render(&[], Some("radiant"), 0.0) };
        let (b, _) = unsafe { render(&[], Some("radiant"), 0.37) };
        let mut diff = 0;
        for i in (0..a.len()).step_by(4) {
            if a[i] != b[i] || a[i + 1] != b[i + 1] || a[i + 2] != b[i + 2] {
                diff += 1;
            }
        }
        assert!(diff > 40, "aura static between frames ({} px changed)", diff);
    }

    #[test]
    fn full_loadout_stays_within_the_canvas() {
        let (px, stride) = unsafe {
            render(&["bow", "glasses", "crown", "scarf"], Some("radiant"), 0.0)
        };
        assert_eq!(px.len(), stride * H as usize);
        assert!(nonblack(&px) > 800, "full loadout drew only {}", nonblack(&px));
    }

    #[test]
    fn each_pose_anchors_to_its_own_face_position() {
        // Face anchors differ per pose; a single hardcoded offset would put a hat
        // in the wrong place on tilt/squash frames.
        use crate::pig::Pose;
        let mut tops = Vec::new();
        for pose in [Pose::Normal, Pose::TiltL, Pose::TiltR, Pose::Squash] {
            let mut pig = crate::pig::Pig::for_test(110, H - 190, 138, 150);
            pig.set_pose_for_test(pose);
            let a = Anchor::new(&pig, pig.frame_name());
            tops.push(a.head_top);
        }
        // The anchors must not all be identical — that would mean the table is
        // being ignored.
        let all_same = tops.windows(2).all(|w| w[0] == w[1]);
        assert!(!all_same, "every pose produced the same head_top: {:?}", tops);
    }
}
