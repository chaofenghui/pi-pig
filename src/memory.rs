use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UserProfile {
    pub preferences: Vec<String>,
    pub facts: Vec<String>,
    pub summaries: Vec<Summary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Summary {
    pub text: String,
    pub date: String,
}

impl UserProfile {
    fn path() -> PathBuf {
        let mut p = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        p.push("pi-agent");
        fs::create_dir_all(&p).ok();
        p.push("memory.json");
        p
    }

    pub fn load() -> Self {
        let path = Self::path();
        fs::read_to_string(&path)
            .ok()
            // Strip a UTF-8 BOM if present (see Evolution::load) so a
            // hand-edited memory file is not silently discarded.
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{FEFF}')).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            fs::write(path, json).ok();
        }
    }

    pub fn clear(&mut self) {
        self.preferences.clear();
        self.facts.clear();
        self.summaries.clear();
        self.save();
    }

    pub fn is_empty(&self) -> bool {
        self.preferences.is_empty() && self.facts.is_empty() && self.summaries.is_empty()
    }

    /// Build a system prompt snippet from memory
    pub fn to_system_prompt(&self) -> String {
        if self.is_empty() {
            return String::new();
        }

        let mut parts = Vec::new();
        parts.push("以下是你对用户的长期记忆，请在回复中自然地运用这些信息：".to_string());

        if !self.preferences.is_empty() {
            parts.push(format!("用户偏好：{}", self.preferences.join("；")));
        }
        if !self.facts.is_empty() {
            parts.push(format!("用户画像：{}", self.facts.join("；")));
        }
        if !self.summaries.is_empty() {
            let recent: Vec<_> = self.summaries.iter().rev().take(5).collect();
            let summary_text: Vec<_> = recent.iter().map(|s| format!("[{}] {}", s.date, s.text)).collect();
            parts.push(format!("近期摘要：{}", summary_text.join(" | ")));
        }

        parts.join("\n")
    }

    /// Build an English system prompt snippet
    pub fn to_system_prompt_en(&self) -> String {
        if self.is_empty() {
            return String::new();
        }

        let mut parts = Vec::new();
        parts.push("Here is your long-term memory about the user. Use this information naturally in your replies:".to_string());

        if !self.preferences.is_empty() {
            parts.push(format!("Preferences: {}", self.preferences.join("; ")));
        }
        if !self.facts.is_empty() {
            parts.push(format!("User profile: {}", self.facts.join("; ")));
        }
        if !self.summaries.is_empty() {
            let recent: Vec<_> = self.summaries.iter().rev().take(5).collect();
            let summary_text: Vec<_> = recent.iter().map(|s| format!("[{}] {}", s.date, s.text)).collect();
            parts.push(format!("Recent summaries: {}", summary_text.join(" | ")));
        }

        parts.join("\n")
    }
}

/// Build the extraction prompt that asks LLM to extract memory from conversation
pub fn extraction_prompt(conversation_text: &str, existing: &UserProfile) -> String {
    let existing_prefs = if existing.preferences.is_empty() {
        "（暂无）".to_string()
    } else {
        existing.preferences.join("；")
    };
    let existing_facts = if existing.facts.is_empty() {
        "（暂无）".to_string()
    } else {
        existing.facts.join("；")
    };

    format!(
        r#"你是一个记忆提取助手。请分析以下对话，从中提取：
1. 用户偏好（用户喜欢什么、不喜欢什么、习惯、风格偏好等）
2. 用户画像（用户的职业、技能、兴趣、常用工具等客观事实）

已有偏好：{existing_prefs}
已有画像：{existing_facts}

对话内容：
{conversation_text}

请以 JSON 格式回复，格式如下（只回复 JSON，不要其他内容）：
{{"preferences": ["偏好1", "偏好2"], "facts": ["事实1", "事实2"]}}

如果没有新的信息需要提取，返回：
{{"preferences": [], "facts": []}}

注意：
- 只提取明确的信息，不要猜测
- 合并已有信息，去重
- 每条信息尽量简洁（一句话）
- 用中文记录"#
    )
}

pub fn extraction_prompt_en(conversation_text: &str, existing: &UserProfile) -> String {
    let existing_prefs = if existing.preferences.is_empty() {
        "(none)".to_string()
    } else {
        existing.preferences.join("; ")
    };
    let existing_facts = if existing.facts.is_empty() {
        "(none)".to_string()
    } else {
        existing.facts.join("; ")
    };

    format!(
        r#"You are a memory extraction assistant. Analyze the following conversation and extract:
1. User preferences (likes, dislikes, habits, style preferences, etc.)
2. User profile (occupation, skills, interests, tools used, etc.)

Existing preferences: {existing_prefs}
Existing profile: {existing_facts}

Conversation:
{conversation_text}

Reply in JSON format only (no other text):
{{"preferences": ["pref1", "pref2"], "facts": ["fact1", "fact2"]}}

If no new information to extract:
{{"preferences": [], "facts": []}}

Rules:
- Only extract explicit information, don't guess
- Merge with existing info, deduplicate
- Keep each item concise (one sentence)
- Record in English"#
    )
}

/// Parse an LLM extraction response into new (preferences, facts).
///
/// Pure and side-effect free so it can be unit-tested without touching the
/// on-disk profile. Handles markdown fences and surrounding prose.
pub fn parse_extraction(response: &str) -> (Vec<String>, Vec<String>) {
    // Strip markdown fences, then locate the outermost JSON object. The model
    // sometimes adds prose around the JSON, so search rather than assume.
    let stripped: String = response
        .lines()
        .filter(|l| !l.trim_start().starts_with("```"))
        .collect::<Vec<_>>()
        .join("\n");

    let Some(json_str) = extract_json_object(&stripped) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&json_str) else {
        return (Vec::new(), Vec::new());
    };

    let collect = |key: &str| -> Vec<String> {
        val[key]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };

    (collect("preferences"), collect("facts"))
}

/// Merge an LLM extraction response into the profile and persist it.
/// Returns true if anything new was learned.
pub fn merge_extraction(profile: &mut UserProfile, response: &str, date: &str) -> bool {
    let learned = merge_into(profile, response, date);
    if learned {
        profile.save();
    }
    learned
}

/// Pure in-memory merge — no disk I/O, so it is safe to unit-test without
/// touching the user's real memory file.
///
/// The response is raw JSON (possibly markdown-fenced), so it is deliberately
/// NOT stored verbatim as a summary — doing so would feed JSON noise back into
/// the system prompt on later turns.
pub fn merge_into(profile: &mut UserProfile, response: &str, date: &str) -> bool {
    let (prefs, facts) = parse_extraction(response);

    let mut learned = false;
    let mut new_items: Vec<String> = Vec::new();

    for s in prefs {
        if !profile.preferences.contains(&s) {
            profile.preferences.push(s.clone());
            new_items.push(s);
            learned = true;
        }
    }
    for s in facts {
        if !profile.facts.contains(&s) {
            profile.facts.push(s.clone());
            new_items.push(s);
            learned = true;
        }
    }

    if learned {
        // Record a dated note of what was newly learned.
        let note: String = new_items.join("; ");
        profile.summaries.push(Summary {
            text: note.chars().take(120).collect(),
            date: date.to_string(),
        });
        // Keep only the most recent summaries
        if profile.summaries.len() > 30 {
            let drain = profile.summaries.len() - 30;
            profile.summaries.drain(..drain);
        }
    }
    learned
}

/// Return the substring covering the first balanced `{...}` block, if any.
fn extract_json_object(text: &str) -> Option<String> {
    let start = text.find('{')?;
    let bytes: Vec<char> = text[start..].chars().collect();

    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;

    for (i, ch) in bytes.iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if *ch == '\\' {
                escaped = true;
            } else if *ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(bytes[..=i].iter().collect());
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_json() {
        let (prefs, facts) = parse_extraction(
            r#"{"preferences": ["喜欢简洁的回答"], "facts": ["用户是初中生"]}"#,
        );
        assert_eq!(prefs, vec!["喜欢简洁的回答"]);
        assert_eq!(facts, vec!["用户是初中生"]);
    }

    #[test]
    fn parses_markdown_fenced_json() {
        let resp = "```json\n{\"preferences\": [\"a\"], \"facts\": [\"b\"]}\n```";
        let (prefs, facts) = parse_extraction(resp);
        assert_eq!(prefs, vec!["a"]);
        assert_eq!(facts, vec!["b"]);
    }

    #[test]
    fn parses_json_wrapped_in_prose() {
        let resp = "好的，我提取到了以下信息：\n{\"preferences\": [\"x\"], \"facts\": []}\n希望有帮助！";
        let (prefs, facts) = parse_extraction(resp);
        assert_eq!(prefs, vec!["x"]);
        assert!(facts.is_empty());
    }

    #[test]
    fn handles_empty_extraction() {
        let (prefs, facts) = parse_extraction(r#"{"preferences": [], "facts": []}"#);
        assert!(prefs.is_empty());
        assert!(facts.is_empty());
    }

    #[test]
    fn rejects_non_json_without_panicking() {
        for bad in ["", "not json at all", "{unclosed", "```json\n```", "null"] {
            let (prefs, facts) = parse_extraction(bad);
            assert!(prefs.is_empty() && facts.is_empty(), "failed on input: {bad:?}");
        }
    }

    #[test]
    fn trims_whitespace_and_drops_empty_strings() {
        let (prefs, facts) =
            parse_extraction(r#"{"preferences": ["  a  ", "", "   "], "facts": [" b "]}"#);
        assert_eq!(prefs, vec!["a"]);
        assert_eq!(facts, vec!["b"]);
    }

    #[test]
    fn braces_inside_strings_do_not_break_extraction() {
        // A naive brace counter would stop at the first `}` inside the string.
        let resp = r#"{"preferences": ["likes {curly} braces"], "facts": ["ok"]}"#;
        let (prefs, facts) = parse_extraction(resp);
        assert_eq!(prefs, vec!["likes {curly} braces"]);
        assert_eq!(facts, vec!["ok"]);
    }

    #[test]
    fn escaped_quotes_inside_strings_are_handled() {
        let resp = r#"{"preferences": ["said \"hi\" loudly"], "facts": []}"#;
        let (prefs, _) = parse_extraction(resp);
        assert_eq!(prefs, vec!["said \"hi\" loudly"]);
    }

    #[test]
    fn chinese_content_survives_round_trip() {
        let resp = "{\"preferences\": [\"喜欢用中文交流\", \"偏好简短回答\"], \
                    \"facts\": [\"用户在学习英语\", \"用户住在上海\"]}";
        let (prefs, facts) = parse_extraction(resp);
        assert_eq!(prefs.len(), 2);
        assert_eq!(facts.len(), 2);
        assert!(prefs[0].contains("中文"));
        assert!(facts[1].contains("上海"));
    }

    #[test]
    fn merge_dedupes_and_reports_learning() {
        let mut profile = UserProfile {
            preferences: vec!["already known".to_string()],
            facts: vec![],
            summaries: vec![],
        };
        // First item is a duplicate, second is new
        let learned = merge_into(
            &mut profile,
            r#"{"preferences": ["already known", "brand new"], "facts": ["a fact"]}"#,
            "2026-11-16",
        );
        assert!(learned);
        assert_eq!(profile.preferences, vec!["already known", "brand new"]);
        assert_eq!(profile.facts, vec!["a fact"]);
        // Summary must be human-readable, never raw JSON
        assert_eq!(profile.summaries.len(), 1);
        assert!(!profile.summaries[0].text.contains('{'));
        assert!(profile.summaries[0].text.contains("brand new"));
        assert_eq!(profile.summaries[0].date, "2026-11-16");
    }

    #[test]
    fn merge_reports_no_learning_when_all_duplicates() {
        let mut profile = UserProfile {
            preferences: vec!["known".to_string()],
            facts: vec![],
            summaries: vec![],
        };
        let learned = merge_into(
            &mut profile,
            r#"{"preferences": ["known"], "facts": []}"#,
            "2026-11-16",
        );
        assert!(!learned);
        assert!(profile.summaries.is_empty());
    }

    #[test]
    fn summaries_are_capped() {
        let mut profile = UserProfile::default();
        for i in 0..40 {
            merge_into(
                &mut profile,
                &format!(r#"{{"preferences": ["pref{}"], "facts": []}}"#, i),
                "2026-11-16",
            );
        }
        assert!(profile.summaries.len() <= 30, "got {}", profile.summaries.len());
        assert_eq!(profile.preferences.len(), 40);
    }

    #[test]
    fn system_prompt_includes_memory() {
        let profile = UserProfile {
            preferences: vec!["喜欢简短回答".to_string()],
            facts: vec!["用户是初中生".to_string()],
            summaries: vec![],
        };
        let zh = profile.to_system_prompt();
        assert!(zh.contains("喜欢简短回答"));
        assert!(zh.contains("用户是初中生"));

        let en = profile.to_system_prompt_en();
        assert!(en.contains("long-term memory"));

        // Empty profile must not inject a prompt at all
        assert!(UserProfile::default().to_system_prompt().is_empty());
    }
}
