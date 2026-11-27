use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Provider {
    DeepSeek,
    DashScope,
}

impl Provider {
    pub fn default_url(&self) -> &str {
        match self {
            Provider::DeepSeek => "https://api.deepseek.com/v1",
            Provider::DashScope => "https://dashscope.aliyuncs.com/compatible-mode/v1",
        }
    }

    pub fn default_model(&self) -> &str {
        match self {
            Provider::DeepSeek => "deepseek-chat",
            Provider::DashScope => "qwen-turbo",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum Language {
    Chinese,
    English,
}

/// 语音后端选择。
///
/// `Local` 走本机的 faster-whisper + piper（voice-service/server.py），
/// 录音和合成结果都不出机；`Cloud` 是原有的阿里云 CosyVoice / Qwen-ASR；
/// `LocalWithCloudFallback` 先试本地，本地服务没起或报错时自动回退云端。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub enum VoiceBackend {
    #[default]
    Local,
    Cloud,
    LocalWithCloudFallback,
}

impl VoiceBackend {
    /// 是否允许使用本地端侧服务
    pub fn uses_local(self) -> bool {
        matches!(self, VoiceBackend::Local | VoiceBackend::LocalWithCloudFallback)
    }

    /// 本地失败后是否允许回退到云端
    pub fn allows_cloud_fallback(self) -> bool {
        matches!(self, VoiceBackend::LocalWithCloudFallback)
    }

    /// 是否允许直接使用云端
    pub fn uses_cloud(self) -> bool {
        matches!(self, VoiceBackend::Cloud)
    }
}

/// 本地语音服务默认地址（voice-service/server.py 的监听端口）
pub fn default_local_voice_url() -> String {
    "http://127.0.0.1:8765".to_string()
}

impl Language {
    /// Value for CosyVoice / Qwen-ASR `language_hints`
    pub fn hint(&self) -> &'static str {
        match self {
            Language::Chinese => "zh",
            Language::English => "en",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub provider: Provider,
    pub deepseek_api_key: String,
    pub dashscope_api_key: String,
    pub custom_base_url: String,
    pub custom_model: String,
    pub always_on_top: bool,
    pub pig_size: u32,

    pub language: Language,
    pub memory_enabled: bool,

    /// Speak replies aloud via CosyVoice
    pub auto_read: bool,
    pub tts_voice: String,
    pub tts_model: String,
    /// Speech recognition model (Qwen-Audio-ASR)
    pub asr_model: String,

    /// 语音后端。带 `serde(default)` ：旧配置文件里没有这个键时
    /// 回退到 Default，而不会让整个 Config 反序列化失败——那会
    /// 静默清空用户已填的 API Key（load() 里的 unwrap_or_default）。
    #[serde(default)]
    pub voice_backend: VoiceBackend,
    /// 本地语音服务地址
    #[serde(default = "default_local_voice_url")]
    pub local_voice_url: String,
}

impl Config {
    pub fn api_key(&self) -> &str {
        match self.provider {
            Provider::DeepSeek => &self.deepseek_api_key,
            Provider::DashScope => &self.dashscope_api_key,
        }
    }

    pub fn base_url(&self) -> String {
        if !self.custom_base_url.is_empty() {
            return self.custom_base_url.clone();
        }
        self.provider.default_url().to_string()
    }

    pub fn model(&self) -> String {
        if !self.custom_model.is_empty() {
            return self.custom_model.clone();
        }
        self.provider.default_model().to_string()
    }

    /// CosyVoice and Qwen-ASR are DashScope-native services, so they always use
    /// the DashScope key regardless of which provider backs the chat.
    pub fn voice_api_key(&self) -> &str {
        &self.dashscope_api_key
    }

    fn config_path() -> PathBuf {
        let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        path.push("pi-agent");
        fs::create_dir_all(&path).ok();
        path.push("config.json");
        path
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut cfg: Self = fs::read_to_string(&path)
            .ok()
            // Editors and PowerShell's `Set-Content -Encoding UTF8` add a UTF-8
            // BOM, which serde_json rejects. Strip it, or a hand-edited config
            // would silently reset the user's API keys to defaults.
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{FEFF}')).ok())
            .unwrap_or_default();
        // Migrate configs written before the voice defaults existed
        if cfg.tts_model.is_empty() {
            cfg.tts_model = "cosyvoice-v3-flash".to_string();
        }
        if cfg.tts_voice.is_empty() {
            cfg.tts_voice = "longanyang".to_string();
        }
        if cfg.asr_model.is_empty() {
            cfg.asr_model = "qwen-audio-3.0-asr-flash".to_string();
        }
        if cfg.local_voice_url.is_empty() {
            cfg.local_voice_url = default_local_voice_url();
        }
        cfg
    }

    pub fn save(&self) -> bool {
        let path = Self::config_path();
        match serde_json::to_string_pretty(self) {
            Ok(json) => fs::write(path, json).is_ok(),
            Err(_) => false,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: Provider::DeepSeek,
            deepseek_api_key: String::new(),
            dashscope_api_key: String::new(),
            custom_base_url: String::new(),
            custom_model: String::new(),
            always_on_top: true,
            pig_size: 150,
            language: Language::Chinese,
            memory_enabled: true,
            auto_read: false,
            tts_voice: "longanyang".to_string(),
            tts_model: "cosyvoice-v3-flash".to_string(),
            asr_model: "qwen-audio-3.0-asr-flash".to_string(),
            voice_backend: VoiceBackend::Local,
            local_voice_url: default_local_voice_url(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 升级前写出的配置文件里没有 voice_backend / local_voice_url。
    /// 如果这两个字段没标 `serde(default)`，整个 Config 会反序列化失败，
    /// 而 load() 里的 `unwrap_or_default()` 会把它静默换成空配置——
    /// 用户已填的 API Key 就这么没了。这个测试守住这条退路。
    #[test]
    fn old_config_without_voice_fields_keeps_api_keys() {
        let old_json = r#"{
            "provider": "DashScope",
            "deepseek_api_key": "sk-deepseek-kept",
            "dashscope_api_key": "sk-dashscope-kept",
            "custom_base_url": "",
            "custom_model": "",
            "always_on_top": true,
            "pig_size": 150,
            "language": "Chinese",
            "memory_enabled": true,
            "auto_read": true,
            "tts_voice": "longanhuan",
            "tts_model": "cosyvoice-v3-flash",
            "asr_model": "qwen-audio-3.0-asr-flash"
        }"#;

        let cfg: Config = serde_json::from_str(old_json)
            .expect("旧配置必须能反序列化，否则 load() 会静默清空用户设置");

        // 关键：原有字段一个都不能丢
        assert_eq!(cfg.dashscope_api_key, "sk-dashscope-kept");
        assert_eq!(cfg.deepseek_api_key, "sk-deepseek-kept");
        assert_eq!(cfg.tts_voice, "longanhuan");
        assert!(cfg.auto_read);
        assert_eq!(cfg.provider, Provider::DashScope);

        // 新字段回退到默认值
        assert_eq!(cfg.voice_backend, VoiceBackend::Local);
        assert_eq!(cfg.local_voice_url, "http://127.0.0.1:8765");
    }

    /// 新字段能正确回读，且三种后端都能序列化往返
    #[test]
    fn voice_backend_round_trips() {
        for backend in [
            VoiceBackend::Local,
            VoiceBackend::Cloud,
            VoiceBackend::LocalWithCloudFallback,
        ] {
            let mut cfg = Config::default();
            cfg.voice_backend = backend;
            cfg.local_voice_url = "http://127.0.0.1:9999".to_string();

            let json = serde_json::to_string(&cfg).unwrap();
            let back: Config = serde_json::from_str(&json).unwrap();

            assert_eq!(back.voice_backend, backend);
            assert_eq!(back.local_voice_url, "http://127.0.0.1:9999");
        }
    }

    /// 后端能力位：决定要不要走本地、要不要回退、要不要拦 API Key
    #[test]
    fn backend_capability_flags() {
        assert!(VoiceBackend::Local.uses_local());
        assert!(!VoiceBackend::Local.allows_cloud_fallback());
        assert!(!VoiceBackend::Local.uses_cloud());

        assert!(VoiceBackend::LocalWithCloudFallback.uses_local());
        assert!(VoiceBackend::LocalWithCloudFallback.allows_cloud_fallback());
        assert!(!VoiceBackend::LocalWithCloudFallback.uses_cloud());

        assert!(!VoiceBackend::Cloud.uses_local());
        assert!(!VoiceBackend::Cloud.allows_cloud_fallback());
        assert!(VoiceBackend::Cloud.uses_cloud());
    }

    /// 默认配置应该是本地端侧（隐私优先），且地址非空
    #[test]
    fn default_is_local_backend() {
        let cfg = Config::default();
        assert_eq!(cfg.voice_backend, VoiceBackend::Local);
        assert!(!cfg.local_voice_url.is_empty());
    }
}
