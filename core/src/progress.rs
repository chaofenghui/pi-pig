use serde::{Deserialize, Serialize};
use std::path::Path;

/// Learning progress: XP, levels, daily streak — the Android counterpart of
/// the desktop evolution system, dependency-free (no chrono/dirs) so it runs
/// in the shared core. Day math uses unix days like the word book.
///
/// XP values mirror the desktop Activity table so the two pets feel alike.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LearnActivity {
    VoiceTurn,     // 8
    QuizCorrect,   // 15
    QuizWrong,     // 3 — attempting is still worth something
    ExerciseRight, // 15
    ExerciseWrong, // 3
    PhotoGraded,   // 10 per photo session
    StoryListened, // 5
}

impl LearnActivity {
    pub fn xp(self) -> u64 {
        match self {
            Self::VoiceTurn => 8,
            Self::QuizCorrect | Self::ExerciseRight => 15,
            Self::QuizWrong | Self::ExerciseWrong => 3,
            Self::PhotoGraded => 10,
            Self::StoryListened => 5,
        }
    }
}

/// Cumulative XP to reach a level — same curve as the desktop pet:
/// fast early levels, real achievements later.
pub fn xp_for_level(level: u32) -> u64 {
    if level <= 1 {
        return 0;
    }
    let mut total = 0.0f64;
    for l in 2..=level {
        total += 40.0 + 25.0 * ((l - 1) as f64).powf(1.35);
    }
    total as u64
}

pub fn level_for_xp(xp: u64) -> u32 {
    let mut level = 1u32;
    while level < 99 && xp >= xp_for_level(level + 1) {
        level += 1;
    }
    level
}

/// Growth titles shown in the progress card (subset of the desktop stages).
pub fn title_for_level(level: u32) -> &'static str {
    match level {
        1..=2 => "小猪宝宝",
        3..=5 => "好奇小猪",
        6..=9 => "聪明小猪",
        10..=14 => "学霸小猪",
        15..=19 => "知识达人",
        20..=29 => "小小学者",
        _ => "传奇学霸猪",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    pub xp: u64,
    pub level: u32,
    /// unix-day of the last active day (0 = never)
    pub last_day: i64,
    /// consecutive active days ending at last_day
    pub streak: u32,
    /// best streak ever
    pub best_streak: u32,
    pub days_active: u64,
    pub quizzes_correct: u64,
    pub quizzes_total: u64,
    pub exercises_right: u64,
    pub exercises_total: u64,
    pub photos_graded: u64,
    pub stories: u64,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            xp: 0, level: 1, last_day: 0, streak: 0, best_streak: 0,
            days_active: 0, quizzes_correct: 0, quizzes_total: 0,
            exercises_right: 0, exercises_total: 0, photos_graded: 0, stories: 0,
        }
    }
}

/// Outcome of one recorded activity, for the UI to celebrate.
#[derive(Debug, Clone, Default)]
pub struct Award {
    pub xp_gained: u64,
    pub new_level: Option<u32>,
    /// first activity of a new calendar day
    pub daily_first: bool,
    /// streak just extended (value = current streak)
    pub streak: u32,
}

impl Progress {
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

    /// Record an activity (pure in-memory; caller persists). Returns the award.
    pub fn apply(&mut self, act: LearnActivity) -> Award {
        self.apply_on_day(act, Self::now_day())
    }

    /// Day-injectable core for tests.
    pub fn apply_on_day(&mut self, act: LearnActivity, today: i64) -> Award {
        let mut award = Award::default();
        // streak / daily-first
        if today != self.last_day {
            award.daily_first = true;
            self.days_active += 1;
            self.streak = if today == self.last_day + 1 { self.streak + 1 } else { 1 };
            self.best_streak = self.best_streak.max(self.streak);
            self.last_day = today;
            award.xp_gained += 20; // daily-first bonus, same as desktop
        }
        award.streak = self.streak;

        match act {
            LearnActivity::QuizCorrect => { self.quizzes_correct += 1; self.quizzes_total += 1; }
            LearnActivity::QuizWrong => { self.quizzes_total += 1; }
            LearnActivity::ExerciseRight => { self.exercises_right += 1; self.exercises_total += 1; }
            LearnActivity::ExerciseWrong => { self.exercises_total += 1; }
            LearnActivity::PhotoGraded => { self.photos_graded += 1; }
            LearnActivity::StoryListened => { self.stories += 1; }
            LearnActivity::VoiceTurn => {}
        }

        let before = self.level;
        award.xp_gained += act.xp();
        self.xp += award.xp_gained;
        self.level = level_for_xp(self.xp);
        if self.level > before {
            award.new_level = Some(self.level);
        }
        award
    }

    /// XP still needed for the next level.
    pub fn xp_to_next(&self) -> u64 {
        xp_for_level(self.level + 1).saturating_sub(self.xp)
    }

    /// Child-facing progress card (spoken + bubble).
    pub fn card(&self) -> String {
        let acc = if self.quizzes_total + self.exercises_total > 0 {
            let right = self.quizzes_correct + self.exercises_right;
            let total = self.quizzes_total + self.exercises_total;
            format!("，答对{}题（共{}题）", right, total)
        } else {
            String::new()
        };
        format!(
            "🌟 Lv.{} {}！经验{}，距下一级还差{}。已连续学习{}天（最高{}天）{}。继续加油哦！",
            self.level, title_for_level(self.level), self.xp, self.xp_to_next(),
            self.streak, self.best_streak, acc
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_curve_inverts() {
        for lv in [1u32, 2, 3, 5, 10, 20, 30] {
            assert_eq!(level_for_xp(xp_for_level(lv)), lv);
            if lv > 1 {
                assert_eq!(level_for_xp(xp_for_level(lv) - 1), lv - 1);
            }
        }
    }

    #[test]
    fn streak_extends_and_resets() {
        let mut p = Progress::default();
        let a1 = p.apply_on_day(LearnActivity::VoiceTurn, 100);
        assert!(a1.daily_first);
        assert_eq!(p.streak, 1);
        let a2 = p.apply_on_day(LearnActivity::QuizCorrect, 101);
        assert!(a2.daily_first);
        assert_eq!(p.streak, 2);
        // same day: no daily bonus, streak unchanged
        let a3 = p.apply_on_day(LearnActivity::QuizWrong, 101);
        assert!(!a3.daily_first);
        assert_eq!(p.streak, 2);
        // gap: streak resets, best kept
        p.apply_on_day(LearnActivity::VoiceTurn, 105);
        assert_eq!(p.streak, 1);
        assert_eq!(p.best_streak, 2);
    }

    #[test]
    fn xp_and_levelup() {
        let mut p = Progress::default();
        // daily-first 20 + quiz 15 = 35; level 2 needs 65
        let a = p.apply_on_day(LearnActivity::QuizCorrect, 1);
        assert_eq!(a.xp_gained, 35);
        assert!(a.new_level.is_none());
        let a2 = p.apply_on_day(LearnActivity::QuizCorrect, 1);
        assert_eq!(a2.xp_gained, 15);
        assert_eq!(p.xp, 50);
        let a3 = p.apply_on_day(LearnActivity::QuizCorrect, 1);
        assert_eq!(a3.new_level, Some(2));
    }

    #[test]
    fn roundtrip_and_bom() {
        let dir = std::env::temp_dir().join(format!("pipig_prog_{}", std::process::id()));
        let path = dir.join("progress.json");
        let mut p = Progress::default();
        p.apply_on_day(LearnActivity::PhotoGraded, 7);
        p.save(path.to_str().unwrap());
        let loaded = Progress::load(path.to_str().unwrap());
        assert_eq!(loaded.photos_graded, 1);
        // BOM-prefixed file must not wipe progress
        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("\u{FEFF}{}", raw)).unwrap();
        assert_eq!(Progress::load(path.to_str().unwrap()).photos_graded, 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn card_mentions_streak_and_level() {
        let mut p = Progress::default();
        p.apply_on_day(LearnActivity::QuizCorrect, 1);
        let card = p.card();
        assert!(card.contains("Lv.1"));
        assert!(card.contains("连续学习1天"));
    }
}