use crate::config::{Config, Message, Role};
use reqwest::Client;
use serde_json::Value;

pub struct LlmClient {
    client: Client,
}

impl LlmClient {
    pub fn new() -> Self {
        Self {
            client: Client::new(),
        }
    }

    /// Blocking chat call — runs on a tokio runtime from the caller
    pub async fn chat(&self, config: &Config, messages: &[Message], system: Option<&str>) -> Result<String, String> {
        let api_key = config.api_key().to_string();
        let base_url = config.base_url();
        let model = config.model();

        let mut api_messages: Vec<Value> = Vec::new();
        if let Some(sys) = system {
            api_messages.push(serde_json::json!({"role": "system", "content": sys}));
        }
        for m in messages {
            let role = match m.role {
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            api_messages.push(serde_json::json!({"role": role, "content": m.content}));
        }

        let body = serde_json::json!({
            "model": model,
            "messages": api_messages,
            "stream": false,
        });

        let url = format!("{}/chat/completions", base_url);
        let response = self.client
            .post(&url)
            .header("Authorization", format!("Bearer {}", api_key))
            .header("Content-Type", "application/json")
            .json(&body)
            // Without a timeout a hung connection blocks the reply forever
            .timeout(std::time::Duration::from_secs(90))
            .send()
            .await
            .map_err(|e| format!("请求失败: {}", e))?;

        if !response.status().is_success() {
            let status = response.status();
            let err = response.text().await.unwrap_or_default();
            return Err(format!("API 错误 {}: {}", status, err));
        }

        let json: Value = response.json().await.map_err(|e| format!("解析失败: {}", e))?;
        json["choices"][0]["message"]["content"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| "响应中没有文本内容".to_string())
    }
}
