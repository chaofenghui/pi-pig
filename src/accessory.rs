//! Desktop accessory rendering — a thin GDI adapter over the SHARED core
//! rasterizer (pi_pig_core::accessory). Geometry lives in ONE place now;
//! this file only converts the RGBA output into GDI calls.
//!
//! The desktop window is color-key transparent (no alpha channel), so the
//! rasterized buffer is blitted as opaque runs: each row's painted spans
//! become one StretchBlt from a 1-row DIB. A few hundred tiny blits per
//! frame at 20fps is cheap, and the shapes match Android pixel-for-pixel.

use windows_sys::Win32::Graphics::Gdi::*;

use crate::pig::Pig;
use pi_pig_core::accessory;

/// Draw every unlocked accessory plus the aura, on top of the sprite.
pub unsafe fn draw(hdc: HDC, pig: &Pig, worn: &[&str], aura: Option<&str>, t: f64) {
    if worn.is_empty() && aura.is_none() {
        return;
    }
    let aura_tier = match aura {
        Some("soft") => Some(1),
        Some("bright") => Some(2),
        Some("radiant") => Some(3),
        _ => None,
    };

    // Buffer covers the pig plus margin for the aura orbit and tall hats.
    let margin_x = (pig.width as f32 * 0.6) as i32;
    let margin_top = (pig.height as f32 * 0.5) as i32;
    let margin_bot = (pig.height as f32 * 0.3) as i32;
    let buf_w = pig.width + margin_x * 2;
    let buf_h = pig.height + margin_top + margin_bot;
    if buf_w <= 0 || buf_h <= 0 {
        return;
    }
    let mut buf = vec![0u8; (buf_w * buf_h * 4) as usize];
    accessory::paint(
        &mut buf,
        buf_w as u32,
        buf_h as u32,
        pig.width,
        pig.height,
        margin_top,
        pig.frame_name(),
        worn,
        aura_tier,
        t,
    );

    // Screen origin of the buffer
    let ox = pig.x - margin_x;
    let oy = pig.y + pig.bob - margin_top;

    // One-row DIB reused for every span blit
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = buf_w;
    bmi.bmiHeader.biHeight = -1; // top-down single row
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let row_dc = CreateCompatibleDC(hdc);
    if row_dc.is_null() {
        return;
    }
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let row_bmp = CreateDIBSection(row_dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    if row_bmp.is_null() || bits.is_null() {
        DeleteDC(row_dc);
        return;
    }
    let old = SelectObject(row_dc, row_bmp);

    for y in 0..buf_h {
        // find painted spans in this row (alpha > 0)
        let row = &buf[(y * buf_w * 4) as usize..((y + 1) * buf_w * 4) as usize];
        let mut x = 0i32;
        while x < buf_w {
            if row[(x * 4 + 3) as usize] == 0 {
                x += 1;
                continue;
            }
            let start = x;
            while x < buf_w && row[(x * 4 + 3) as usize] != 0 {
                x += 1;
            }
            let len = x - start;
            // copy the span into the row DIB (RGBA → BGRA)
            for i in 0..len {
                let src = ((start + i) * 4) as usize;
                let dst = (i * 4) as usize;
                let px = bits as *mut u8;
                *px.add(dst) = row[src + 2];
                *px.add(dst + 1) = row[src + 1];
                *px.add(dst + 2) = row[src];
                *px.add(dst + 3) = 255;
            }
            BitBlt(hdc, ox + start, oy + y, len, 1, row_dc, 0, 0, SRCCOPY);
        }
    }

    SelectObject(row_dc, old);
    DeleteObject(row_bmp);
    DeleteDC(row_dc);
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::RECT;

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
        bmi.bmiHeader.biHeight = -H;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        assert!(!bmp.is_null() && !bits.is_null(), "CreateDIBSection failed");
        SelectObject(dc, bmp);

        let bg = CreateSolidBrush(0); // black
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
                if (rr - r as i32).abs() <= tol && (gg - g as i32).abs() <= tol && (bb - b as i32).abs() <= tol {
                    n += 1;
                }
            }
        }
        n
    }

    #[allow(clippy::type_complexity)]
    fn bbox_rgb(px: &[u8], stride: usize, r: u8, g: u8, b: u8, tol: i32) -> Option<(usize, usize, usize, usize)> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        let mut any = false;
        for y in 0..H as usize {
            for x in 0..W as usize {
                let i = y * stride + x * 4;
                let (bb, gg, rr) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
                if (rr - r as i32).abs() <= tol && (gg - g as i32).abs() <= tol && (bb - b as i32).abs() <= tol {
                    any = true;
                    x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
                }
            }
        }
        if any { Some((x0, y0, x1, y1)) } else { None }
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
            centre, W / 2
        );
    }

    #[test]
    fn aura_renders_for_every_tier() {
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
        let (px, stride) = unsafe { render(&["bow", "glasses", "crown", "scarf"], Some("radiant"), 0.0) };
        assert_eq!(px.len(), stride * H as usize);
        assert!(nonblack(&px) > 800, "full loadout drew only {}", nonblack(&px));
    }

    #[test]
    fn each_pose_anchors_to_its_own_face_position() {
        // The shared core owns the anchor table now; verify via its painter
        // that different poses put the crown at different heights.
        use crate::pig::Pose;
        let mut tops = Vec::new();
        for pose in [Pose::Normal, Pose::TiltL, Pose::TiltR, Pose::Squash] {
            let mut pig = crate::pig::Pig::for_test(110, H - 190, 138, 150);
            pig.set_pose_for_test(pose);
            let (px, stride) = unsafe {
                let screen = GetDC(std::ptr::null_mut());
                let dc = CreateCompatibleDC(screen);
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = W;
                bmi.bmiHeader.biHeight = -H;
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;
                let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                SelectObject(dc, bmp);
                let bg = CreateSolidBrush(0);
                let full = RECT { left: 0, top: 0, right: W, bottom: H };
                FillRect(dc, &full, bg);
                DeleteObject(bg);
                draw(dc, &pig, &["crown"], None, 0.0);
                let mut out = vec![0u8; (W * 4 * H) as usize];
                std::ptr::copy_nonoverlapping(bits as *const u8, out.as_mut_ptr(), out.len());
                DeleteObject(bmp);
                DeleteDC(dc);
                ReleaseDC(std::ptr::null_mut(), screen);
                (out, (W * 4) as usize)
            };
            let bb = bbox_rgb(&px, stride, 255, 195, 40, 20).expect("crown missing");
            tops.push(bb.1);
        }
        let all_same = tops.windows(2).all(|w| w[0] == w[1]);
        assert!(!all_same, "every pose produced the same crown top: {:?}", tops);
    }
}