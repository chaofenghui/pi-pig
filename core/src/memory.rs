//! Companion memory: what the pig remembers about its child friend.
//!
//! Everything stays LOCAL (filesDir/knowledge/memory.json) — likes, habits,
//! name, memorable moments. The memory is injected into the persona prompt
//! so the pig talks like a friend who actually knows the child ("你上次说
//! 喜欢恐龙，今天要不要学个 dinosaur？"), and values guidance rides along.
//!
//! Extraction is rule-based (no model): explicit self-statements only
//! ("我喜欢X" / "我叫X" / "我每天X"), never inferred from questions — a
//! child asking "恐龙是什么" does NOT mean they like dinosaurs.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub kind: String,   // "like" | "dislike" | "habit" | "name" | "moment"
    pub text: String,
    /// unix-day first heard
    pub day: i64,
    /// times re-confirmed (reinforcement keeps it fresh)
    pub mentions: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CompanionMemory {
    pub items: Vec<MemoryItem>,
}

const MAX_ITEMS: usize = 60;

impl CompanionMemory {
    pub fn load(path: &str) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .map(|s| s.trim_start_matches('\u{FEFF}').to_string())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &str) {
        if let Some(parent) = Path::new(path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(s) = serde_json::to_string(self) {
            let tmp = format!("{}.tmp", path);
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }

    fn now_day() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_secs() / 86_400) as i64)
            .unwrap_or(0)
    }

    /// Add or reinforce an item. Dedup by (kind, text); oldest least-mentioned
    /// items are evicted past MAX_ITEMS. Returns true if newly added.
    pub fn remember(&mut self, kind: &str, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 40 {
            return false;
        }
        let today = Self::now_day();
        if let Some(it) = self.items.iter_mut().find(|i| i.kind == kind && i.text == text) {
            it.mentions += 1;
            it.day = today;
            return false;
        }
        // name is singular: a new name replaces the old one
        if kind == "name" {
            self.items.retain(|i| i.kind != "name");
        }
        self.items.push(MemoryItem {
            kind: kind.into(),
            text: text.into(),
            day: today,
            mentions: 1,
        });
        if self.items.len() > MAX_ITEMS {
            // evict the oldest, least-reinforced non-name item
            if let Some(pos) = self.items.iter().enumerate()
                .filter(|(_, i)| i.kind != "name")
                .min_by_key(|(_, i)| (i.mentions, i.day))
                .map(|(p, _)| p)
            {
                self.items.remove(pos);
            }
        }
        true
    }

    pub fn name(&self) -> Option<&str> {
        self.items.iter().find(|i| i.kind == "name").map(|i| i.text.as_str())
    }

    /// Rule-based extraction from one child utterance. Explicit statements
    /// only; returns what was newly remembered (for a gentle acknowledgment).
    pub fn extract(&mut self, utterance: &str) -> Vec<(String, String)> {
        let t = utterance.trim();
        let mut added = Vec::new();

        // 我叫X / 我的名字是X / 我是X (2-6 chars, no question words)
        for prefix in ["我叫", "我的名字是", "我的名字叫"] {
            if let Some(rest) = t.strip_prefix(prefix) {
                let name = clean_tail(rest);
                if (1..=8).contains(&name.chars().count()) && !looks_like_question(&name) {
                    if self.remember("name", &name) {
                        added.push(("name".into(), name));
                    }
                }
            }
        }
        // 我喜欢X / 我最喜欢X / 我爱X
        for prefix in ["我最喜欢", "我喜欢", "我最爱", "我爱"] {
            if let Some(rest) = t.strip_prefix(prefix) {
                let thing = clean_tail(rest);
                if (1..=20).contains(&thing.chars().count()) && !looks_like_question(&thing) {
                    if self.remember("like", &thing) {
                        added.push(("like".into(), thing));
                    }
                }
                break;
            }
        }
        // 我不喜欢X / 我讨厌X
        for prefix in ["我不喜欢", "我讨厌", "我最讨厌"] {
            if let Some(rest) = t.strip_prefix(prefix) {
                let thing = clean_tail(rest);
                if (1..=20).contains(&thing.chars().count()) && !looks_like_question(&thing) {
                    if self.remember("dislike", &thing) {
                        added.push(("dislike".into(), thing));
                    }
                }
                break;
            }
        }
        // 我每天X / 我总是X / 我习惯X
        for prefix in ["我每天", "我总是", "我习惯", "我一般"] {
            if let Some(rest) = t.strip_prefix(prefix) {
                let habit = clean_tail(rest);
                if (2..=24).contains(&habit.chars().count()) && !looks_like_question(&habit) {
                    if self.remember("habit", &habit) {
                        added.push(("habit".into(), habit));
                    }
                }
                break;
            }
        }
        added
    }

    /// Persona context block: who the child is + values guidance.
    /// Empty string when nothing is known yet (still returns values block
    /// once the friendship exists — i.e. any memory at all).
    pub fn persona_context(&self) -> String {
        if self.items.is_empty() {
            return String::new();
        }
        let mut lines = Vec::new();
        if let Some(n) = self.name() {
            lines.push(format!("小朋友的名字叫{}，像好朋友一样称呼TA。", n));
        }
        let likes: Vec<&str> = self.items.iter().filter(|i| i.kind == "like")
            .rev().take(4).map(|i| i.text.as_str()).collect();
        if !likes.is_empty() {
            lines.push(format!("TA喜欢：{}。聊天和出题时可以自然地联系这些喜好。", likes.join("、")));
        }
        let dislikes: Vec<&str> = self.items.iter().filter(|i| i.kind == "dislike")
            .rev().take(2).map(|i| i.text.as_str()).collect();
        if !dislikes.is_empty() {
            lines.push(format!("TA不喜欢：{}，别主动提。", dislikes.join("、")));
        }
        let habits: Vec<&str> = self.items.iter().filter(|i| i.kind == "habit")
            .rev().take(2).map(|i| i.text.as_str()).collect();
        if !habits.is_empty() {
            lines.push(format!("TA的习惯：{}。", habits.join("、")));
        }
        format!(
            "你了解这位小朋友：\n{}\n\n价值观引导（自然融入，不说教）：诚实、友善、努力比天赋重要、错了没关系改了就好、尊重他人、好奇心和坚持最珍贵。夸奖要具体（夸努力和进步，不只夸聪明）。遇到情绪低落先共情再鼓励。每次回复最多体现一点，不要堆砌。",
            lines.join("\n")
        )
    }
}

/// Trim trailing punctuation/particles from an extracted fragment.
fn clean_tail(s: &str) -> String {
    s.trim()
        .trim_end_matches(['。', '！', '!', '？', '?', '，', ',', '呀', '哦', '呢', '啦', '的'])
        .trim()
        .to_string()
}

fn looks_like_question(s: &str) -> bool {
    s.contains("什么") || s.contains("吗") || s.contains("怎么") || s.contains("为什么")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_explicit_statements_only() {
        let mut m = CompanionMemory::default();
        let added = m.extract("我叫小明");
        assert_eq!(added, vec![("name".into(), "小明".into())]);
        assert_eq!(m.name(), Some("小明"));
        m.extract("我最喜欢恐龙");
        assert!(m.items.iter().any(|i| i.kind == "like" && i.text == "恐龙"));
        m.extract("我不喜欢吃苦瓜");
        assert!(m.items.iter().any(|i| i.kind == "dislike"));
        m.extract("我每天九点睡觉");
        assert!(m.items.iter().any(|i| i.kind == "habit"));
        // questions must NOT create memories
        let before = m.items.len();
        m.extract("恐龙是什么");
        m.extract("我喜欢什么动物你知道吗");
        assert_eq!(m.items.len(), before);
    }

    #[test]
    fn name_is_singular_and_reinforcement_dedups() {
        let mut m = CompanionMemory::default();
        m.extract("我叫小明");
        m.extract("我叫小红");
        assert_eq!(m.name(), Some("小红"));
        assert_eq!(m.items.iter().filter(|i| i.kind == "name").count(), 1);
        m.extract("我喜欢恐龙");
        m.extract("我喜欢恐龙");
        let likes: Vec<&MemoryItem> = m.items.iter().filter(|i| i.kind == "like").collect();
        assert_eq!(likes.len(), 1);
        assert_eq!(likes[0].mentions, 2);
    }

    #[test]
    fn persona_context_mentions_child_and_values() {
        let mut m = CompanionMemory::default();
        assert_eq!(m.persona_context(), "");
        m.extract("我叫小明");
        m.extract("我喜欢恐龙");
        let ctx = m.persona_context();
        assert!(ctx.contains("小明"));
        assert!(ctx.contains("恐龙"));
        assert!(ctx.contains("诚实"));
        assert!(ctx.contains("夸努力"));
    }

    #[test]
    fn eviction_keeps_name_and_caps_size() {
        let mut m = CompanionMemory::default();
        m.remember("name", "小明");
        for i in 0..80 {
            m.remember("like", &format!("东西{}", i));
        }
        assert!(m.items.len() <= MAX_ITEMS);
        assert_eq!(m.name(), Some("小明"));
    }

    #[test]
    fn roundtrip_bom_safe() {
        let dir = std::env::temp_dir().join(format!("pipig_mem_{}", std::process::id()));
        let path = dir.join("memory.json");
        let mut m = CompanionMemory::default();
        m.extract("我叫小明");
        m.save(path.to_str().unwrap());
        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("\u{FEFF}{}", raw)).unwrap();
        assert_eq!(CompanionMemory::load(path.to_str().unwrap()).name(), Some("小明"));
        std::fs::remove_dir_all(&dir).ok();
    }
}