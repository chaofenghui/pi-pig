//! Child profiles for multi-child households.
//!
//! Each child gets a profile (name + grade) and an isolated data directory:
//! memory.json / book.json / mistakes.json / progress.json live under
//! `<knowledge>/profiles/<id>/`. Switching profiles reloads all per-child
//! state, so siblings never share mistakes, XP, or memories.
//!
//! Identity is explicit, not biometric: the child says "我是小明" (or the
//! guardian picks in settings). Speaker-ID would need a voiceprint model
//! the current GenieX stack doesn't ship — commercial TODO.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// stable directory-safe id (pinyin-less: "child-<n>")
    pub id: String,
    pub name: String,
    /// 三年级…六年级 / 初中 / 高中
    pub grade: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProfileBook {
    pub profiles: Vec<Profile>,
    /// id of the active profile ("" = none yet)
    pub active: String,
    next_id: u32,
}

impl ProfileBook {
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

    /// Add a child; returns the new profile. Duplicate names are rejected
    /// (returns None) — names are the switching handle, must be unique.
    pub fn add(&mut self, name: &str, grade: &str) -> Option<Profile> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 12 {
            return None;
        }
        if self.profiles.iter().any(|p| p.name == name) {
            return None;
        }
        self.next_id += 1;
        let p = Profile {
            id: format!("child-{}", self.next_id),
            name: name.into(),
            grade: grade.into(),
        };
        self.profiles.push(p.clone());
        if self.active.is_empty() {
            self.active = p.id.clone();
        }
        Some(p)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        if self.active == id {
            self.active = self.profiles.first().map(|p| p.id.clone()).unwrap_or_default();
        }
        self.profiles.len() < before
    }

    pub fn active(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == self.active)
    }

    /// Switch by name (the child's spoken handle). Returns the profile.
    pub fn switch_by_name(&mut self, name: &str) -> Option<Profile> {
        let name = name.trim();
        let p = self.profiles.iter().find(|p| p.name == name)?.clone();
        self.active = p.id.clone();
        Some(p)
    }

    pub fn switch_by_id(&mut self, id: &str) -> Option<Profile> {
        let p = self.profiles.iter().find(|p| p.id == id)?.clone();
        self.active = p.id.clone();
        Some(p)
    }

    /// Data directory for a profile under the knowledge root.
    pub fn dir_for(root: &str, id: &str) -> String {
        format!("{}/profiles/{}", root.trim_end_matches('/'), id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_switch_isolate() {
        let mut b = ProfileBook::default();
        let a = b.add("小明", "三年级").unwrap();
        let c = b.add("小红", "初中").unwrap();
        assert_eq!(b.active(), Some(&a)); // first added is active
        assert_ne!(a.id, c.id);
        let switched = b.switch_by_name("小红").unwrap();
        assert_eq!(switched.id, c.id);
        assert_eq!(b.active().unwrap().grade, "初中");
        assert!(b.switch_by_name("不存在").is_none());
    }

    #[test]
    fn duplicate_names_rejected() {
        let mut b = ProfileBook::default();
        b.add("小明", "三年级");
        assert!(b.add("小明", "高中").is_none());
        assert_eq!(b.profiles.len(), 1);
    }

    #[test]
    fn remove_falls_back_active() {
        let mut b = ProfileBook::default();
        let a = b.add("小明", "三年级").unwrap();
        let c = b.add("小红", "初中").unwrap();
        b.switch_by_id(&c.id);
        assert!(b.remove(&c.id));
        assert_eq!(b.active().unwrap().id, a.id);
        assert!(b.remove(&a.id));
        assert!(b.active().is_none());
    }

    #[test]
    fn dirs_are_isolated() {
        let d1 = ProfileBook::dir_for("/data/knowledge", "child-1");
        let d2 = ProfileBook::dir_for("/data/knowledge/", "child-2");
        assert_eq!(d1, "/data/knowledge/profiles/child-1");
        assert_eq!(d2, "/data/knowledge/profiles/child-2");
        assert_ne!(d1, d2);
    }

    #[test]
    fn roundtrip_bom_safe() {
        let dir = std::env::temp_dir().join(format!("pipig_prof_{}", std::process::id()));
        let path = dir.join("profiles.json");
        let mut b = ProfileBook::default();
        b.add("小明", "三年级");
        b.add("小红", "初中");
        b.switch_by_name("小红");
        b.save(path.to_str().unwrap());
        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("\u{FEFF}{}", raw)).unwrap();
        let loaded = ProfileBook::load(path.to_str().unwrap());
        assert_eq!(loaded.profiles.len(), 2);
        assert_eq!(loaded.active().unwrap().name, "小红");
        std::fs::remove_dir_all(&dir).ok();
    }
}