use std::collections::HashMap;
use windows_sys::Win32::Graphics::Gdi::*;

/// Pre-rendered animation frames, embedded in the exe at compile time.
///
/// Every PNG has a solid magenta (255,0,255) background; the layered window's
/// LWA_COLORKEY makes exactly that colour transparent, so frames can be blitted
/// with a plain SRCCOPY — no per-pixel alpha work at paint time.
///
/// Each pose is stored twice: normal and horizontally mirrored (`_flip`), so
/// the pig can face left without any transform at draw time.
pub struct SpriteSheet {
    frames: HashMap<&'static str, HDC>,
    pub w: i32,
    pub h: i32,
    pub aspect: f32,
}

// GDI handles are only ever touched from the single UI message thread.
unsafe impl Sync for SpriteSheet {}
unsafe impl Send for SpriteSheet {}

impl SpriteSheet {
    pub fn load() -> Option<Self> {
        let sources: [(&'static str, &[u8]); 5] = [
            ("idle", include_bytes!("../assets/frames/idle.png")),
            ("blink", include_bytes!("../assets/frames/blink.png")),
            ("tilt_l", include_bytes!("../assets/frames/tilt_l.png")),
            ("tilt_r", include_bytes!("../assets/frames/tilt_r.png")),
            ("squash", include_bytes!("../assets/frames/squash.png")),
        ];

        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }

            let mut frames = HashMap::new();
            let mut w = 0i32;
            let mut h = 0i32;

            for (name, bytes) in sources {
                let img = image::load_from_memory(bytes).ok()?;
                let rgb = img.to_rgb8();
                w = rgb.width() as i32;
                h = rgb.height() as i32;
                let raw = rgb.as_raw();

                for flip in [false, true] {
                    let key: &'static str = match (name, flip) {
                        ("idle", false) => "idle",
                        ("idle", true) => "idle_flip",
                        ("blink", false) => "blink",
                        ("blink", true) => "blink_flip",
                        ("tilt_l", false) => "tilt_l",
                        ("tilt_l", true) => "tilt_l_flip",
                        ("tilt_r", false) => "tilt_r",
                        ("tilt_r", true) => "tilt_r_flip",
                        ("squash", false) => "squash",
                        ("squash", true) => "squash_flip",
                        _ => unreachable!(),
                    };

                    let dc = CreateCompatibleDC(screen);
                    if dc.is_null() {
                        ReleaseDC(std::ptr::null_mut(), screen);
                        return None;
                    }

                    // Top-down 32bpp DIB so row order matches the image rows
                    let mut bmi: BITMAPINFO = std::mem::zeroed();
                    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                    bmi.bmiHeader.biWidth = w;
                    bmi.bmiHeader.biHeight = -h;
                    bmi.bmiHeader.biPlanes = 1;
                    bmi.bmiHeader.biBitCount = 32;
                    bmi.bmiHeader.biCompression = BI_RGB;

                    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
                    let bmp = CreateDIBSection(
                        dc,
                        &bmi,
                        DIB_RGB_COLORS,
                        &mut bits,
                        std::ptr::null_mut(),
                        0,
                    );
                    if bmp.is_null() || bits.is_null() {
                        DeleteDC(dc);
                        ReleaseDC(std::ptr::null_mut(), screen);
                        return None;
                    }

                    let dst = bits as *mut u8;
                    for y in 0..h as usize {
                        let src_row = y * (w as usize) * 3;
                        let dst_row = y * (w as usize) * 4;
                        for x in 0..w as usize {
                            let sx = if flip { (w as usize) - 1 - x } else { x };
                            let r = raw[src_row + sx * 3];
                            let g = raw[src_row + sx * 3 + 1];
                            let b = raw[src_row + sx * 3 + 2];
                            let o = dst_row + x * 4;
                            *dst.add(o) = b; // BGRA order
                            *dst.add(o + 1) = g;
                            *dst.add(o + 2) = r;
                            *dst.add(o + 3) = 255;
                        }
                    }

                    SelectObject(dc, bmp);
                    // DC now owns the bitmap; both live for the app's lifetime
                    frames.insert(key, dc);
                }
            }

            ReleaseDC(std::ptr::null_mut(), screen);

            Some(Self {
                frames,
                w,
                h,
                aspect: w as f32 / h as f32,
            })
        }
    }

    pub fn dc(&self, name: &str) -> Option<HDC> {
        self.frames.get(name).copied()
    }
}
