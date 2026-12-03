//! Accessory system for the shared core: unlock table + a tiny software
//! rasterizer that paints accessories into an RGBA frame buffer.
//!
//! The desktop pet draws these with Win32 GDI; Android has no GDI, so the
//! same shapes (ellipses, polygons, thick lines, stars) are rasterized here
//! into the pig's RGBA frame. Face anchors are the desktop's measured
//! fractions (tools/analyze_sprite.py) so items sit correctly on every pose.

/// Unlock table — mirrors the desktop evolution::ACCESSORIES.
pub struct AccessoryDef {
    pub id: &'static str,
    pub level: u32,
    /// headwear items are exclusive: only the highest unlocked is worn
    pub headwear: bool,
    pub name_zh: &'static str,
}

pub const ACCESSORIES: &[AccessoryDef] = &[
    AccessoryDef { id: "bow", level: 3, headwear: false, name_zh: "蝴蝶结" },
    AccessoryDef { id: "glasses", level: 6, headwear: false, name_zh: "圆框眼镜" },
    AccessoryDef { id: "grad_cap", level: 10, headwear: true, name_zh: "学士帽" },
    AccessoryDef { id: "scarf", level: 15, headwear: false, name_zh: "小围巾" },
    AccessoryDef { id: "wizard", level: 20, headwear: true, name_zh: "魔法帽" },
    AccessoryDef { id: "crown", level: 30, headwear: true, name_zh: "皇冠" },
];

/// Auto-wear list for a level, in paint order (scarf → glasses → hat → bow).
/// Headwear is exclusive: the highest unlocked hat displaces the others.
pub fn worn_for_level(level: u32) -> Vec<&'static str> {
    let unlocked = |id: &str| ACCESSORIES.iter().any(|a| a.id == id && level >= a.level);
    let mut out = Vec::new();
    if unlocked("scarf") { out.push("scarf"); }
    if unlocked("glasses") { out.push("glasses"); }
    // highest unlocked headwear
    let hat = ACCESSORIES.iter()
        .filter(|a| a.headwear && level >= a.level)
        .max_by_key(|a| a.level);
    if let Some(h) = hat { out.push(h.id); }
    if unlocked("bow") { out.push("bow"); }
    out
}

/// Name of the accessory unlocked exactly at this level (for celebrations).
pub fn unlocked_at(level: u32) -> Option<&'static str> {
    ACCESSORIES.iter().find(|a| a.level == level).map(|a| a.name_zh)
}

/// Aura tier for a level (sparkles around the pig), same thresholds as desktop.
pub fn aura_for_level(level: u32) -> Option<u32> {
    if level >= 30 { Some(3) } else if level >= 20 { Some(2) } else if level >= 10 { Some(1) } else { None }
}

// ── face anchors (fractions of the pig rect, from the desktop measurements) ──

struct Face { eye_x: f32, eye_y: f32, eye_r: f32, eye_dx: f32, head_top: f32 }

fn face_for(frame: &str) -> Face {
    let base = frame.trim_end_matches("_flip");
    match base {
        "blink" => Face { eye_x: 0.416, eye_y: 0.367, eye_r: 0.076, eye_dx: 0.162, head_top: 0.109 },
        "tilt_l" => Face { eye_x: 0.404, eye_y: 0.344, eye_r: 0.076, eye_dx: 0.161, head_top: 0.080 },
        "tilt_r" => Face { eye_x: 0.428, eye_y: 0.333, eye_r: 0.078, eye_dx: 0.162, head_top: 0.089 },
        "squash" => Face { eye_x: 0.409, eye_y: 0.408, eye_r: 0.083, eye_dx: 0.173, head_top: 0.178 },
        _ => Face { eye_x: 0.416, eye_y: 0.367, eye_r: 0.076, eye_dx: 0.162, head_top: 0.115 },
    }
}

struct Anchor {
    eye_x: i32, eye_y: i32, eye_r: i32, eye_dx: i32, head_top: i32,
    left: i32, right: i32, bottom: i32, width: i32, height: i32,
    mirrored: bool,
}

impl Anchor {
    /// `top` is the y of the pig rect inside the buffer (bob offset applied).
    fn new(width: i32, height: i32, top: i32, frame: &str) -> Self {
        let f = face_for(frame);
        let mirrored = frame.ends_with("_flip");
        let ex = if mirrored { 1.0 - f.eye_x } else { f.eye_x };
        Self {
            eye_x: (ex * width as f32) as i32,
            eye_y: top + (f.eye_y * height as f32) as i32,
            eye_r: ((f.eye_r * width as f32) as i32).max(2),
            eye_dx: ((f.eye_dx * width as f32) as i32).max(2),
            head_top: top + (f.head_top * height as f32) as i32,
            left: 0,
            right: width,
            bottom: top + height,
            width,
            height,
            mirrored,
        }
    }
    fn mirror_x(&self, sx: i32) -> i32 {
        if self.mirrored { 2 * self.eye_x - sx } else { sx }
    }
}

// ── tiny RGBA rasterizer ──

type Rgba = [u8; 4];

const C_BOW: Rgba = [255, 105, 140, 255];
const C_BOW_DARK: Rgba = [200, 60, 100, 255];
const C_GLASS_FRAME: Rgba = [70, 60, 60, 255];
const C_GLASS_LENS: Rgba = [238, 246, 252, 255];
const C_CAP: Rgba = [45, 45, 55, 255];
const C_SCARF: Rgba = [225, 80, 80, 255];
const C_SCARF_DARK: Rgba = [180, 55, 60, 255];
const C_WIZARD: Rgba = [120, 80, 190, 255];
const C_GOLD: Rgba = [255, 205, 70, 255];
const C_CROWN: Rgba = [255, 195, 40, 255];
const C_GEM: Rgba = [255, 90, 120, 255];
const C_SPARKLE: Rgba = [255, 230, 130, 255];

struct Canvas<'a> { buf: &'a mut [u8], w: i32, h: i32 }

impl<'a> Canvas<'a> {
    fn px(&mut self, x: i32, y: i32, c: Rgba) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h { return; }
        let i = ((y * self.w + x) * 4) as usize;
        self.buf[i..i + 4].copy_from_slice(&c);
    }

    fn fill_ellipse(&mut self, cx: i32, cy: i32, rx: i32, ry: i32, c: Rgba) {
        if rx <= 0 || ry <= 0 { return; }
        for dy in -ry..=ry {
            let t = dy as f32 / ry as f32;
            let span = (rx as f32 * (1.0 - t * t).max(0.0).sqrt()) as i32;
            for x in (cx - span)..=(cx + span) {
                self.px(x, cy + dy, c);
            }
        }
    }

    fn ellipse_ring(&mut self, cx: i32, cy: i32, rx: i32, ry: i32, thick: i32, c: Rgba) {
        let steps = (rx + ry).max(8) * 4;
        for i in 0..steps {
            let a = i as f32 / steps as f32 * std::f32::consts::TAU;
            let x = cx as f32 + rx as f32 * a.cos();
            let y = cy as f32 + ry as f32 * a.sin();
            self.fill_ellipse(x as i32, y as i32, thick, thick, c);
        }
    }

    fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Rgba) {
        for y in y0.max(0)..=y1.min(self.h - 1) {
            for x in x0.max(0)..=x1.min(self.w - 1) {
                self.px(x, y, c);
            }
        }
    }

    /// Even-odd scanline polygon fill.
    fn fill_poly(&mut self, pts: &[(i32, i32)], c: Rgba) {
        if pts.len() < 3 { return; }
        let ymin = pts.iter().map(|p| p.1).min().unwrap().max(0);
        let ymax = pts.iter().map(|p| p.1).max().unwrap().min(self.h - 1);
        for y in ymin..=ymax {
            let mut xs = Vec::new();
            for i in 0..pts.len() {
                let (x0, y0) = pts[i];
                let (x1, y1) = pts[(i + 1) % pts.len()];
                if (y0 <= y && y1 > y) || (y1 <= y && y0 > y) {
                    let t = (y - y0) as f32 / (y1 - y0) as f32;
                    xs.push(x0 as f32 + t * (x1 - x0) as f32);
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for pair in xs.chunks(2) {
                if pair.len() == 2 {
                    for x in pair[0] as i32..=pair[1] as i32 {
                        self.px(x, y, c);
                    }
                }
            }
        }
    }

    fn thick_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, thick: i32, c: Rgba) {
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = x0 as f32 + t * (x1 - x0) as f32;
            let y = y0 as f32 + t * (y1 - y0) as f32;
            self.fill_ellipse(x as i32, y as i32, thick, thick, c);
        }
    }

    fn star(&mut self, cx: i32, cy: i32, r: i32, c: Rgba) {
        let mut pts = Vec::with_capacity(10);
        for i in 0..10 {
            let a = i as f32 / 10.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let rr = if i % 2 == 0 { r as f32 } else { r as f32 * 0.45 };
            pts.push((cx as f32 + rr * a.cos(), cy as f32 + rr * a.sin()));
        }
        let ipts: Vec<(i32, i32)> = pts.iter().map(|p| (p.0 as i32, p.1 as i32)).collect();
        self.fill_poly(&ipts, c);
    }
}

// ── accessory painters (same geometry as the desktop GDI versions) ──

fn draw_bow(cv: &mut Canvas, a: &Anchor) {
    let r = a.eye_r;
    let bx = a.mirror_x(a.eye_x - a.eye_dx - r / 2);
    let by = a.head_top + (a.eye_y - a.head_top) / 3;
    let lobe_rx = (r as f32 * 1.05) as i32;
    let lobe_ry = (r as f32 * 0.78) as i32;
    cv.fill_ellipse(bx - lobe_rx, by, lobe_rx, lobe_ry, C_BOW);
    cv.fill_ellipse(bx + lobe_rx, by, lobe_rx, lobe_ry, C_BOW);
    cv.ellipse_ring(bx - lobe_rx, by, lobe_rx, lobe_ry, 1, C_BOW_DARK);
    cv.ellipse_ring(bx + lobe_rx, by, lobe_rx, lobe_ry, 1, C_BOW_DARK);
    let k = (r as f32 * 0.42) as i32;
    cv.fill_ellipse(bx, by, k, k, C_BOW_DARK);
}

fn draw_glasses(cv: &mut Canvas, a: &Anchor) {
    let r = (a.eye_r as f32 * 1.28) as i32;
    let lx = a.eye_x - a.eye_dx;
    let rx = a.eye_x + a.eye_dx;
    let y = a.eye_y;
    cv.fill_ellipse(lx, y, r, r, C_GLASS_LENS);
    cv.fill_ellipse(rx, y, r, r, C_GLASS_LENS);
    cv.ellipse_ring(lx, y, r, r, 1, C_GLASS_FRAME);
    cv.ellipse_ring(rx, y, r, r, 1, C_GLASS_FRAME);
    // bridge
    cv.thick_line(lx + r, y, rx - r, y - r / 3, 1, C_GLASS_FRAME);
    // temple arms
    cv.thick_line(lx - r, y, a.left + a.width / 12, y - r / 4, 1, C_GLASS_FRAME);
    cv.thick_line(rx + r, y, a.right - a.width / 12, y - r / 4, 1, C_GLASS_FRAME);
}

fn draw_grad_cap(cv: &mut Canvas, a: &Anchor) {
    let w = a.width;
    let board_y = a.head_top + (a.eye_y - a.head_top) / 6;
    let half = (w as f32 * 0.42) as i32;
    let rise = (w as f32 * 0.13) as i32;
    let cx = a.eye_x;
    let band_h = (a.height as f32 * 0.075) as i32;
    let band_w = (w as f32 * 0.30) as i32;
    cv.fill_rect(cx - band_w, board_y - band_h / 2, cx + band_w, board_y + band_h, C_CAP);
    cv.fill_poly(&[
        (cx, board_y - rise), (cx + half, board_y),
        (cx, board_y + rise), (cx - half, board_y),
    ], C_CAP);
    // tassel
    let tx = cx + half - 2;
    let drop = (a.height as f32 * 0.16) as i32;
    cv.thick_line(cx, board_y, tx, board_y, 1, C_GOLD);
    cv.thick_line(tx, board_y, tx, board_y + drop, 1, C_GOLD);
    cv.fill_ellipse(tx, board_y + drop + 3, 3, 4, C_GOLD);
}

fn draw_scarf(cv: &mut Canvas, a: &Anchor) {
    let cx = a.eye_x;
    let y = a.bottom - (a.height as f32 * 0.20) as i32;
    let half_w = (a.width as f32 * 0.40) as i32;
    let band_h = (a.height as f32 * 0.085) as i32;
    let tail_x = a.mirror_x(cx + half_w / 2);
    cv.fill_rect(cx - half_w, y - band_h / 2, cx + half_w, y + band_h, C_SCARF);
    cv.fill_poly(&[
        (tail_x - band_h / 2, y + band_h / 2),
        (tail_x + band_h / 2, y + band_h / 2),
        (tail_x + band_h, y + band_h * 3),
        (tail_x - band_h, y + band_h * 3),
    ], C_SCARF);
    for i in 0..3i32 {
        let yy = y + band_h + i * band_h.max(1) / 2;
        cv.thick_line(tail_x - band_h + i, yy, tail_x + band_h - i, yy, 1, C_SCARF_DARK);
    }
}

fn draw_wizard_hat(cv: &mut Canvas, a: &Anchor) {
    let cx = a.eye_x;
    let brim_y = a.head_top + (a.eye_y - a.head_top) / 5;
    let brim_half = (a.width as f32 * 0.44) as i32;
    let tip_h = (a.height as f32 * 0.42) as i32;
    let lean = if a.mirrored { (a.width as f32 * 0.10) as i32 } else { -((a.width as f32 * 0.10) as i32) };
    let brim_h = (a.height as f32 * 0.055) as i32;
    cv.fill_ellipse(cx, brim_y, brim_half, brim_h, C_WIZARD);
    cv.fill_poly(&[
        (cx - brim_half * 2 / 3, brim_y),
        (cx + brim_half * 2 / 3, brim_y),
        (cx + lean, brim_y - tip_h),
    ], C_WIZARD);
    let band_h = (a.height as f32 * 0.035) as i32;
    cv.fill_rect(cx - brim_half * 2 / 3, brim_y - band_h * 2, cx + brim_half * 2 / 3, brim_y - band_h / 2, C_GOLD);
    let sr = (a.width as f32 * 0.035) as i32;
    cv.star(cx - brim_half / 3, brim_y - tip_h / 2, sr, C_GOLD);
    cv.star(cx + brim_half / 4, brim_y - tip_h * 2 / 3, sr, C_GOLD);
}

fn draw_crown(cv: &mut Canvas, a: &Anchor) {
    let cx = a.eye_x;
    let base_y = a.head_top + (a.eye_y - a.head_top) / 4;
    let half = (a.width as f32 * 0.30) as i32;
    let h = (a.height as f32 * 0.13) as i32;
    let band_h = (a.height as f32 * 0.045) as i32;
    cv.fill_poly(&[
        (cx - half, base_y), (cx - half, base_y - h),
        (cx - half / 2, base_y - h / 3), (cx, base_y - h - h / 4),
        (cx + half / 2, base_y - h / 3), (cx + half, base_y - h),
        (cx + half, base_y),
    ], C_CROWN);
    cv.fill_rect(cx - half, base_y - band_h, cx + half, base_y + band_h, C_CROWN);
    let gr = ((a.width as f32 * 0.022).max(2.0)) as i32;
    cv.fill_ellipse(cx, base_y - h - h / 4 + gr, gr, gr, C_GEM);
    cv.fill_ellipse(cx - half, base_y - h + gr * 2, gr, gr, C_GEM);
    cv.fill_ellipse(cx + half, base_y - h + gr * 2, gr, gr, C_GEM);
}

fn draw_aura(cv: &mut Canvas, a: &Anchor, tier: u32, t: f64) {
    let count = 3 + tier * 2;
    let r = ((a.width as f32 * 0.03) as i32).max(2) + tier as i32;
    for i in 0..count as i32 {
        let phase = t * 1.3 + i as f64 * 1.7;
        let twinkle = (phase.sin() * 0.5 + 0.5) as f32;
        if twinkle < 0.25 { continue; }
        let ang = i as f32 / count as f32 * std::f32::consts::TAU + (t * 0.4) as f32;
        let rx = a.width as f32 * 0.55;
        let ry = a.height as f32 * 0.55;
        let cx = a.eye_x as f32 + rx * ang.cos();
        let cy = (a.eye_y + a.height / 4) as f32 + ry * ang.sin();
        cv.star(cx as i32, cy as i32, (r as f32 * twinkle) as i32, C_SPARKLE);
    }
}

/// Paint worn accessories (+ aura) into an RGBA buffer.
/// `width`/`height` are the pig rect size; `top` its y offset in the buffer
/// (bob headroom); `frame` the base sprite name (with optional `_flip`).
pub fn paint(buf: &mut [u8], buf_w: u32, buf_h: u32, width: i32, height: i32, top: i32, frame: &str, worn: &[&str], aura: Option<u32>, t: f64) {
    if buf.len() < (buf_w * buf_h * 4) as usize || width <= 0 || height <= 0 { return; }
    let a = Anchor::new(width, height, top, frame);
    let mut cv = Canvas { buf, w: buf_w as i32, h: buf_h as i32 };
    if let Some(tier) = aura {
        draw_aura(&mut cv, &a, tier, t);
    }
    for id in worn {
        match *id {
            "scarf" => draw_scarf(&mut cv, &a),
            "glasses" => draw_glasses(&mut cv, &a),
            "grad_cap" => draw_grad_cap(&mut cv, &a),
            "wizard" => draw_wizard_hat(&mut cv, &a),
            "crown" => draw_crown(&mut cv, &a),
            "bow" => draw_bow(&mut cv, &a),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(worn: &[&str], aura: Option<u32>, frame: &str) -> Vec<u8> {
        let (w, h) = (150u32, 180u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        paint(&mut buf, w, h, 150, 164, 16, frame, worn, aura, 0.5);
        buf
    }

    fn count_color(buf: &[u8], c: Rgba) -> usize {
        buf.chunks(4).filter(|p| p[0] == c[0] && p[1] == c[1] && p[2] == c[2]).count()
    }

    #[test]
    fn worn_exclusive_headwear() {
        assert!(worn_for_level(1).is_empty());
        assert_eq!(worn_for_level(3), vec!["bow"]);
        assert_eq!(worn_for_level(10), vec!["glasses", "grad_cap", "bow"]);
        let w = worn_for_level(30);
        assert!(w.contains(&"crown"));
        assert!(!w.contains(&"grad_cap") && !w.contains(&"wizard"));
        assert!(w.contains(&"bow") && w.contains(&"glasses") && w.contains(&"scarf"));
    }

    #[test]
    fn unlock_names() {
        assert_eq!(unlocked_at(3), Some("蝴蝶结"));
        assert_eq!(unlocked_at(10), Some("学士帽"));
        assert_eq!(unlocked_at(4), None);
        assert_eq!(aura_for_level(9), None);
        assert_eq!(aura_for_level(10), Some(1));
        assert_eq!(aura_for_level(30), Some(3));
    }

    #[test]
    fn nothing_drawn_when_nothing_worn() {
        let buf = render(&[], None, "idle");
        assert!(buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn every_accessory_paints_its_colour() {
        for (id, color) in [
            ("bow", C_BOW), ("glasses", C_GLASS_FRAME), ("grad_cap", C_CAP),
            ("scarf", C_SCARF), ("wizard", C_WIZARD), ("crown", C_CROWN),
        ] {
            let buf = render(&[id], None, "idle");
            assert!(count_color(&buf, color) > 0, "{} painted nothing", id);
        }
    }

    #[test]
    fn headwear_lands_above_the_eyes() {
        // crown pixels must sit in the upper part of the buffer, not the belly
        let buf = render(&["crown"], None, "idle");
        let w = 150usize;
        let mut top = 0; let mut bottom = 0;
        for (i, p) in buf.chunks(4).enumerate() {
            if p[0] == C_CROWN[0] && p[1] == C_CROWN[1] && p[2] == C_CROWN[2] {
                let y = i / w;
                if y < 90 { top += 1 } else { bottom += 1 }
            }
        }
        assert!(top > 0 && bottom == 0, "crown off the head: top={} bottom={}", top, bottom);
    }

    #[test]
    fn every_pose_and_mirror_paints_without_panic() {
        let worn = worn_for_level(30);
        for frame in ["idle", "blink", "tilt_l", "tilt_r", "squash",
                      "idle_flip", "blink_flip", "tilt_l_flip", "tilt_r_flip", "squash_flip"] {
            let buf = render(&worn, Some(3), frame);
            assert!(buf.chunks(4).any(|p| p[3] == 255), "nothing painted for {}", frame);
        }
    }

    #[test]
    fn aura_paints_sparkles() {
        let buf = render(&[], Some(2), "idle");
        assert!(count_color(&buf, C_SPARKLE) > 0);
    }
}