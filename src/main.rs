// No console window — this is a desktop pet, not a CLI tool
#![windows_subsystem = "windows"]

mod accessory;
mod chat;
mod config;
mod evolution;
mod knowledge;
mod llm;
mod memory;
mod pig;
mod sprite;
mod stt;
mod vad;
mod voice;

use chat::{ChatEngine, SharedChat};
use config::{Config, Language, Message, Role};
use evolution::{Activity, Evolution};
use llm::LlmClient;
use pig::{Pig, PigMood, SharedPig};
use sprite::SpriteSheet;
use stt::Recorder;
use voice::{Voice, SpeakRequest, COSYVOICE_VOICES};

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// ── Constants ──────────────────────────────────────────────────
const WM_USER_TRAY: u32 = WM_USER + 1;
const ID_TRAY: u32 = 1;
const ID_MENU_SETTINGS: u32 = 2001;
const ID_MENU_TOGGLE_TOP: u32 = 2002;
const ID_MENU_HIDE: u32 = 2003;
const ID_MENU_SHOW: u32 = 2004;
const ID_MENU_EXIT: u32 = 2005;
const ID_MENU_QUIZ: u32 = 2007;
const ID_MENU_VOCAB: u32 = 2008;
const ID_MENU_HELP: u32 = 2009;
const ID_MENU_VOICE_IN: u32 = 2010;
const ID_MENU_HANDS_FREE: u32 = 2015;
const ID_MENU_SPEAK_LAST: u32 = 2011;
const ID_MENU_MEMORY: u32 = 2012;
const ID_MENU_LANG: u32 = 2013;
const ID_MENU_AUTO_READ: u32 = 2014;

const BUBBLE_MAX_WIDTH: i32 = 340;
const BUBBLE_PADDING: i32 = 12;
const BUBBLE_OFFSET_Y: i32 = 16;
const TICK_MS: u32 = 50;
/// Audio kept from just before the VAD fires, so the first syllable survives the
/// 120 ms onset hold.
const PRE_ROLL_SECS: f32 = 0.45;

// Colors (COLORREF is 0x00BBGGRR)
const C_TRANSPARENT: COLORREF = 0x00FF00FF; // magenta = color key
const C_BUBBLE_BG: COLORREF = 0x00FFFFFF;
const C_BUBBLE_BORDER: COLORREF = 0xD0D0D0;
const C_TEXT: COLORREF = 0x00333333;
const C_TEXT_DIM: COLORREF = 0x00606060;
const C_DIALOG_BG: COLORREF = 0x00F5F5F5;

// ── Globals ────────────────────────────────────────────────────
// All UI work happens on the single window-message thread, so these are only
// ever touched from there. They are stored in Sync containers (rather than
// `static mut`) so access is sound and warning-free.
static G_PIG: OnceLock<SharedPig> = OnceLock::new();
static G_CHAT: OnceLock<SharedChat> = OnceLock::new();
static G_CONFIG: OnceLock<Arc<Mutex<Config>>> = OnceLock::new();
static G_SPRITES: OnceLock<SpriteSheet> = OnceLock::new();
static G_VOICE: OnceLock<Voice> = OnceLock::new();
/// Growth state (XP / level / unlocked accessories). Shared with worker threads
/// so a background memory or learn job can award XP without touching the UI.
static G_EVO: OnceLock<Arc<Mutex<Evolution>>> = OnceLock::new();
// Microphone recorder. A cpal `Stream` is `!Send`, so it cannot live in a
// `static`; the recorder is only ever used on the UI message thread, so a
// thread-local is the correct home.
thread_local! {
    static G_RECORDER: std::cell::RefCell<Recorder> = std::cell::RefCell::new(Recorder::new());
}
/// Most recent assistant reply, so the tray/menu can read it aloud on demand
static G_LAST_REPLY: Mutex<String> = Mutex::new(String::new());
static G_HWND: AtomicIsize = AtomicIsize::new(0);
static G_HIDDEN: AtomicBool = AtomicBool::new(false);
/// Dirty rect from the previous frame, so we can erase the old pig position
static G_PREV_DIRTY: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });
/// Animation clock origin, used to phase the aura sparkles
static G_START: OnceLock<std::time::Instant> = OnceLock::new();

/// Custom window message posted by the voice worker when a hands-free turn has
/// finished responding (so the UI thread can re-arm listening).
const WM_VOICE_TURN_DONE: u32 = WM_APP + 1;
/// Posted by the push-to-talk worker. wparam: 0 = ok (reply in G_LAST_REPLY),
/// 1 = heard nothing, 2 = error (message in G_LAST_REPLY).
const WM_PTT_DONE: u32 = WM_APP + 2;
/// One-shot: try to auto-enable hands-free once the local voice service is up.
const WM_AUTO_HANDS_FREE: u32 = WM_APP + 4;

/// Hands-free conversation state. Lives on the UI thread; the worker only posts
/// messages back, so no audio handles cross a thread boundary.
struct VoiceLoop {
    vad: crate::vad::Vad,
    /// True while hands-free listening is enabled at all
    enabled: bool,
    /// True while a turn is being transcribed/answered (VAD is paused)
    busy: bool,
    /// Recorder currently open for this loop
    capturing: bool,
}

static G_VOICE_LOOP: Mutex<Option<VoiceLoop>> = Mutex::new(None);

#[inline]
fn voice_loop<R>(f: impl FnOnce(&mut Option<VoiceLoop>) -> R) -> R {
    let mut g = G_VOICE_LOOP.lock().unwrap();
    f(&mut g)
}

/// Is hands-free conversation currently listening?
fn hands_free_enabled() -> bool {
    voice_loop(|g| g.as_ref().map(|v| v.enabled).unwrap_or(false))
}

#[inline]
fn pig() -> Option<&'static SharedPig> {
    G_PIG.get()
}
#[inline]
fn chat() -> Option<&'static SharedChat> {
    G_CHAT.get()
}
#[inline]
fn config() -> Option<&'static Arc<Mutex<Config>>> {
    G_CONFIG.get()
}
#[inline]
fn sprites() -> Option<&'static SpriteSheet> {
    G_SPRITES.get()
}
#[inline]
fn voice_engine() -> Option<&'static Voice> {
    G_VOICE.get()
}
#[inline]
fn evo() -> Option<&'static Arc<Mutex<Evolution>>> {
    G_EVO.get()
}
#[inline]
fn last_reply() -> String {
    G_LAST_REPLY.lock().unwrap().clone()
}
#[inline]
fn set_last_reply(s: String) {
    *G_LAST_REPLY.lock().unwrap() = s;
}
#[inline]
unsafe fn main_hwnd() -> HWND {
    G_HWND.load(Ordering::Relaxed) as HWND
}
#[inline]
fn prev_dirty() -> RECT {
    *G_PREV_DIRTY.lock().unwrap()
}
#[inline]
fn set_prev_dirty(r: RECT) {
    *G_PREV_DIRTY.lock().unwrap() = r;
}

// ── Entry ──────────────────────────────────────────────────────
fn main() {
    unsafe {
        let config = Config::load();
        let pig_size = config.pig_size.max(64).min(240) as i32;

        let config = Arc::new(Mutex::new(config));

        // Growth state must exist before the chat engine, which shares the same
        // Arc so both sides read one source of truth instead of divergent copies.
        let evo = Arc::new(Mutex::new(Evolution::load()));
        let chat_engine = Arc::new(Mutex::new(ChatEngine::new(evo.clone())));

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);

        // Embedded animation frames; their aspect ratio drives the pig's width
        let aspect = match SpriteSheet::load() {
            Some(s) => {
                let a = s.aspect;
                G_SPRITES.set(s).ok();
                a
            }
            None => 0.92,
        };

        G_PIG
            .set(Arc::new(Mutex::new(Pig::new(
                screen_w, screen_h, pig_size, aspect,
            ))))
            .ok();
        G_VOICE.set(Voice::new()).ok();
        G_START.set(std::time::Instant::now()).ok();
        G_CHAT.set(chat_engine).ok();
        G_CONFIG.set(config).ok();
        G_EVO.set(evo).ok();

        let class_name = encode_wide("PiPigWindow");
        let hinstance = GetModuleHandleW(std::ptr::null());

        let wc = WNDCLASSW {
            // CS_DBLCLKS: without it a double-click arrives as two plain clicks
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: class_name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let title = encode_wide("Pi Pig");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            screen_w,
            screen_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );

        if hwnd.is_null() {
            eprintln!("CreateWindowExW failed");
            return;
        }

        G_HWND.store(hwnd as isize, Ordering::Relaxed);

        SetLayeredWindowAttributes(hwnd, C_TRANSPARENT, 255, LWA_COLORKEY);
        ShowWindow(hwnd, SW_SHOW);

        add_tray_icon(hwnd);
        SetTimer(hwnd, 1, TICK_MS, None);

        // Voice-first: start the local voice service (if configured for local)
        // and turn on hands-free automatically — the user should never have to
        // click anything to just talk to the pig.
        autostart_voice(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ── Window Procedure ───────────────────────────────────────────
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let screen_w = GetSystemMetrics(SM_CXSCREEN);
            let screen_h = GetSystemMetrics(SM_CYSCREEN);

            let old_dirty = prev_dirty();
            if let Some(pig) = pig() {
                pig.lock().unwrap().tick(screen_w, screen_h);
            }

            // Invalidate only the old + new dirty regions (cheap vs full screen)
            if old_dirty.right > old_dirty.left {
                InvalidateRect(hwnd, &old_dirty, 1);
            }
            let new_dirty = compute_dirty_rect();
            InvalidateRect(hwnd, &new_dirty, 1);
            set_prev_dirty(new_dirty);

            // Drive hands-free conversation. Cheap: reads one level sample and
            // at most hands an utterance to a worker thread.
            poll_voice_loop(hwnd);
            0
        }

        WM_AUTO_HANDS_FREE => {
            // Fired once after startup when the local voice service answered
            // /health. Enable hands-free unless the user already toggled it.
            if !hands_free_enabled() {
                toggle_hands_free(hwnd);
            }
            0
        }

        WM_VOICE_TURN_DONE => {
            // The worker finished a hands-free turn; re-arm listening.
            voice_loop(|g| {
                if let Some(v) = g.as_mut() {
                    v.busy = false;
                    v.vad.reset_for_pause(std::time::Instant::now());
                }
            });
            if let Some(pig) = pig() {
                let mut p = pig.lock().unwrap();
                if p.mood == PigMood::Thinking {
                    p.mood = PigMood::Idle;
                }
            }
            // wparam: 0 = answered, 1 = heard nothing, 2 = ASR error, 3 = internal
            match wparam {
                1 => {
                    let en = current_language() == Language::English;
                    show_reply(
                        hwnd,
                        if en {
                            "😶 Didn't catch that — say it again?".to_string()
                        } else {
                            "😶 没听清，能再说一遍吗？".to_string()
                        },
                    );
                }
                2 => {
                    let en = current_language() == Language::English;
                    show_reply(
                        hwnd,
                        if en {
                            "⚠️ Speech recognition failed — still listening.".to_string()
                        } else {
                            "⚠️ 语音识别失败，我继续听着。".to_string()
                        },
                    );
                }
                _ => {}
            }
            0
        }

        WM_PTT_DONE => {
            if let Some(pig) = pig() {
                let mut p = pig.lock().unwrap();
                if p.mood == PigMood::Thinking {
                    p.mood = PigMood::Idle;
                }
            }
            let en = current_language() == Language::English;
            match wparam {
                0 => {
                    let reply = last_reply();
                    show_reply(hwnd, reply);
                    maybe_auto_read();
                    extract_memory_in_background();
                    // Voice is the primary interaction mode, so it earns more XP
                    award_xp(Activity::VoiceTurn);
                }
                1 => show_reply(
                    hwnd,
                    if en {
                        "😶 Didn't catch that — say it again?".to_string()
                    } else {
                        "😶 没听清，能再说一遍吗？".to_string()
                    },
                ),
                _ => show_reply(hwnd, last_reply()),
            }
            0
        }

        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint(hdc, &ps.rcPaint);
            EndPaint(hwnd, &ps);
            0
        }

        WM_NCHITTEST => {
            // Per-pixel click-through. Returning HTTRANSPARENT outside the pig
            // makes clicks fall through to whatever is behind, while HTCLIENT on
            // the pig lets it receive button messages.
            //
            // The coordinates come from `lparam` (already screen coordinates for
            // WM_NCHITTEST). Do NOT use GetCursorPos here: the hit-test is sent
            // on every mouse move and the two can disagree mid-move, which made
            // clicks land on the window underneath even when over the pig.
            let sx = (lparam & 0xFFFF) as i16 as i32;
            let sy = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let mut pt = POINT { x: sx, y: sy };
            ScreenToClient(hwnd, &mut pt);

            let on_pig = pig()
                .map(|p| hit_test(&p.lock().unwrap(), pt.x, pt.y))
                .unwrap_or(false)
                // The chat bubble is also interactive (right-click there too)
                || bubble_hit(pt.x, pt.y);

            if on_pig {
                // Freeze while the cursor is over the pig, so a moving target does
                // not slide out from under the click. Cleared in update() once the
                // cursor leaves (WM_NCHITTEST is the only place that knows).
                if let Some(p) = pig() {
                    p.lock().unwrap().paused_by_hover = true;
                }
                HTCLIENT as LRESULT
            } else {
                if let Some(p) = pig() {
                    p.lock().unwrap().paused_by_hover = false;
                }
                HTTRANSPARENT as LRESULT
            }
        }

        WM_LBUTTONDOWN => {
            let (x, y) = lparam_to_point(lparam);
            if let Some(pig) = pig() {
                let mut p = pig.lock().unwrap();
                if hit_test(&p, x, y) {
                    p.dragging = true;
                    p.drag_offset_x = x - p.x;
                    p.drag_offset_y = y - p.y;
                    p.auto_move = false;
                }
            }
            0
        }

        WM_MOUSEMOVE => {
            let (x, y) = lparam_to_point(lparam);
            if let Some(pig) = pig() {
                let mut p = pig.lock().unwrap();
                if p.dragging {
                    p.x = (x - p.drag_offset_x).clamp(0, GetSystemMetrics(SM_CXSCREEN) - p.width);
                    p.y = (y - p.drag_offset_y).clamp(0, GetSystemMetrics(SM_CYSCREEN) - p.height);
                    drop(p);
                    let old = prev_dirty();
                    if old.right > old.left {
                        InvalidateRect(hwnd, &old, 1);
                    }
                    let nd = compute_dirty_rect();
                    InvalidateRect(hwnd, &nd, 1);
                    set_prev_dirty(nd);
                }
            }
            0
        }

        WM_LBUTTONDBLCLK => {
            // Double-click toggles hands-free conversation — talk, no typing.
            toggle_hands_free(hwnd);
            0
        }

        WM_LBUTTONUP => {
            let (x, y) = lparam_to_point(lparam);
            let was_drag = if let Some(pig) = pig() {
                let mut p = pig.lock().unwrap();
                let d = p.dragging;
                if d {
                    p.dragging = false;
                    p.auto_move = true;
                }
                d
            } else {
                false
            };
            // A plain click (not a drag) on the pig = push-to-talk: record one
            // utterance, or stop the current recording. Voice is the only
            // conversation input — there is no typing dialog anymore.
            if !was_drag {
                if let Some(p) = pig() {
                    if hit_test(&p.lock().unwrap(), x, y) {
                        toggle_recording(hwnd);
                    }
                }
            }
            0
        }

        WM_RBUTTONUP => {
            // lparam is CLIENT coordinates, but Pig::x/y are SCREEN coordinates
            // (the window spans the whole screen, so these coincided only by
            // accident before). Convert explicitly, otherwise hit_test never
            // matches and the menu silently never opens.
            let (cx, cy) = lparam_to_point(lparam);
            let mut pt = POINT { x: cx, y: cy };
            ClientToScreen(hwnd, &mut pt);

            let on_pig = pig()
                .map(|p| hit_test(&p.lock().unwrap(), pt.x, pt.y))
                .unwrap_or(false)
                || bubble_hit(pt.x, pt.y);
            if on_pig {
                show_context_menu(hwnd, pt.x, pt.y);
            }
            0
        }

        WM_USER_TRAY => {
            let ev = lparam as u32;
            if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            } else if ev == WM_LBUTTONDBLCLK || ev == WM_LBUTTONUP {
                toggle_visibility(hwnd);
            }
            0
        }

        WM_COMMAND => {
            handle_menu_command(hwnd, (wparam & 0xFFFF) as u32);
            0
        }

        WM_DESTROY => {
            remove_tray_icon(hwnd);
            PostQuitMessage(0);
            0
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn lparam_to_point(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam & 0xFFFF) as i16 as i32,
        ((lparam >> 16) & 0xFFFF) as i16 as i32,
    )
}

unsafe fn hit_test(p: &Pig, x: i32, y: i32) -> bool {
    x >= p.x && x <= p.x + p.width && y >= p.y && y <= p.y + p.height
}

/// Bounding box covering the pig and its chat bubble, with margin
unsafe fn compute_dirty_rect() -> RECT {
    let pig = match pig() {
        Some(p) => p.lock().unwrap(),
        None => return RECT { left: 0, top: 0, right: 0, bottom: 0 },
    };

    let margin = 24;
    let mut left = pig.x - margin;
    let mut top = pig.y - margin;
    let mut right = pig.x + pig.width + margin;
    let bottom = pig.y + pig.height + margin;

    if pig.chat_bubble_visible && !pig.chat_message.is_empty() {
        // Bubble sits above the pig and can be wide
        top = top.min(pig.y - 400);
        left = left.min(pig.x + pig.width / 2 - BUBBLE_MAX_WIDTH);
        right = right.max(pig.x + pig.width / 2 + BUBBLE_MAX_WIDTH);
    }

    // The aura orbits outside the body (62% of width / 52% of height from the
    // centre), so without this the sparkles get clipped by the dirty rect.
    let aura_pad = ((pig.width as f32 * 0.62) as i32).max((pig.height as f32 * 0.52) as i32) + 24;
    if evo().map(|e| e.lock().unwrap().aura().is_some()).unwrap_or(false) {
        left -= aura_pad;
        right += aura_pad;
        top -= aura_pad;
    }

    RECT {
        left: left.max(0),
        top: top.max(0),
        right,
        bottom,
    }
}

// ── Painting ───────────────────────────────────────────────────
unsafe fn paint(hdc: HDC, clip: &RECT) {
    let pig = match pig() {
        Some(p) => p.lock().unwrap(),
        None => return,
    };

    let w = clip.right - clip.left;
    let h = clip.bottom - clip.top;
    if w <= 0 || h <= 0 {
        return;
    }

    let mem_dc = CreateCompatibleDC(hdc);
    if mem_dc.is_null() {
        return;
    }
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    if bmp.is_null() {
        DeleteDC(mem_dc);
        return;
    }
    let old_bmp = SelectObject(mem_dc, bmp);

    // Fill with the color-key so everything outside the pig is transparent
    let bg = CreateSolidBrush(C_TRANSPARENT);
    let r = RECT { left: 0, top: 0, right: w, bottom: h };
    FillRect(mem_dc, &r, bg);
    DeleteObject(bg);

    // Translate so we can draw in screen coordinates
    SetViewportOrgEx(mem_dc, -clip.left, -clip.top, std::ptr::null_mut());

    // Blit the current animation frame (magenta background becomes transparent
    // via the window's LWA_COLORKEY)
    if let Some(sprites) = sprites() {
        if let Some(src) = sprites.dc(pig.frame_name()) {
            SetStretchBltMode(mem_dc, HALFTONE);
            StretchBlt(
                mem_dc,
                pig.x,
                pig.y + pig.bob,
                pig.width,
                pig.height,
                src,
                0,
                0,
                sprites.w,
                sprites.h,
                SRCCOPY,
            );
        }

        // Accessories + aura sit on top of the sprite but under the chat bubble
        {
            let (worn, aura) = match evo() {
                Some(arc) => {
                    let e = arc.lock().unwrap();
                    (e.worn_accessories(), e.aura())
                }
                None => (Vec::new(), None),
            };
            let t = G_START
                .get()
                .map(|s| s.elapsed().as_secs_f64())
                .unwrap_or(0.0);
            accessory::draw(mem_dc, &pig, &worn, aura, t);
        }

        // Thinking indicator floating beside the head
        if pig.mood == PigMood::Thinking {
            let font = CreateFontW(
                22, 0, 0, 0,
                FW_BOLD as i32, 0, 0, 0,
                DEFAULT_CHARSET as u32, 0, 0,
                CLEARTYPE_QUALITY as u32, 0,
                encode_wide("Segoe UI").as_ptr(),
            );
            if !font.is_null() {
                let old_font = SelectObject(mem_dc, font);
                SetTextColor(mem_dc, C_TEXT_DIM);
                SetBkMode(mem_dc, TRANSPARENT as i32);
                let dots = encode_wide("···");
                TextOutW(
                    mem_dc,
                    pig.x + pig.width + 4,
                    pig.y - 6,
                    dots.as_ptr(),
                    3,
                );
                SelectObject(mem_dc, old_font);
                DeleteObject(font);
            }
        }
    }

    if pig.chat_bubble_visible && !pig.chat_message.is_empty() {
        draw_bubble(mem_dc, &pig);
    }

    SetViewportOrgEx(mem_dc, 0, 0, std::ptr::null_mut());
    BitBlt(hdc, clip.left, clip.top, w, h, mem_dc, 0, 0, SRCCOPY);

    SelectObject(mem_dc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem_dc);
}

/// Draw the pig. Every GDI object created here is deleted before returning —
/// leaking them would exhaust the per-process GDI quota within seconds at 20 FPS.


/// Approximate the chat bubble rect for hit-testing and for the dirty region.
///
/// This cannot use `DrawTextW(DT_CALCRECT)` the way `draw_bubble` does: hit
/// testing runs on every mouse move and must not build fonts/DCs. A character
/// count estimate is close enough to decide "did the user click the bubble".
fn bubble_rect(pig: &Pig) -> Option<(i32, i32, i32, i32)> {
    if !pig.chat_bubble_visible || pig.chat_message.is_empty() {
        return None;
    }

    // Rough metrics for the 16 px UI font: CJK ~16 px wide, latin ~8 px.
    let max_text_w = BUBBLE_MAX_WIDTH - BUBBLE_PADDING * 2;
    let mut line_w = 0i32;
    let mut lines = 1i32;
    let mut widest = 0i32;
    for ch in pig.chat_message.chars() {
        if ch == '\n' {
            widest = widest.max(line_w);
            line_w = 0;
            lines += 1;
            continue;
        }
        let cw = if (ch as u32) > 0x2000 { 16 } else { 8 };
        if line_w + cw > max_text_w {
            widest = widest.max(line_w);
            line_w = 0;
            lines += 1;
        }
        line_w += cw;
    }
    widest = widest.max(line_w);

    let bubble_w = (widest + BUBBLE_PADDING * 2).min(BUBBLE_MAX_WIDTH);
    let bubble_h = lines * 22 + BUBBLE_PADDING * 2;

    let pig_cx = pig.x + pig.width / 2;
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };

    let mut bx = pig_cx - bubble_w / 2;
    if bx < 8 {
        bx = 8;
    }
    if bx + bubble_w > screen_w - 8 {
        bx = screen_w - 8 - bubble_w;
    }

    // Above the pig, unless that would go off the top, then below
    let mut by = pig.y - bubble_h - BUBBLE_OFFSET_Y;
    if by < 8 {
        by = pig.y + pig.height + BUBBLE_OFFSET_Y;
    }

    Some((bx, by, bx + bubble_w, by + bubble_h))
}

/// Is the point inside the visible chat bubble?
unsafe fn bubble_hit(x: i32, y: i32) -> bool {
    let Some(pig) = pig() else { return false };
    let p = pig.lock().unwrap();
    match bubble_rect(&p) {
        Some((l, t, r, b)) => x >= l && x <= r && y >= t && y <= b,
        None => false,
    }
}

unsafe fn draw_bubble(hdc: HDC, pig: &Pig) {
    let msg_wide = encode_wide(&pig.chat_message);
    let text_len = (msg_wide.len() - 1) as i32; // exclude null terminator

    let font = CreateFontW(
        16, 0, 0, 0,
        FW_NORMAL as i32, 0, 0, 0,
        DEFAULT_CHARSET as u32, 0, 0,
        CLEARTYPE_QUALITY as u32, 0,
        encode_wide("Microsoft YaHei UI").as_ptr(),
    );
    if font.is_null() {
        return;
    }
    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT as i32);

    // Measure
    let max_w = BUBBLE_MAX_WIDTH - BUBBLE_PADDING * 2;
    let mut measure = RECT { left: 0, top: 0, right: max_w, bottom: 4000 };
    DrawTextW(hdc, msg_wide.as_ptr(), text_len, &mut measure, DT_CALCRECT | DT_WORDBREAK);

    let bubble_w = (measure.right - measure.left) + BUBBLE_PADDING * 2;
    let bubble_h = (measure.bottom - measure.top) + BUBBLE_PADDING * 2;

    let pig_cx = pig.x + pig.width / 2;
    let screen_w = GetSystemMetrics(SM_CXSCREEN);

    let mut bx = pig_cx - bubble_w / 2;
    if bx < 8 { bx = 8; }
    if bx + bubble_w > screen_w - 8 { bx = screen_w - 8 - bubble_w; }

    let mut by = pig.y - bubble_h - BUBBLE_OFFSET_Y;
    let below = by < 8;
    if below {
        by = pig.y + pig.height + BUBBLE_OFFSET_Y;
    }

    let bg = CreateSolidBrush(C_BUBBLE_BG);
    let border = CreatePen(PS_SOLID, 2, C_BUBBLE_BORDER);
    let old_brush = SelectObject(hdc, bg);
    let old_pen = SelectObject(hdc, border);

    RoundRect(hdc, bx, by, bx + bubble_w, by + bubble_h, 18, 18);

    // Tail pointing at the pig
    let tail_y = if below { by } else { by + bubble_h };
    let tip_y = if below { by - 12 } else { by + bubble_h + 12 };
    let tcx = pig_cx.clamp(bx + 20, bx + bubble_w - 20);
    let tail = [
        POINT { x: tcx - 9, y: tail_y },
        POINT { x: tcx + 9, y: tail_y },
        POINT { x: tcx, y: tip_y },
    ];
    Polygon(hdc, tail.as_ptr(), 3);

    SetTextColor(hdc, C_TEXT);
    let mut draw = RECT {
        left: bx + BUBBLE_PADDING,
        top: by + BUBBLE_PADDING,
        right: bx + bubble_w - BUBBLE_PADDING,
        bottom: by + bubble_h - BUBBLE_PADDING,
    };
    DrawTextW(hdc, msg_wide.as_ptr(), text_len, &mut draw, DT_WORDBREAK);

    SelectObject(hdc, old_font);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(font);
    DeleteObject(bg);
    DeleteObject(border);
}

// ── Menus ──────────────────────────────────────────────────────
/// A menu row: id, label, and whether it shows a checkmark
struct MenuItem {
    id: u32,
    label: String,
    checked: bool,
    /// Greyed out and unclickable (a header row or a locked feature)
    disabled: bool,
}

impl MenuItem {
    fn new(id: u32, label: &str) -> Self {
        Self { id, label: label.to_string(), checked: false, disabled: false }
    }
    fn check(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    /// A non-interactive header row
    fn header(label: &str) -> Self {
        Self { id: 0, label: label.to_string(), checked: false, disabled: true }
    }
    fn sep() -> Self {
        Self { id: 0, label: String::new(), checked: false, disabled: false }
    }
}

unsafe fn show_context_menu(hwnd: HWND, x: i32, y: i32) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let en = current_language() == Language::English;
    let auto_read = config()
        .map(|c| c.lock().unwrap().auto_read)
        .unwrap_or(false);
    let recording = G_RECORDER.with(|cell| cell.borrow().is_recording());
    let hands_free = hands_free_enabled();

    // A disabled header line showing growth state, so the level is visible
    // without opening /level or the settings dialog.
    let (lvl, title) = evo()
        .map(|e| {
            let ev = e.lock().unwrap();
            if en {
                (ev.level, ev.title_en())
            } else {
                (ev.level, ev.title_zh())
            }
        })
        .unwrap_or((1, ""));

    let mut items: Vec<MenuItem> = vec![
        MenuItem::header(&format!("🐷 Lv.{} {}", lvl, title)),
        MenuItem::sep(),
        // Hands-free is the headline mode: talk, no clicking
        MenuItem::new(
            ID_MENU_HANDS_FREE,
            if hands_free {
                if en { "🎧 Hands-free: ON" } else { "🎧 语音对话：开" }
            } else if en {
                "🎧 Hands-free chat (just talk)"
            } else {
                "🎧 语音对话（直接说话）"
            },
        )
        .check(hands_free),
        MenuItem::sep(),
        MenuItem::new(
            ID_MENU_VOICE_IN,
            if recording {
                if en { "⏹ Stop recording" } else { "⏹ 停止录音" }
            } else {
                if en { "🎤 Speak to me (or click the pig)" } else { "🎤 语音输入（单击小猪也行）" }
            },
        ),
        MenuItem::new(
            ID_MENU_SPEAK_LAST,
            if en { "🔊 Read last reply" } else { "🔊 朗读上一条" },
        ),
        MenuItem::sep(),
        MenuItem::new(ID_MENU_QUIZ, if en { "🧠 Vocabulary quiz" } else { "🧠 英语测验" }),
        MenuItem::new(ID_MENU_VOCAB, if en { "📖 Word list" } else { "📖 单词本" }),
        MenuItem::new(ID_MENU_MEMORY, if en { "🧠 What I remember" } else { "🧠 我的记忆" }),
        MenuItem::sep(),
        MenuItem::new(
            ID_MENU_LANG,
            if en { "🌐 切换中文" } else { "🌐 Switch to English" },
        ),
        MenuItem::new(
            ID_MENU_AUTO_READ,
            if en { "🔈 Auto-read replies" } else { "🔈 自动朗读回复" },
        )
        .check(auto_read),
        MenuItem::new(ID_MENU_HELP, if en { "❓ Help" } else { "❓ 帮助" }),
        MenuItem::sep(),
        MenuItem::new(ID_MENU_SETTINGS, if en { "⚙ Settings / API key" } else { "⚙ 设置 API Key" }),
        MenuItem::new(
            ID_MENU_TOGGLE_TOP,
            if en { "📌 Toggle always-on-top" } else { "📌 置顶切换" },
        ),
        MenuItem::new(ID_MENU_HIDE, if en { "👋 Hide" } else { "👋 隐藏" }),
        MenuItem::sep(),
        MenuItem::new(ID_MENU_EXIT, if en { "🚪 Exit" } else { "🚪 退出" }),
    ];

    append_items(menu, &mut items);

    // TrackPopupMenu silently does nothing unless the owning window can take the
    // foreground. A borderless WS_EX_TOOLWINDOW overlay (ours) is exactly the
    // case Windows blocks, so force the issue with the documented
    // attach-thread-input workaround before showing the menu.
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);

    let fg = GetForegroundWindow();
    let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
    let my_thread = GetCurrentThreadId();
    if fg_thread != my_thread {
        AttachThreadInput(fg_thread, my_thread, 1);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        AttachThreadInput(fg_thread, my_thread, 0);
    }

    TrackPopupMenu(menu, TPM_RIGHTBUTTON, x, y, 0, hwnd, std::ptr::null());
    // Required so the menu dismisses correctly on a click-through window
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let hidden = G_HIDDEN.load(Ordering::Relaxed);
    let en = current_language() == Language::English;
    let mut items: Vec<MenuItem> = vec![
        MenuItem::new(
            if hidden { ID_MENU_SHOW } else { ID_MENU_HIDE },
            if hidden {
                if en { "🐷 Show pig" } else { "🐷 显示小猪" }
            } else {
                if en { "👋 Hide pig" } else { "👋 隐藏小猪" }
            },
        ),
        MenuItem::new(
            ID_MENU_SPEAK_LAST,
            if en { "🔊 Read last reply" } else { "🔊 朗读上一条" },
        ),
        MenuItem::new(
            ID_MENU_SETTINGS,
            if en { "⚙ Settings" } else { "⚙ 设置" },
        ),
        MenuItem::sep(),
        MenuItem::new(ID_MENU_EXIT, if en { "🚪 Exit" } else { "🚪 退出" }),
    ];
    append_items(menu, &mut items);

    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe fn append_items(menu: HMENU, items: &mut [MenuItem]) {
    for it in items.iter_mut() {
        if it.disabled {
            // Header row: a real string (so it shows text) but greyed and inert
            let w = encode_wide(&it.label);
            AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED | MF_DISABLED,
                it.id as usize,
                w.as_ptr(),
            );
        } else if it.id == 0 {
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        } else {
            let w = encode_wide(&it.label);
            let flags = MF_STRING | if it.checked { MF_CHECKED } else { MF_UNCHECKED };
            AppendMenuW(menu, flags, it.id as usize, w.as_ptr());
        }
    }
}

/// Current UI language from config
fn current_language() -> Language {
    config()
        .map(|c| c.lock().unwrap().language)
        .unwrap_or(Language::Chinese)
}

unsafe fn handle_menu_command(hwnd: HWND, id: u32) {
    match id {
        ID_MENU_QUIZ => run_command(hwnd, "/quiz"),
        ID_MENU_VOCAB => run_command(hwnd, "/vocab"),
        ID_MENU_MEMORY => run_command(hwnd, "/memory"),
        ID_MENU_HELP => run_command(hwnd, "/help"),
        ID_MENU_VOICE_IN => toggle_recording(hwnd),
        ID_MENU_HANDS_FREE => toggle_hands_free(hwnd),
        ID_MENU_SPEAK_LAST => speak_text_async(last_reply()),
        ID_MENU_LANG => toggle_language(hwnd),
        ID_MENU_AUTO_READ => toggle_auto_read(hwnd),
        ID_MENU_SETTINGS => show_settings_dialog(hwnd),
        ID_MENU_TOGGLE_TOP => {
            if let Some(config) = config() {
                let mut cfg = config.lock().unwrap();
                cfg.always_on_top = !cfg.always_on_top;
                let top = cfg.always_on_top;
                cfg.save();
                let after = if top { HWND_TOPMOST } else { HWND_NOTOPMOST };
                SetWindowPos(hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        ID_MENU_HIDE | ID_MENU_SHOW => toggle_visibility(hwnd),
        ID_MENU_EXIT => {
            remove_tray_icon(hwnd);
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

/// Flip the UI language between Chinese and English
unsafe fn toggle_language(hwnd: HWND) {
    let en = {
        let Some(config) = config() else { return };
        let mut cfg = config.lock().unwrap();
        cfg.language = match cfg.language {
            Language::Chinese => Language::English,
            Language::English => Language::Chinese,
        };
        cfg.save();
        cfg.language == Language::English
    };
    let msg = if en {
        "Switched to English 🌐".to_string()
    } else {
        "已切换到中文 🌐".to_string()
    };
    show_reply(hwnd, msg);
}

/// Toggle auto-read-aloud of replies
unsafe fn toggle_auto_read(hwnd: HWND) {
    let on = {
        let Some(config) = config() else { return };
        let mut cfg = config.lock().unwrap();
        cfg.auto_read = !cfg.auto_read;
        cfg.save();
        cfg.auto_read
    };
    let msg = match (on, current_language()) {
        (true, Language::Chinese) => "🔈 已开启自动朗读",
        (false, Language::Chinese) => "🔇 已关闭自动朗读",
        (true, Language::English) => "🔈 Auto-read on",
        (false, Language::English) => "🔇 Auto-read off",
    };
    show_reply(hwnd, msg.to_string());
}

/// Start or stop microphone recording; on stop, transcribe then feed the chat
unsafe fn toggle_recording(hwnd: HWND) {
    // Was we already recording? Start if not. (Recorder lives in a thread-local
    // because a cpal Stream is !Send; this all runs on the UI thread.)
    enum Action {
        Started,
        StartFailed(String),
        Stopped(Option<String>),
    }
    let action = G_RECORDER.with(|cell| {
        let mut r = cell.borrow_mut();
        if r.is_recording() {
            Action::Stopped(r.stop())
        } else {
            match r.start() {
                Ok(()) => Action::Started,
                Err(e) => Action::StartFailed(e),
            }
        }
    });

    let en = current_language() == Language::English;

    match action {
        Action::StartFailed(e) => {
            show_reply(
                hwnd,
                if en {
                    format!("🎙️ Can't access microphone: {}", e)
                } else {
                    format!("🎙️ 无法访问麦克风: {}", e)
                },
            );
            return;
        }
        Action::Started => {
            show_reply(
                hwnd,
                if en {
                    "🎙️ Recording… click again to stop".to_string()
                } else {
                    "🎙️ 录音中…再次点击停止".to_string()
                },
            );
            return;
        }
        Action::Stopped(None) => {
            show_reply(
                hwnd,
                if en {
                    "😕 Didn't catch any audio — try again?".to_string()
                } else {
                    "😕 没录到声音，再试一次？".to_string()
                },
            );
            return;
        }
        Action::Stopped(Some(wav_path)) => {
            show_reply(
                hwnd,
                if en { "🔄 Transcribing…".to_string() } else { "🔄 识别中…".to_string() },
            );

            // InvalidateRect only *requests* a paint; pump so the bubble shows.
            if !pump_pending_messages() {
                return;
            }

            let Some(voice) = voice_engine().cloned() else { return };
            let Some(cfg_arc) = config() else { return };
            let (backend, local_url, api_key, asr_model) = {
                let cfg = cfg_arc.lock().unwrap();
                (
                    cfg.voice_backend,
                    cfg.local_voice_url.clone(),
                    cfg.voice_api_key().to_string(),
                    cfg.asr_model.clone(),
                )
            };

            if let Some(pig) = pig() {
                pig.lock().unwrap().mood = PigMood::Thinking;
            }

            // Transcription + LLM answer can take several seconds of network
            // time. Doing it inline froze the pig mid-hop and made the whole
            // desktop overlay unresponsive, so it runs on a worker that posts
            // WM_PTT_DONE back; all UI work stays on this thread.
            let hwnd_val = hwnd as isize;
            std::thread::spawn(move || {
                let hwnd = hwnd_val as HWND;
                let Ok(rt) = tokio::runtime::Runtime::new() else {
                    let _ = unsafe { PostMessageW(hwnd, WM_PTT_DONE, 2, 0) };
                    return;
                };
                let result = rt.block_on(voice.transcribe(
                    backend,
                    &local_url,
                    &api_key,
                    &wav_path,
                    &asr_model,
                ));

                match result {
                    Ok(text) if !text.trim().is_empty() => {
                        let (Some(chat), Some(cfg_arc)) = (chat(), config()) else {
                            let _ = unsafe { PostMessageW(hwnd, WM_PTT_DONE, 2, 0) };
                            return;
                        };
                        let reply = {
                            let mut engine = chat.lock().unwrap();
                            let cfg = cfg_arc.lock().unwrap();
                            engine.process(&cfg, &text)
                        };
                        set_last_reply(reply);
                        let _ = unsafe { PostMessageW(hwnd, WM_PTT_DONE, 0, 0) };
                    }
                    Ok(_) => {
                        let _ = unsafe { PostMessageW(hwnd, WM_PTT_DONE, 1, 0) };
                    }
                    Err(e) => {
                        let en = current_language() == Language::English;
                        set_last_reply(if en {
                            format!("Transcription failed: {}", e)
                        } else {
                            format!("语音识别失败: {}", e)
                        });
                        let _ = unsafe { PostMessageW(hwnd, WM_PTT_DONE, 2, 0) };
                    }
                }
            });
        }
    }
}

/// Drain already-queued messages (paint, timer) without blocking for new ones.
/// Call before any blocking network work so pending UI updates actually render.
/// Returns false if WM_QUIT was seen (it is re-posted), so callers can bail.
unsafe fn pump_pending_messages() -> bool {
    let mut msg: MSG = std::mem::zeroed();
    while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
        if msg.message == WM_QUIT {
            PostQuitMessage(msg.wParam as i32);
            return false;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    true
}

/// If auto-read is on, speak the last reply
unsafe fn maybe_auto_read() {
    let on = config().map(|c| c.lock().unwrap().auto_read).unwrap_or(false);
    if on {
        speak_text_async(last_reply());
    }
}

/// Queue text for speech playback (non-blocking; the Voice worker owns audio)
unsafe fn speak_text_async(text: String) {
    if text.trim().is_empty() {
        return;
    }
    let Some(voice) = voice_engine() else { return };
    let Some(cfg_arc) = config() else { return };

    let req = {
        let cfg = cfg_arc.lock().unwrap();
        SpeakRequest {
            text,
            backend: cfg.voice_backend,
            local_url: cfg.local_voice_url.clone(),
            api_key: cfg.voice_api_key().to_string(),
            voice: cfg.tts_voice.clone(),
            model: cfg.tts_model.clone(),
            hint: cfg.language.hint().to_string(),
        }
    };

    // 只有纯云端模式才需要 API Key；本地/本地优先模式不需要。
    // 原本这里无条件拦截，会让本地后端根本走不到合成。
    if req.backend.uses_cloud() && req.api_key.is_empty() {
        show_reply(
            main_hwnd(),
            if current_language() == Language::English {
                "⚠️ Set your DashScope API key in Settings first".to_string()
            } else {
                "⚠️ 请先在设置里填阿里云 API Key".to_string()
            },
        );
        return;
    }

    // Toggle: if already speaking, stop; otherwise mark talking and queue
    if voice.is_speaking() {
        voice.stop();
        if let Some(pig) = pig() {
            pig.lock().unwrap().mood = PigMood::Idle;
        }
        return;
    }

    if let Some(pig) = pig() {
        pig.lock().unwrap().mood = PigMood::Talking;
    }
    voice.speak(req);
}

/// Run a chat-engine command and show the result in the pig's bubble
/// Hand an utterance off to a worker thread: transcribe, ask the LLM, speak the
/// answer, then post WM_VOICE_TURN_DONE so the UI re-arms listening.
///
/// Everything blocking happens off the UI thread — a real turn is 2-6 s of
/// network work, and doing it inline would freeze the pig mid-hop.
unsafe fn spawn_voice_turn(hwnd: HWND, wav_path: String) {
    let (backend, local_url, api_key, asr_model, language) = {
        let Some(cfg_arc) = config() else { return };
        let cfg = cfg_arc.lock().unwrap();
        (
            cfg.voice_backend,
            cfg.local_voice_url.clone(),
            cfg.voice_api_key().to_string(),
            cfg.asr_model.clone(),
            cfg.language,
        )
    };
    let Some(voice) = voice_engine().cloned() else { return };
    let hwnd_val = hwnd as isize;

    // Thinking pose immediately, so the user sees it noticed them
    if let Some(pig) = pig() {
        let mut p = pig.lock().unwrap();
        p.mood = PigMood::Thinking;
        p.show_bubble(match language {
            Language::Chinese => "🎤 听到了，我看看…".to_string(),
            Language::English => "🎤 Got it, let me think…".to_string(),
        });
    }
    let nd = compute_dirty_rect();
    InvalidateRect(hwnd, &nd, 1);
    set_prev_dirty(nd);

    std::thread::spawn(move || {
        let hwnd = hwnd_val as HWND;

        // 1. Speech → text
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(_) => return,
        };
        let text = match rt.block_on(voice.transcribe(backend, &local_url, &api_key, &wav_path, &asr_model)) {
            Ok(t) if !t.trim().is_empty() => t,
            Ok(_) => {
                let _ = PostMessageW(hwnd, WM_VOICE_TURN_DONE, 1, 0);
                return;
            }
            Err(e) => {
                eprintln!("hands-free ASR failed: {}", e);
                let _ = PostMessageW(hwnd, WM_VOICE_TURN_DONE, 2, 0);
                return;
            }
        };

        // 2. Text → answer
        let reply = {
            let (Some(chat), Some(cfg_arc)) = (chat(), config()) else {
                let _ = PostMessageW(hwnd, WM_VOICE_TURN_DONE, 3, 0);
                return;
            };
            let mut engine = chat.lock().unwrap();
            let cfg = cfg_arc.lock().unwrap();
            engine.process(&cfg, &text)
        };

        // 3. Speak it, then re-arm listening. Speaking inside this worker keeps
        //    the VAD paused until playback is queued, so the robot cannot hear
        //    itself through the speakers.
        unsafe { speak_reply_now(&reply) }

        let _ = PostMessageW(hwnd, WM_VOICE_TURN_DONE, 0, 0);
    });
}

/// Display + speak a reply coming from the voice worker. Must run on the UI
/// thread (it touches the pig and the window).
unsafe fn speak_reply_now(reply: &str) {
    set_last_reply(reply.to_string());
    if let Some(pig) = pig() {
        let mut p = pig.lock().unwrap();
        p.celebrate();
        let preview: String = reply.chars().take(160).collect();
        p.show_bubble(if reply.chars().count() > 160 {
            format!("{}…", preview)
        } else {
            preview
        });
    }
    let hwnd = main_hwnd();
    if !hwnd.is_null() {
        let nd = compute_dirty_rect();
        InvalidateRect(hwnd, &nd, 1);
        set_prev_dirty(nd);
    }
    maybe_auto_read();
    extract_memory_in_background();
    award_xp(Activity::VoiceTurn);
}

/// Poll the microphone once and drive the VAD. Called from WM_TIMER (20 Hz).
///
/// Only does cheap work: reads a level, feeds the state machine, and at most
/// spawns a worker. Transcription itself never happens here.
unsafe fn poll_voice_loop(hwnd: HWND) {
    let (enabled, busy) = voice_loop(|g| {
        g.as_ref().map(|v| (v.enabled, v.busy)).unwrap_or((false, false))
    });
    if !enabled || busy {
        return;
    }

    let level = G_RECORDER.with(|c| c.borrow().level());
    let now = std::time::Instant::now();

    let (event, was_capturing) = voice_loop(|g| {
        let Some(v) = g.as_mut() else { return (crate::vad::VadEvent::None, false) };
        let ev = v.vad.feed(level, now);
        (ev, v.capturing)
    });

    use crate::vad::VadEvent;
    match event {
        VadEvent::None => {}
        VadEvent::StartCapture => {
            // The monitor stream is already running, so the audio before this
            // moment is still buffered. Mark the utterance start a little behind
            // it so the onset hold never clips the first syllable.
            G_RECORDER.with(|c| {
                c.borrow().begin_utterance(PRE_ROLL_SECS);
            });
            voice_loop(|g| {
                if let Some(v) = g.as_mut() {
                    v.capturing = true;
                }
            });
            if let Some(pig) = pig() {
                pig.lock().unwrap().mood = PigMood::Talking;
            }
        }
        VadEvent::ForceCut | VadEvent::UtteranceReady(_) | VadEvent::Discarded(_) => {
            if !was_capturing {
                return;
            }
            // Slice out the utterance; the monitor stream keeps running so the
            // next turn has fresh pre-roll.
            let wav = G_RECORDER.with(|c| c.borrow_mut().take_utterance());
            voice_loop(|g| {
                if let Some(v) = g.as_mut() {
                    v.capturing = false;
                }
            });

            match event {
                VadEvent::UtteranceReady(_) | VadEvent::ForceCut => {
                    if let Some(path) = wav {
                        voice_loop(|g| {
                            if let Some(v) = g.as_mut() {
                                v.busy = true;
                            }
                        });
                        spawn_voice_turn(hwnd, path);
                    }
                }
                // Cough / click: ignore silently and keep listening
                _ => {
                    if let Some(pig) = pig() {
                        pig.lock().unwrap().mood = PigMood::Idle;
                    }
                }
            }
        }
    }
}

/// Turn hands-free conversation on or off.
unsafe fn toggle_hands_free(hwnd: HWND) {
    let now_on = voice_loop(|g| {
        let v = g.get_or_insert_with(|| VoiceLoop {
            vad: crate::vad::Vad::new(crate::vad::VadConfig::default()),
            enabled: false,
            busy: false,
            capturing: false,
        });
        v.enabled = !v.enabled;
        if !v.enabled {
            v.capturing = false;
            v.busy = false;
        }
        v.enabled
    });

    let en = current_language() == Language::English;

    if !now_on {
        let _ = G_RECORDER.with(|c| c.borrow_mut().stop());
        show_reply(
            hwnd,
            if en {
                "🔇 Hands-free mode off".to_string()
            } else {
                "🔇 语音对话已关闭".to_string()
            },
        );
        return;
    }

    // Only pure-cloud transcription needs the DashScope key. Local and
    // local-first modes work without one — demanding it here used to block
    // the headline "data never leaves the machine" mode entirely.
    let needs_key = config()
        .map(|c| {
            let cfg = c.lock().unwrap();
            cfg.voice_backend.uses_cloud() && cfg.voice_api_key().is_empty()
        })
        .unwrap_or(false);
    if needs_key {
        show_reply(
            hwnd,
            if en {
                "⚠️ Set the DashScope API key in Settings, or switch the voice backend to Local.\nListening once it's set.".to_string()
            } else {
                "⚠️ 请先在设置里填阿里云 API Key，或把语音后端改为本地。\n配好之后我就会开始听。".to_string()
            },
        );
        return;
    }

    // Open the always-on monitor. Keeping the stream open (rather than starting
    // it per turn) is what makes the pre-roll possible: the audio from *before*
    // the trigger is already sitting in the buffer.
    let opened = G_RECORDER.with(|c| c.borrow_mut().start_monitor().is_ok());
    if !opened {
        voice_loop(|g| {
            if let Some(v) = g.as_mut() {
                v.enabled = false;
            }
        });
        show_reply(
            hwnd,
            if en {
                "🎙️ Can't open the microphone — check privacy settings.".to_string()
            } else {
                "🎙️ 打不开麦克风，检查一下系统的麦克风权限。".to_string()
            },
        );
        return;
    }

    show_reply(
        hwnd,
        if en {
            "👂 Hands-free mode on — just talk to me!\nRight-click to turn it off.".to_string()
        } else {
            "👂 语音对话已开启 —— 直接跟我说话就行！\n右键可以关掉。".to_string()
        },
    );
}

/// Voice-first startup: make sure the local voice service is running, then
/// enable hands-free automatically. All in Rust — no PowerShell script needed.
///
/// * If the configured backend is cloud-only, just try hands-free immediately
///   (it will show the "set API key" hint if needed).
/// * Otherwise probe /health; if the service is down, spawn
///   `voice-service\.venv\Scripts\python.exe server.py` detached, wait for it
///   to answer, then post WM_AUTO_HANDS_FREE so the UI thread flips the mode.
unsafe fn autostart_voice(hwnd: HWND) {
    let (backend, local_url) = {
        let Some(cfg_arc) = config() else { return };
        let cfg = cfg_arc.lock().unwrap();
        (cfg.voice_backend, cfg.local_voice_url.clone())
    };

    let hwnd_val = hwnd as isize;
    std::thread::spawn(move || {
        let hwnd = hwnd_val as HWND;
        let en = current_language() == Language::English;

        if backend.uses_cloud() && !backend.uses_local() {
            // Cloud mode: nothing to launch; hands-free will hint about the key.
            let _ = unsafe { PostMessageW(hwnd, WM_AUTO_HANDS_FREE, 0, 0) };
            return;
        }

        let health_url = format!("{}/health", local_url.trim_end_matches('/'));
        let probe = || -> bool {
            let Ok(rt) = tokio::runtime::Runtime::new() else { return false };
            rt.block_on(async {
                reqwest::Client::new()
                    .get(&health_url)
                    .timeout(std::time::Duration::from_secs(2))
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false)
            })
        };

        if !probe() {
            // Locate voice-service next to the exe (dist\PiPig.exe → ..\voice-service)
            // or next to the working directory (cargo run from the repo root).
            let mut roots: Vec<std::path::PathBuf> = Vec::new();
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    roots.push(dir.to_path_buf());
                    if let Some(up) = dir.parent() {
                        roots.push(up.to_path_buf());
                    }
                }
            }
            if let Ok(cwd) = std::env::current_dir() {
                roots.push(cwd);
            }
            let svc = roots
                .iter()
                .map(|r| r.join("voice-service"))
                .find(|p| p.join("server.py").exists());

            let Some(svc_dir) = svc else {
                let _ = unsafe { PostMessageW(hwnd, WM_AUTO_HANDS_FREE, 0, 0) };
                return;
            };
            let python = svc_dir.join(".venv").join("Scripts").join("python.exe");
            if !python.exists() {
                let _ = unsafe { PostMessageW(hwnd, WM_AUTO_HANDS_FREE, 0, 0) };
                return;
            }

            unsafe {
                show_reply(
                    hwnd,
                    if en {
                        "🔊 Starting local voice service…".to_string()
                    } else {
                        "🔊 正在启动本地语音服务…".to_string()
                    },
                );
            }

            // CREATE_NO_WINDOW | DETACHED_PROCESS: a background service must not
            // flash a console nor die with the pig's process tree.
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            let port = local_url
                .rsplit(':')
                .next()
                .and_then(|p| p.trim_end_matches('/').parse::<u16>().ok())
                .unwrap_or(8765);
            let spawned = std::process::Command::new(&python)
                .arg("-X")
                .arg("utf8")
                .arg(svc_dir.join("server.py"))
                .arg("--port")
                .arg(port.to_string())
                .current_dir(&svc_dir)
                .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if spawned.is_err() {
                let _ = unsafe { PostMessageW(hwnd, WM_AUTO_HANDS_FREE, 0, 0) };
                return;
            }

            // Model load + warm-up takes ~5-10 s; poll up to 60 s.
            let mut ready = false;
            for _ in 0..60 {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if probe() {
                    ready = true;
                    break;
                }
            }
            if !ready {
                unsafe {
                    show_reply(
                        hwnd,
                        if en {
                            "⚠️ Local voice service didn't start — see voice-service.log".to_string()
                        } else {
                            "⚠️ 本地语音服务启动失败，请查看 voice-service.log".to_string()
                        },
                    );
                }
                return;
            }
        }

        let _ = unsafe { PostMessageW(hwnd, WM_AUTO_HANDS_FREE, 0, 0) };
    });
}

/// Award XP for an activity. On level-up, celebrate and announce it.
unsafe fn award_xp(activity: Activity) -> Option<u32> {
    let Some(arc) = evo() else { return None };
    let leveled = arc.lock().unwrap().record(activity);

    if leveled.is_some() {
        let en = current_language() == Language::English;
        let msg = arc.lock().unwrap().level_up_message(en);

        // Celebrate: happy hops + a bubble that outlasts the normal 14 s
        if let Some(pig) = pig() {
            let mut p = pig.lock().unwrap();
            p.celebrate();
            p.show_bubble(msg.clone());
        }
        set_last_reply(msg.clone());
        let hwnd = main_hwnd();
        if !hwnd.is_null() {
            let nd = compute_dirty_rect();
            InvalidateRect(hwnd, &nd, 1);
            set_prev_dirty(nd);
        }
        // A level-up deserves to be said out loud, even if auto-read is off
        speak_text_async(msg);
    }
    leveled
}

unsafe fn run_command(hwnd: HWND, cmd: &str) {
    let reply = {
        let (Some(chat), Some(cfg_arc)) = (chat(), config()) else { return };
        let mut engine = chat.lock().unwrap();
        let cfg = cfg_arc.lock().unwrap();
        engine.process(&cfg, cmd)
    };
    set_last_reply(reply.clone());
    show_reply(hwnd, reply);
    maybe_auto_read();
}

unsafe fn show_reply(hwnd: HWND, reply: String) {
    if let Some(pig) = pig() {
        pig.lock().unwrap().show_bubble(reply);
    }
    let old = prev_dirty();
    if old.right > old.left {
        InvalidateRect(hwnd, &old, 1);
    }
    let nd = compute_dirty_rect();
    InvalidateRect(hwnd, &nd, 1);
    set_prev_dirty(nd);
}

unsafe fn toggle_visibility(hwnd: HWND) {
    let hidden = !G_HIDDEN.load(Ordering::Relaxed);
    G_HIDDEN.store(hidden, Ordering::Relaxed);
    ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOW });
}

unsafe fn set_control_font(hwnd: HWND, size: i32) {
    if hwnd.is_null() {
        return;
    }
    let font = CreateFontW(
        -size * 20 / 15, 0, 0, 0,
        FW_NORMAL as i32, 0, 0, 0,
        DEFAULT_CHARSET as u32, 0, 0,
        CLEARTYPE_QUALITY as u32, 0,
        encode_wide("Microsoft YaHei UI").as_ptr(),
    );
    if !font.is_null() {
        // Intentionally leaked: one font per control for the app lifetime
        SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
    }
}

/// Distil long-term memory from recent turns. Runs only every few exchanges
/// (the engine counts them), and always *after* the reply is on screen.
///
/// The prompt is built cheaply under the chat lock, but the LLM round-trip runs
/// on a worker thread — otherwise the pig would freeze for several seconds
/// every fourth turn.
unsafe fn extract_memory_in_background() {
    let (Some(chat), Some(cfg_arc)) = (chat(), config()) else { return };

    let job = {
        let mut engine = chat.lock().unwrap();
        let cfg = cfg_arc.lock().unwrap();
        engine.take_memory_job(&cfg)
    };
    let Some((prompt, cfg)) = job else { return };

    let chat = chat.clone();
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Runtime::new() else { return };
        let llm = LlmClient::new();
        let ask = vec![Message {
            role: Role::User,
            content: prompt,
        }];
        if let Ok(reply) = rt.block_on(llm.chat(&cfg, &ask, None)) {
            chat.lock().unwrap().apply_memory_result(&reply);
        }
    });
}

// ── Settings Dialog ────────────────────────────────────────────
const ID_COMBO_PROVIDER: i32 = 201;
const ID_EDIT_DEEPSEEK: i32 = 202;
const ID_EDIT_DASHSCOPE: i32 = 203;
const ID_EDIT_URL: i32 = 204;
const ID_EDIT_MODEL: i32 = 205;
const ID_EDIT_SIZE: i32 = 206;
const ID_COMBO_LANG: i32 = 207;
const ID_COMBO_VOICE: i32 = 208;
const ID_CHK_AUTO_READ: i32 = 209;
const ID_CHK_MEMORY: i32 = 211;
const ID_BTN_SAVE: i32 = 210;
const ID_COMBO_BACKEND: i32 = 212;
const ID_EDIT_LOCAL_URL: i32 = 213;

/// 语音后端下拉框选项，索引与 `VoiceBackend` 一一对应
const VOICE_BACKEND_OPTIONS: &[(&str, config::VoiceBackend)] = &[
    ("本地端侧（数据不出机）", config::VoiceBackend::Local),
    ("本地优先，失败回退云端", config::VoiceBackend::LocalWithCloudFallback),
    ("云端 CosyVoice / Qwen-ASR", config::VoiceBackend::Cloud),
];

unsafe fn show_settings_dialog(hwnd: HWND) {
    let class_name = encode_wide("PiPigSettings");
    let hinstance = GetModuleHandleW(std::ptr::null());

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(settings_wnd_proc),
        hInstance: hinstance,
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        hbrBackground: CreateSolidBrush(C_DIALOG_BG),
        lpszClassName: class_name.as_ptr(),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);

    let dw = 620;
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let sh = GetSystemMetrics(SM_CYSCREEN);

    let title = encode_wide("Pi Pig 设置 / Settings");
    // Created hidden at a provisional height: the real height is only known
    // after the rows are laid out below. A hard-coded height used to push the
    // Save button below the window's client area on scaled displays.
    let dlg = CreateWindowExW(
        WS_EX_DLGMODALFRAME | WS_EX_TOPMOST,
        class_name.as_ptr(),
        title.as_ptr(),
        WS_POPUP | WS_CAPTION | WS_SYSMENU,
        (sw - dw) / 2,
        40,
        dw,
        400,
        hwnd,
        std::ptr::null_mut(),
        hinstance,
        std::ptr::null(),
    );
    if dlg.is_null() {
        return;
    }

    // Layout constants. Every row uses the same rhythm so nothing overlaps:
    // a label sits on its own line, then the control, then a gap.
    const PAD: i32 = 22;
    const LABEL_H: i32 = 20;
    const CTRL_H: i32 = 26;
    const GAP: i32 = 10;
    const FIELD_W: i32 = 320;
    let label_x = PAD;
    let ctrl_x = PAD;
    let field_w = dw - PAD * 2;

    // A group heading: bold-ish caption with a rule above it
    let mut y = 14;
    let section = |text: &str, y: &mut i32| {
        let w = encode_wide(text);
        let h = CreateWindowExW(
            0,
            encode_wide("STATIC").as_ptr(),
            w.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            label_x,
            *y,
            field_w,
            LABEL_H,
            dlg,
            0 as HMENU,
            hinstance,
            std::ptr::null(),
        );
        set_control_font(h, 15);
        *y += LABEL_H + 6;
    };

    // A normal field label, on its own line
    let label = |text: &str, y: &mut i32| {
        let w = encode_wide(text);
        let h = CreateWindowExW(
            0,
            encode_wide("STATIC").as_ptr(),
            w.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            label_x,
            *y,
            field_w,
            LABEL_H,
            dlg,
            0 as HMENU,
            hinstance,
            std::ptr::null(),
        );
        set_control_font(h, 13);
        *y += LABEL_H + 2;
    };

    let field = |id: i32, y: &mut i32, width: i32| {
        let e = encode_wide("");
        let h = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            encode_wide("EDIT").as_ptr(),
            e.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | (ES_AUTOHSCROLL as u32),
            ctrl_x,
            *y,
            width,
            CTRL_H,
            dlg,
            id as HMENU,
            hinstance,
            std::ptr::null(),
        );
        set_control_font(h, 14);
        *y += CTRL_H + GAP;
        h
    };

    // API-key field: masked so a shoulder-surfer (or screen share) sees dots.
    let secret_field = |id: i32, y: &mut i32, width: i32| {
        let h = field(id, y, width);
        SendMessageW(h, EM_SETPASSWORDCHAR, '*' as usize, 0);
        h
    };

    let combo = |id: i32, y: &mut i32, width: i32, drop_h: i32| {
        let h = CreateWindowExW(
            0,
            encode_wide("COMBOBOX").as_ptr(),
            encode_wide("").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | (CBS_DROPDOWNLIST as u32),
            ctrl_x,
            *y,
            width,
            drop_h,
            dlg,
            id as HMENU,
            hinstance,
            std::ptr::null(),
        );
        set_control_font(h, 14);
        *y += CTRL_H + GAP;
        h
    };

    let check = |id: i32, text: &str, y: &mut i32| {
        let w = encode_wide(text);
        let h = CreateWindowExW(
            0,
            encode_wide("BUTTON").as_ptr(),
            w.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | (BS_AUTOCHECKBOX as u32),
            ctrl_x,
            *y,
            field_w,
            24,
            dlg,
            id as HMENU,
            hinstance,
            std::ptr::null(),
        );
        set_control_font(h, 14);
        *y += 28;
        h
    };

    // ── 模型 ──
    section("① 模型 / Model", &mut y);
    label("模型提供商 Provider", &mut y);
    let combo_provider = combo(ID_COMBO_PROVIDER, &mut y, FIELD_W, 200);

    label("DeepSeek API Key", &mut y);
    let e_ds = secret_field(ID_EDIT_DEEPSEEK, &mut y, field_w);

    label("阿里云 DashScope API Key（云端语音需要）", &mut y);
    let e_dash = secret_field(ID_EDIT_DASHSCOPE, &mut y, field_w);

    label("自定义 Base URL（留空则用默认）", &mut y);
    let e_url = field(ID_EDIT_URL, &mut y, field_w);

    label("自定义模型（留空则用默认）", &mut y);
    let e_model = field(ID_EDIT_MODEL, &mut y, field_w);

    y += 6;
    // ── 界面 ──
    section("② 界面 / Appearance", &mut y);
    label("小猪大小 Pig size（64–240 像素）", &mut y);
    let e_size = field(ID_EDIT_SIZE, &mut y, 110);

    label("界面与回复语言 Language", &mut y);
    let combo_lang = combo(ID_COMBO_LANG, &mut y, FIELD_W, 120);

    y += 6;
    // ── 语音 ──
    section("③ 语音 / Voice", &mut y);
    label("语音后端 Backend", &mut y);
    let combo_backend = combo(ID_COMBO_BACKEND, &mut y, FIELD_W, 140);

    label("本地服务地址（仅本地后端使用）", &mut y);
    let e_local = field(ID_EDIT_LOCAL_URL, &mut y, field_w);

    label("语音音色 CosyVoice", &mut y);
    let combo_voice = combo(ID_COMBO_VOICE, &mut y, FIELD_W, 320);

    let chk_read = check(ID_CHK_AUTO_READ, "自动朗读回复 Auto-read replies", &mut y);
    let chk_mem = check(ID_CHK_MEMORY, "长期记忆（记住我的偏好）Long-term memory", &mut y);

    y += 4;
    // ── Footer note ──
    let note = encode_wide(
        "本地：需先启动 voice-service（python server.py），录音与合成均不出机。\r\n\
         云端：使用阿里云 CosyVoice / Qwen-ASR，需填写上面的 DashScope API Key。",
    );
    let note_h = CreateWindowExW(
        0,
        encode_wide("STATIC").as_ptr(),
        note.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        label_x,
        y,
        field_w,
        44,
        dlg,
        0 as HMENU,
        hinstance,
        std::ptr::null(),
    );
    set_control_font(note_h, 12);
    y += 52;

    let save = encode_wide("💾 保存 Save");
    let btn_save = CreateWindowExW(
        0,
        encode_wide("BUTTON").as_ptr(),
        save.as_ptr(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | (BS_PUSHBUTTON as u32)
            | (BS_DEFPUSHBUTTON as u32),
        (dw - 160) / 2,
        y,
        160,
        36,
        dlg,
        ID_BTN_SAVE as HMENU,
        hinstance,
        std::ptr::null(),
    );
    set_control_font(btn_save, 15);
    y += 36 + PAD;

    // Size the window to the content that was actually laid out, then centre
    // it on the work area (screen minus taskbar). This guarantees the Save
    // button is inside the client area at any DPI scale.
    let mut wr = RECT { left: 0, top: 0, right: dw, bottom: y };
    AdjustWindowRectEx(&mut wr, WS_POPUP | WS_CAPTION | WS_SYSMENU, 0, WS_EX_DLGMODALFRAME);
    let win_w = wr.right - wr.left;
    let win_h = wr.bottom - wr.top;
    let mut wa: RECT = std::mem::zeroed();
    if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0) == 0 {
        wa = RECT { left: 0, top: 0, right: sw, bottom: sh };
    }
    let px = wa.left + ((wa.right - wa.left) - win_w).max(0) / 2;
    let py = wa.top + ((wa.bottom - wa.top) - win_h).max(0) / 2;
    SetWindowPos(dlg, HWND_TOPMOST, px, py, win_w, win_h, SWP_NOACTIVATE);
    ShowWindow(dlg, SW_SHOW);
    SetForegroundWindow(dlg);

    // Populate from current config
    if let Some(config) = config() {
        let cfg = config.lock().unwrap();

        let opt_ds = encode_wide("DeepSeek");
        let opt_dash = encode_wide("阿里云 DashScope");
        SendMessageW(combo_provider, CB_ADDSTRING, 0, opt_ds.as_ptr() as LPARAM);
        SendMessageW(combo_provider, CB_ADDSTRING, 0, opt_dash.as_ptr() as LPARAM);
        let sel = match cfg.provider {
            config::Provider::DeepSeek => 0,
            config::Provider::DashScope => 1,
        };
        SendMessageW(combo_provider, CB_SETCURSEL, sel, 0);

        SetWindowTextW(e_ds, encode_wide(&cfg.deepseek_api_key).as_ptr());
        SetWindowTextW(e_dash, encode_wide(&cfg.dashscope_api_key).as_ptr());
        SetWindowTextW(e_url, encode_wide(&cfg.custom_base_url).as_ptr());
        SetWindowTextW(e_model, encode_wide(&cfg.custom_model).as_ptr());
        SetWindowTextW(e_size, encode_wide(&cfg.pig_size.to_string()).as_ptr());

        // Language combo
        for lang_label in ["中文", "English"] {
            let w = encode_wide(lang_label);
            SendMessageW(combo_lang, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
        let lang_sel = match cfg.language {
            Language::Chinese => 0,
            Language::English => 1,
        };
        SendMessageW(combo_lang, CB_SETCURSEL, lang_sel, 0);

        // Voice combo — remember which index matches the saved voice id
        let mut voice_sel = 0usize;
        for (i, (id, name, desc)) in COSYVOICE_VOICES.iter().enumerate() {
            let w = encode_wide(&format!("{} · {}", name, desc));
            SendMessageW(combo_voice, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
            if *id == cfg.tts_voice {
                voice_sel = i;
            }
        }
        SendMessageW(combo_voice, CB_SETCURSEL, voice_sel, 0);

        // Voice backend combo
        for (backend_label, _) in VOICE_BACKEND_OPTIONS {
            let w = encode_wide(backend_label);
            SendMessageW(combo_backend, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
        let backend_sel = VOICE_BACKEND_OPTIONS
            .iter()
            .position(|(_, b)| *b == cfg.voice_backend)
            .unwrap_or(0);
        SendMessageW(combo_backend, CB_SETCURSEL, backend_sel, 0);
        SetWindowTextW(e_local, encode_wide(&cfg.local_voice_url).as_ptr());

        // Checkboxes
        SendMessageW(
            chk_read,
            BM_SETCHECK,
            if cfg.auto_read { BST_CHECKED } else { BST_UNCHECKED } as usize,
            0,
        );
        SendMessageW(
            chk_mem,
            BM_SETCHECK,
            if cfg.memory_enabled { BST_CHECKED } else { BST_UNCHECKED } as usize,
            0,
        );
    }

    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        if IsWindow(dlg) == 0 {
            break;
        }
        if IsDialogMessageW(dlg, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if msg.message == WM_QUIT {
            PostQuitMessage(msg.wParam as i32);
            break;
        }
    }
}

unsafe extern "system" fn settings_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            if id == ID_BTN_SAVE {
                // Only close on a successful save — on failure the dialog stays
                // open with the error in the pig's bubble, so nothing is lost.
                if save_settings(hwnd) {
                    DestroyWindow(hwnd);
                }
            } else if id == IDCANCEL {
                // IsDialogMessageW maps Esc to IDCANCEL
                DestroyWindow(hwnd);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Returns true when the config was written to disk. A false result keeps the
/// dialog open and tells the user why, instead of a fake "saved" bubble.
unsafe fn save_settings(dlg: HWND) -> bool {
    let Some(config) = config() else { return false };
    let mut cfg = config.lock().unwrap();

    let combo = GetDlgItem(dlg, ID_COMBO_PROVIDER);
    let sel = SendMessageW(combo, CB_GETCURSEL, 0, 0) as i32;
    cfg.provider = if sel == 1 {
        config::Provider::DashScope
    } else {
        config::Provider::DeepSeek
    };

    cfg.deepseek_api_key = get_edit_text(GetDlgItem(dlg, ID_EDIT_DEEPSEEK));
    cfg.dashscope_api_key = get_edit_text(GetDlgItem(dlg, ID_EDIT_DASHSCOPE));
    cfg.custom_base_url = get_edit_text(GetDlgItem(dlg, ID_EDIT_URL));
    cfg.custom_model = get_edit_text(GetDlgItem(dlg, ID_EDIT_MODEL));

    let size_text = get_edit_text(GetDlgItem(dlg, ID_EDIT_SIZE));
    if let Ok(n) = size_text.trim().parse::<u32>() {
        cfg.pig_size = n.clamp(64, 240);
        if let Some(pig) = pig() {
            pig.lock().unwrap().set_size(cfg.pig_size as i32);
        }
    }

    // Language
    let lang_sel = SendMessageW(GetDlgItem(dlg, ID_COMBO_LANG), CB_GETCURSEL, 0, 0) as i32;
    cfg.language = if lang_sel == 1 {
        Language::English
    } else {
        Language::Chinese
    };

    // CosyVoice voice id (combo index maps into COSYVOICE_VOICES)
    let voice_sel = SendMessageW(GetDlgItem(dlg, ID_COMBO_VOICE), CB_GETCURSEL, 0, 0) as usize;
    if let Some((id, _, _)) = COSYVOICE_VOICES.get(voice_sel) {
        cfg.tts_voice = (*id).to_string();
    }

    // Voice backend (combo index maps into VOICE_BACKEND_OPTIONS)
    let backend_sel =
        SendMessageW(GetDlgItem(dlg, ID_COMBO_BACKEND), CB_GETCURSEL, 0, 0) as usize;
    if let Some((_, b)) = VOICE_BACKEND_OPTIONS.get(backend_sel) {
        cfg.voice_backend = *b;
    }
    let local_url = get_edit_text(GetDlgItem(dlg, ID_EDIT_LOCAL_URL));
    cfg.local_voice_url = if local_url.trim().is_empty() {
        crate::config::default_local_voice_url()
    } else {
        local_url.trim().trim_end_matches('/').to_string()
    };

    // Checkboxes
    cfg.auto_read =
        SendMessageW(GetDlgItem(dlg, ID_CHK_AUTO_READ), BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
    cfg.memory_enabled =
        SendMessageW(GetDlgItem(dlg, ID_CHK_MEMORY), BM_GETCHECK, 0, 0) == BST_CHECKED as isize;

    let saved = cfg.save();
    drop(cfg);

    let main = main_hwnd();
    if !main.is_null() {
        let en = current_language() == Language::English;
        let msg = match (saved, en) {
            (true, false) => "✅ 设置已保存！",
            (true, true) => "✅ Settings saved!",
            (false, false) => "⚠️ 设置保存失败：无法写入配置文件，请检查磁盘或权限。",
            (false, true) => "⚠️ Could not save settings — check disk/permissions.",
        };
        show_reply(main, msg.to_string());
    }
    saved
}

unsafe fn get_edit_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

// ── System Tray ────────────────────────────────────────────────
unsafe fn add_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ID_TRAY;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_USER_TRAY;
    nid.hIcon = create_pig_icon();

    let tip = encode_wide("Pi Pig 🐷 — 右键菜单 / right-click");
    let n = tip.len().min(nid.szTip.len());
    for (dst, src) in nid.szTip.iter_mut().zip(tip.iter()) {
        *dst = *src;
        if n == 0 { break; }
    }
    // Guarantee null termination within bounds
    if n < nid.szTip.len() {
        nid.szTip[n] = 0;
    } else {
        nid.szTip[nid.szTip.len() - 1] = 0;
    }

    Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ID_TRAY;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

/// Tray icon built from the embedded sprite artwork: the idle frame is
/// stretched into a 32x32 colour bitmap, and the magenta color-key is turned
/// into a 1bpp transparency mask.
unsafe fn create_pig_icon() -> HICON {
    let size = 32;
    let screen_dc = GetDC(std::ptr::null_mut());
    if screen_dc.is_null() {
        return std::ptr::null_mut();
    }

    let (src, sw, sh) = match sprites().and_then(|s| s.dc("idle").map(|d| (d, s.w, s.h))) {
        Some(v) => v,
        None => {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return std::ptr::null_mut();
        }
    };

    let mem_dc = CreateCompatibleDC(screen_dc);
    let color_bmp = CreateCompatibleBitmap(screen_dc, size, size);
    if mem_dc.is_null() || color_bmp.is_null() {
        if !mem_dc.is_null() { DeleteDC(mem_dc); }
        if !color_bmp.is_null() { DeleteObject(color_bmp); }
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        return std::ptr::null_mut();
    }
    let old_bmp = SelectObject(mem_dc, color_bmp);

    // Start fully transparent (magenta), then centre the sprite preserving aspect
    let bg = CreateSolidBrush(C_TRANSPARENT);
    let r = RECT { left: 0, top: 0, right: size, bottom: size };
    FillRect(mem_dc, &r, bg);
    DeleteObject(bg);

    let aspect = sw as f32 / sh as f32;
    let (dw, dh) = if aspect >= 1.0 {
        (size, ((size as f32) / aspect) as i32)
    } else {
        (((size as f32) * aspect) as i32, size)
    };
    SetStretchBltMode(mem_dc, HALFTONE);
    StretchBlt(
        mem_dc,
        (size - dw) / 2,
        (size - dh) / 2,
        dw,
        dh,
        src,
        0,
        0,
        sw,
        sh,
        SRCCOPY,
    );
    SelectObject(mem_dc, old_bmp);

    // 1bpp mask: magenta (background colour) -> transparent
    let mask_dc = CreateCompatibleDC(screen_dc);
    let mask_bmp = CreateBitmap(size, size, 1, 1, std::ptr::null());
    if mask_dc.is_null() || mask_bmp.is_null() {
        if !mask_dc.is_null() { DeleteDC(mask_dc); }
        if !mask_bmp.is_null() { DeleteObject(mask_bmp); }
        DeleteObject(color_bmp);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        return std::ptr::null_mut();
    }
    let old_mask = SelectObject(mask_dc, mask_bmp);
    SelectObject(mem_dc, color_bmp);
    SetBkColor(mem_dc, C_TRANSPARENT);
    BitBlt(mask_dc, 0, 0, size, size, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mask_dc, old_mask);

    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let icon = CreateIconIndirect(&info);

    DeleteObject(mask_bmp);
    DeleteObject(color_bmp);
    DeleteDC(mask_dc);
    DeleteDC(mem_dc);
    ReleaseDC(std::ptr::null_mut(), screen_dc);

    icon
}

// ── Helpers ────────────────────────────────────────────────────
/// UTF-16 encode with a trailing NUL, for PCWSTR/PWSTR arguments
fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
