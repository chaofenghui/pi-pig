//! Pi Pig for Android — the same Rust pig brain as the desktop pet, running in
//! a floating overlay window so the pig wanders across the home screen.
//!
//! Architecture:
//! * Kotlin owns the Android surface: overlay window (TYPE_APPLICATION_OVERLAY),
//!   SpeechRecognizer (on-device ASR), TextToSpeech, permissions, service.
//! * Rust (this lib) owns the pet: animation state machine (shared `pi-pig-core`
//!   crate), frame decoding, wandering logic, and the LLM HTTP call.
//! * Kotlin drives `nativeTick` from a Choreographer callback (~30 fps) and
//!   blits the returned RGBA frame into the overlay's SurfaceView.
//!
//! All JNI entry points are cheap; the LLM round-trip runs on a Kotlin worker
//! thread via `nativeChat`, never on the UI thread.

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jbyteArray, jint, jlong, jstring};
use jni::JNIEnv;
use pi_pig_core::{KnowledgeBase, Pig, PigMood};
use std::sync::Mutex;

static PIG: Mutex<Option<Pig>> = Mutex::new(None);
static KB: Mutex<Option<KnowledgeBase>> = Mutex::new(None);

fn kb_context(query: &str) -> String {
    let mut guard = KB.lock().unwrap();
    let kb = guard.get_or_insert_with(KnowledgeBase::new);
    kb.build_context_prompt(query)
}

/// (Re)load the knowledge base from an external directory (app filesDir).
/// Files missing/corrupt there fall back to the compiled-in data, so this is
/// always safe to call. Kotlin calls it at service start and after the
/// auto-updater swaps in fresh JSON.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_reloadKnowledge(
    mut env: JNIEnv,
    _class: JClass,
    dir: JString,
) {
    let dir: String = env.get_string(&dir).map(|v| v.into()).unwrap_or_default();
    let kb = if dir.is_empty() {
        KnowledgeBase::new()
    } else {
        KnowledgeBase::load_from_dir(&dir)
    };
    log(&format!("knowledge loaded: {} words, {} entries (dir={})", kb.vocab.len(), kb.textbooks.len(), dir));
    *KB.lock().unwrap() = Some(kb);
}
/// Decoded RGBA frames: (name, width, height, bytes). Mirrored variants are
/// produced at load time so the pig can face left without a canvas transform.
static FRAMES: Mutex<Vec<(&'static str, u32, u32, Vec<u8>)>> = Mutex::new(Vec::new());
static SCREEN: Mutex<(i32, i32)> = Mutex::new((1080, 2400));
/// Last rendered frame handed to Kotlin (RGBA, pig-sized canvas incl. bob room)
static LAST_FRAME: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static FRAME_DIMS: Mutex<(u32, u32)> = Mutex::new((0, 0));

const BOB_ROOM: i32 = 16;

fn log(msg: &str) {
    log::info!("pipig: {}", msg);
}

/// Load the five alpha PNG frames from the APK assets (passed as bytes from
/// Kotlin, which has the AssetManager). Called once at service start.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_loadFrames(
    mut env: JNIEnv,
    _class: JClass,
    idle: JByteArray,
    blink: JByteArray,
    tilt_l: JByteArray,
    tilt_r: JByteArray,
    squash: JByteArray,
) {
    let sources: [(&'static str, JByteArray); 5] = [
        ("idle", idle),
        ("blink", blink),
        ("tilt_l", tilt_l),
        ("tilt_r", tilt_r),
        ("squash", squash),
    ];
    let mut frames = Vec::new();
    for (name, arr) in sources {
        let Ok(bytes) = env.convert_byte_array(&arr) else { continue };
        let Ok(img) = image::load_from_memory(&bytes) else {
            log(&format!("decode failed: {}", name));
            continue;
        };
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        let raw = rgba.as_raw().clone();
        frames.push((name, w, h, raw.clone()));
        // mirrored copy
        let mut flipped = vec![0u8; raw.len()];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let src = (y * w as usize + (w as usize - 1 - x)) * 4;
                let dst = (y * w as usize + x) * 4;
                flipped[dst..dst + 4].copy_from_slice(&raw[src..src + 4]);
            }
        }
        let flip_name: &'static str = match name {
            "idle" => "idle_flip",
            "blink" => "blink_flip",
            "tilt_l" => "tilt_l_flip",
            "tilt_r" => "tilt_r_flip",
            _ => "squash_flip",
        };
        frames.push((flip_name, w, h, flipped));
    }
    log(&format!("loaded {} frames", frames.len()));
    *FRAMES.lock().unwrap() = frames;
}

/// (Re)create the pig for a screen size. `height` is the pig's on-screen height
/// in pixels; width follows the sprite aspect ratio.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_init(
    _env: JNIEnv,
    _class: JClass,
    screen_w: jint,
    screen_h: jint,
    pig_height: jint,
) {
    *SCREEN.lock().unwrap() = (screen_w, screen_h);
    let aspect = FRAMES
        .lock()
        .unwrap()
        .first()
        .map(|(_, w, h, _)| *w as f32 / *h as f32)
        .unwrap_or(0.92);
    let mut pig = Pig::new(screen_w, screen_h, pig_height, aspect);
    // Android: walk along the bottom of the screen, above the nav bar
    pig.y = screen_h - pig_height - 120;
    *PIG.lock().unwrap() = Some(pig);
    log("pig initialised");
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_setMood(
    _env: JNIEnv,
    _class: JClass,
    mood: jint,
) {
    if let Some(p) = PIG.lock().unwrap().as_mut() {
        p.mood = match mood {
            1 => PigMood::Happy,
            2 => PigMood::Thinking,
            3 => PigMood::Talking,
            _ => PigMood::Idle,
        };
        if mood == 1 {
            p.celebrate();
        }
    }
}

/// Advance the animation one tick and render the current frame into an RGBA
/// buffer sized to the pig (plus bob headroom). Returns the buffer; Kotlin
/// blits it at (nativeX, nativeY). Cheap: one memcpy of ~150×160×4 bytes.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_tick(
    env: JNIEnv,
    _class: JClass,
) -> jbyteArray {
    let (sw, sh) = *SCREEN.lock().unwrap();
    let mut pig_guard = PIG.lock().unwrap();
    let Some(pig) = pig_guard.as_mut() else {
        return env.new_byte_array(0).unwrap().into_raw();
    };
    pig.tick(sw, sh);
    // keep the Android floor line (Pig::tick recomputes a desktop-style floor)
    pig.y = sh - pig.height - 120;

    let name = pig.frame_name();
    let frames = FRAMES.lock().unwrap();
    let frame = frames.iter().find(|(n, _, _, _)| *n == name);
    let empty = env.new_byte_array(0).unwrap().into_raw();
    let Some((_, fw, fh, raw)) = frame else { return empty };

    // Scale the source to the pig's on-screen size with bilinear filtering and
    // sub-pixel bob offset — smooth, not chunky nearest-neighbour.
    let out_w = pig.width.max(1) as u32;
    let out_h = (pig.height + BOB_ROOM).max(1) as u32;
    let mut out = vec![0u8; (out_w * out_h * 4) as usize];
    let y_off = (BOB_ROOM as f32 + pig.bob_f).max(0.0);
    let fw = *fw as f32;
    let fh = *fh as f32;
    let scale_x = fw / out_w as f32;
    let scale_y = fh / pig.height.max(1) as f32;
    let fw_i = fw as i32;
    let fh_i = fh as i32;
    for y in 0..out_h {
        let sy = y as f32 - y_off;
        if sy < 0.0 || sy >= pig.height as f32 {
            continue;
        }
        let fy = sy * scale_y;
        let y0 = (fy.floor() as i32).clamp(0, fh_i - 1);
        let y1 = (y0 + 1).min(fh_i - 1);
        let wy = fy - y0 as f32;
        for x in 0..out_w {
            let fx = x as f32 * scale_x;
            let x0 = (fx.floor() as i32).clamp(0, fw_i - 1);
            let x1 = (x0 + 1).min(fw_i - 1);
            let wx = fx - x0 as f32;
            let i00 = ((y0 * fw_i + x0) * 4) as usize;
            let i01 = ((y0 * fw_i + x1) * 4) as usize;
            let i10 = ((y1 * fw_i + x0) * 4) as usize;
            let i11 = ((y1 * fw_i + x1) * 4) as usize;
            let dst = ((y * out_w + x) * 4) as usize;
            for c in 0..4 {
                let top = raw[i00 + c] as f32 * (1.0 - wx) + raw[i01 + c] as f32 * wx;
                let bot = raw[i10 + c] as f32 * (1.0 - wx) + raw[i11 + c] as f32 * wx;
                out[dst + c] = (top * (1.0 - wy) + bot * wy).round() as u8;
            }
        }
    }
    *FRAME_DIMS.lock().unwrap() = (out_w, out_h);
    *LAST_FRAME.lock().unwrap() = out.clone();
    match env.byte_array_from_slice(&out) {
        Ok(arr) => arr.into_raw(),
        Err(_) => empty,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigX(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.x).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigY(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.y - BOB_ROOM).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigW(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.width).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigH(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.height + BOB_ROOM).unwrap_or(0)
}

/// Drag support: Kotlin reports touch deltas while the user drags the pig.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_dragTo(
    _env: JNIEnv,
    _class: JClass,
    x: jint,
    y: jint,
) {
    let (sw, sh) = *SCREEN.lock().unwrap();
    if let Some(p) = PIG.lock().unwrap().as_mut() {
        p.dragging = true;
        p.auto_move = false;
        p.x = x.clamp(0, sw - p.width);
        p.y = y.clamp(0, sh - p.height);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_dragEnd(_env: JNIEnv, _class: JClass) {
    if let Some(p) = PIG.lock().unwrap().as_mut() {
        p.dragging = false;
        p.auto_move = true;
    }
}

/// One conversation turn: send the transcript to an OpenAI-compatible endpoint
/// and return the reply. Runs on a Kotlin worker thread (blocking HTTP is fine
/// there). Returns an error string prefixed with "ERR:" on failure.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_chat(
    mut env: JNIEnv,
    _class: JClass,
    base_url: JString,
    api_key: JString,
    model: JString,
    system: JString,
    user_text: JString,
) -> jstring {
    let mut get = |s: JString| -> String {
        env.get_string(&s).map(|v| v.into()).unwrap_or_default()
    };
    let base_url = get(base_url);
    let api_key = get(api_key);
    let model = get(model);
    let mut system = get(system);
    let user_text = get(user_text);

    // ground the answer in the built-in knowledge base when it matches
    let ctx = kb_context(&user_text);
    if !ctx.is_empty() {
        system.push_str("\n\n");
        system.push_str(&ctx);
    }

    let reply = chat_blocking(&base_url, &api_key, &model, &system, &user_text);
    env.new_string(reply).unwrap().into_raw()
}

/// Knowledge-base context for a transcript (used by the Kotlin two-stage
/// voice path before it calls the text brain). Empty string when nothing matches.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_knowledgeContext(
    mut env: JNIEnv,
    _class: JClass,
    query: JString,
) -> jstring {
    let q: String = env.get_string(&query).map(|v| v.into()).unwrap_or_default();
    let ctx = kb_context(&q);
    env.new_string(ctx).unwrap().into_raw()
}

fn chat_blocking(base_url: &str, api_key: &str, model: &str, system: &str, user: &str) -> String {
    if api_key.trim().is_empty() {
        return "ERR:🔑 还没配置 API Key～打开 Pi Pig 应用设置，填入 DeepSeek 或阿里云的 Key 就能聊天啦！".into();
    }
    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
        "stream": false,
    });
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(90))
        .build();
    match agent
        .post(&url)
        .set("Authorization", &format!("Bearer {}", api_key))
        .send_json(body)
    {
        Ok(resp) => match resp.into_json::<serde_json::Value>() {
            Ok(json) => json["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("ERR:回复解析失败")
                .to_string(),
            Err(e) => format!("ERR:回复解析失败: {}", e),
        },
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            format!("ERR:API 错误 {}: {}", code, text)
        }
        Err(e) => format!("ERR:请求失败: {}", e),
    }
}

/// android_logger init — called from Kotlin before anything else.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_initLog(_env: JNIEnv, _class: JClass) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("pipig"),
    );
    log("native lib ready");
}