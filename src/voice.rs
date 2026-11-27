use crate::config::VoiceBackend;
use base64::Engine;
use reqwest::Client;
use rodio::{Decoder, OutputStream, Sink};
use serde_json::Value;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// DashScope CosyVoice system voices (verified against the official voice list).
/// `(voice_id, display_name, description)`
pub const COSYVOICE_VOICES: &[(&str, &str, &str)] = &[
    ("longanyang", "龙安洋", "阳光大男孩 · 中英"),
    ("longanhuan", "龙安欢", "欢脱元气女 · 中英"),
    ("longanhuan_v3", "龙安欢 V3", "元气女 · 多方言"),
    ("longhuhu_v3", "龙呼呼", "天真烂漫女童 · 中英"),
    ("longjielidou_v3", "龙杰力豆", "阳光顽皮男童 · 中英"),
    ("longpaopao_v3", "龙泡泡", "飞天泡泡音 · 中英"),
    ("longshanshan_v3", "龙闪闪", "戏剧化童声 · 中英"),
    ("longniuniu_v3", "龙牛牛", "阳光男童 · 中英"),
    ("longfei_v3", "龙飞", "热血磁性男 · 中英"),
    ("longyingxiao_v3", "龙应笑", "清甜推销女 · 中英"),
    ("longyingxun_v3", "龙应询", "年轻青涩男 · 中英"),
    ("longyingjing_v3", "龙应静", "低调冷静女 · 中英"),
    ("longlaotie_v3", "龙老铁", "东北直率男 · 中英"),
    ("longjiaxin_v3", "龙嘉欣", "优雅粤语女 · 粤英"),
    ("loongabby_v3", "Abby", "美式英文女"),
    ("loongandy_v3", "Andy", "美式英文男"),
    ("loongemily_v3", "Emily", "英式英文女"),
    ("loongeric_v3", "Eric", "英式英文男"),
];

const TTS_URL: &str = "https://dashscope.aliyuncs.com/api/v1/services/audio/tts/SpeechSynthesizer";
const ASR_URL: &str =
    "https://dashscope.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation";

/// 一次语音合成请求所需的全部参数。
///
/// 云端字段（api_key/voice/model/hint）和本地字段（local_url）共存，
/// 由 `backend` 决定走哪条路。比把 8 个参数散着传清楚。
#[derive(Clone)]
pub struct SpeakRequest {
    pub text: String,
    pub backend: VoiceBackend,
    pub local_url: String,
    pub api_key: String,
    pub voice: String,
    pub model: String,
    pub hint: String,
}

enum Job {
    Speak(SpeakRequest),
    Stop,
}

/// CosyVoice TTS + Qwen-Audio-ASR client.
///
/// All audio-device work happens on one dedicated worker thread that owns the
/// `OutputStream`; the UI thread only sends jobs. That keeps the raw audio
/// handles (which are neither `Send` nor `Sync`) off the shared state, so this
/// type itself is cheaply cloneable and safe to stash in a global.
#[derive(Clone)]
pub struct Voice {
    tx: Sender<Job>,
    speaking: Arc<AtomicBool>,
}

impl Voice {
    pub fn new() -> Self {
        let (tx, rx) = channel::<Job>();
        let speaking = Arc::new(AtomicBool::new(false));
        let worker_speaking = speaking.clone();

        std::thread::spawn(move || {
            // rodio 0.19: try_default() yields (stream, handle); the stream must
            // stay alive or playback is cut off immediately.
            let (_stream, handle) = match OutputStream::try_default() {
                Ok(pair) => pair,
                Err(e) => {
                    eprintln!("no audio output device: {}", e);
                    return;
                }
            };

            let rt = match tokio::runtime::Runtime::new() {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("audio runtime init failed: {}", e);
                    return;
                }
            };
            let client = Client::new();
            let mut sink: Option<Sink> = None;

            while let Ok(job) = rx.recv() {
                match job {
                    Job::Stop => {
                        worker_speaking.store(false, Ordering::Relaxed);
                        if let Some(s) = sink.take() {
                            s.stop();
                        }
                    }
                    Job::Speak(req) => {
                        // Interrupt whatever is playing
                        if let Some(s) = sink.take() {
                            s.stop();
                        }
                        worker_speaking.store(true, Ordering::Relaxed);

                        let audio = rt.block_on(synthesise(&client, &req));

                        match audio {
                            Ok(bytes) => match Sink::try_new(&handle) {
                                Ok(s) => {
                                    match Decoder::new(Cursor::new(bytes)) {
                                        Ok(src) => {
                                            s.append(src);
                                            // Keep the sink alive; poll for stop requests
                                            while !s.empty()
                                                && worker_speaking.load(Ordering::Relaxed)
                                            {
                                                std::thread::sleep(std::time::Duration::from_millis(40));
                                            }
                                            s.stop();
                                        }
                                        Err(e) => eprintln!("audio decode failed: {}", e),
                                    }
                                }
                                Err(e) => eprintln!("audio sink failed: {}", e),
                            },
                            Err(e) => eprintln!("TTS failed: {}", e),
                        }

                        worker_speaking.store(false, Ordering::Relaxed);
                    }
                }
            }
        });

        Self { tx, speaking }
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.speaking.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Job::Stop);
    }

    /// Queue text for CosyVoice playback (non-blocking)
    /// 把文本排队给语音 worker 合成并播放（非阻塞）
    pub fn speak(&self, req: SpeakRequest) {
        if req.text.trim().is_empty() {
            return;
        }
        let _ = self.tx.send(Job::Speak(req));
    }

    /// 语音识别：根据 backend 选本地端侧服务或云端 Qwen-ASR。
    ///
    /// 云端走 Paraformer，它需要 *公开* 的文件 URL，本地录音没有；
    /// 所以那个接口收 base64 data URI。本地服务直接收 WAV 字节。
    pub async fn transcribe(
        &self,
        backend: VoiceBackend,
        local_url: &str,
        api_key: &str,
        wav_path: &str,
        model: &str,
    ) -> Result<String, String> {
        let client = Client::new();

        if backend.uses_local() {
            match transcribe_local(&client, local_url, wav_path).await {
                Ok(text) => return Ok(text),
                Err(e) => {
                    if !backend.allows_cloud_fallback() {
                        return Err(e);
                    }
                    eprintln!("本地 ASR 失败，回退云端: {}", e);
                }
            }
        }

        transcribe_with(&client, api_key, wav_path, model).await
    }
}

/// 本地端侧 TTS（voice-service/server.py 的 POST /tts）。
///
/// 请求体是 JSON，响应直接是 WAV 字节——比云端简单，
/// 云端还得先拿 OSS 链接再下载一次。
async fn synthesise_local(
    client: &Client,
    base_url: &str,
    text: &str,
) -> Result<Vec<u8>, String> {
    let url = format!("{}/tts", base_url.trim_end_matches('/'));
    let body = serde_json::json!({ "text": text });

    let resp = client
        .post(&url)
        .json(&body)
        // 端侧合成比云端快得多，但长文本仍可能超默认值，给足余量
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| format!("本地 TTS 请求失败（服务是否已启动？）: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let err = resp.text().await.unwrap_or_default();
        return Err(format!("本地 TTS 错误 {}: {}", status, err));
    }

    let audio = resp
        .bytes()
        .await
        .map_err(|e| format!("本地 TTS 音频读取失败: {}", e))?;

    if audio.len() < 100 {
        return Err("本地 TTS 返回的音频为空".into());
    }
    Ok(audio.to_vec())
}

/// 本地端侧 ASR（voice-service/server.py 的 POST /asr）。
///
/// 直接上传 WAV 字节（不做 base64），服务端自己重采样到 16kHz。
async fn transcribe_local(
    client: &Client,
    base_url: &str,
    wav_path: &str,
) -> Result<String, String> {
    let bytes = std::fs::read(wav_path).map_err(|e| format!("读取录音失败: {}", e))?;
    if bytes.len() < 1000 {
        return Err("录音太短，请重新录制".into());
    }

    let url = format!("{}/asr", base_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header("Content-Type", "application/octet-stream")
        .body(bytes)
        // small 模型在负载高时 RTF 会到 ~0.7，长录音需要足够余量
        .timeout(std::time::Duration::from_secs(180))
        .send()
        .await
        .map_err(|e| format!("本地 ASR 请求失败（服务是否已启动？）: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let err = resp.text().await.unwrap_or_default();
        return Err(format!("本地 ASR 错误 {}: {}", status, err));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("本地 ASR 响应解析失败: {}", e))?;

    let text = json["text"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();

    if text.is_empty() {
        return Err(format!("本地 ASR 没识别出文字: {}", json));
    }
    Ok(text)
}

/// 根据 backend 合成语音：本地优先，失败时按配置回退云端。
async fn synthesise(client: &Client, req: &SpeakRequest) -> Result<Vec<u8>, String> {
    if req.backend.uses_local() {
        match synthesise_local(client, &req.local_url, &req.text).await {
            Ok(bytes) => return Ok(bytes),
            Err(e) => {
                if !req.backend.allows_cloud_fallback() {
                    return Err(e);
                }
                eprintln!("本地 TTS 失败，回退云端: {}", e);
            }
        }
    }

    synthesise_cloud(
        client,
        &req.api_key,
        &req.text,
        &req.voice,
        &req.model,
        &req.hint,
    )
    .await
}

/// CosyVoice non-streaming synthesis.
///
/// The response carries `output.audio.url` (an OSS link valid 24h) rather than
/// inline audio, so this synthesises, then downloads, then returns the bytes.
async fn synthesise_cloud(
    client: &Client,
    api_key: &str,
    text: &str,
    voice: &str,
    model: &str,
    hint: &str,
) -> Result<Vec<u8>, String> {
    if api_key.is_empty() {
        return Err("未配置阿里云 API Key，无法语音合成".into());
    }

    let mut input = serde_json::json!({
        "text": text,
        "voice": voice,
        "format": "wav",
        "sample_rate": 24000,
    });
    if !hint.is_empty() {
        input["language_hints"] = serde_json::json!([hint]);
    }

    let body = serde_json::json!({ "model": model, "input": input });

    let resp = client
        .post(TTS_URL)
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Content-Type", "application/json")
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| format!("TTS 请求失败: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let err = resp.text().await.unwrap_or_default();
        return Err(format!("TTS 错误 {}: {}", status, err));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("TTS 响应解析失败: {}", e))?;

    let url = json["output"]["audio"]["url"]
        .as_str()
        .ok_or_else(|| format!("TTS 响应中没有音频 URL: {}", json))?;

    let audio = client
        .get(url)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| format!("音频下载失败: {}", e))?
        .bytes()
        .await
        .map_err(|e| format!("音频读取失败: {}", e))?;

    Ok(audio.to_vec())
}

/// Read the sample rate from a RIFF/WAVE header (offset 24, little-endian u32).
/// Falls back to 16000 if the header is malformed.
fn wav_sample_rate(bytes: &[u8]) -> u32 {
    if bytes.len() < 28 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return 16000;
    }
    u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]])
}

async fn transcribe_with(
    client: &Client,
    api_key: &str,
    wav_path: &str,
    model: &str,
) -> Result<String, String> {
    if api_key.is_empty() {
        return Err("未配置阿里云 API Key，无法语音识别".into());
    }

    let bytes = std::fs::read(wav_path).map_err(|e| format!("读取录音失败: {}", e))?;
    if bytes.len() < 1000 {
        return Err("录音太短，请重新录制".into());
    }

    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let data_uri = format!("data:audio/wav;base64,{}", b64);

    // The recorder captures at the device's native rate (often 48 kHz), so read
    // the true rate from the WAV header — telling the API "16000" would make it
    // misinterpret playback speed and return garbage.
    let sample_rate = wav_sample_rate(&bytes);

    let body = serde_json::json!({
        "model": model,
        "input": {
            "messages": [{
                "role": "user",
                "content": [{
                    "type": "input_audio",
                    "input_audio": { "data": data_uri, "format": "wav" }
                }]
            }]
        },
        "parameters": {
            "format": "wav",
            "sample_rate": sample_rate.to_string(),
            "language_hints": ["zh", "en"]
        }
    });

    let resp = client
        .post(ASR_URL)
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Content-Type", "application/json")
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| format!("ASR 请求失败: {}", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let err = resp.text().await.unwrap_or_default();
        return Err(format!("ASR 错误 {}: {}", status, err));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("ASR 响应解析失败: {}", e))?;

    // content may be a plain string or an array of {text: ...} parts
    let content = &json["output"]["choices"][0]["message"]["content"];
    if let Some(s) = content.as_str() {
        if !s.trim().is_empty() {
            return Ok(s.to_string());
        }
    }
    if let Some(arr) = content.as_array() {
        let text: String = arr
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("");
        if !text.is_empty() {
            return Ok(text);
        }
    }

    Err(format!("ASR 响应中没有识别文本: {}", json))
}
