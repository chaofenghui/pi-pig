use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// What the pig just did, and how much it is worth.
///
/// Voice is the only conversation input now; ChatMessage remains for saved
/// stats compatibility and tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Activity {
    #[allow(dead_code)]
    ChatMessage,
    VoiceTurn,
    QuizCorrect,
    QuizWrong,
    VocabDrill,
    GithubLearned,
    DailyFirst,
}

impl Activity {
    pub fn xp(self) -> u64 {
        match self {
            Activity::ChatMessage => 5,
            Activity::VoiceTurn => 8,
            Activity::QuizCorrect => 15,
            Activity::QuizWrong => 3,
            Activity::VocabDrill => 3,
            Activity::GithubLearned => 25,
            Activity::DailyFirst => 20,
        }
    }
}

/// Where an accessory is worn. Items in an `Exclusive` slot replace each other —
/// only the highest-level one is drawn — so the pig never ends up wearing three
/// hats at once. `Additive` items all stack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slot {
    Additive,
    Headwear,
}

/// A cosmetic upgrade unlocked at a level.
///
/// `id` is what the painter matches on; `name_*` is shown to the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Accessory {
    pub id: &'static str,
    pub level: u32,
    pub slot: Slot,
    pub name_zh: &'static str,
    pub name_en: &'static str,
}

/// Ordered by unlock level.
pub const ACCESSORIES: &[Accessory] = &[
    Accessory { id: "bow", level: 3, slot: Slot::Additive, name_zh: "蝴蝶结", name_en: "Ribbon Bow" },
    Accessory { id: "glasses", level: 6, slot: Slot::Additive, name_zh: "圆框眼镜", name_en: "Round Glasses" },
    Accessory { id: "grad_cap", level: 10, slot: Slot::Headwear, name_zh: "学士帽", name_en: "Graduation Cap" },
    Accessory { id: "scarf", level: 15, slot: Slot::Additive, name_zh: "小围巾", name_en: "Scarf" },
    Accessory { id: "wizard", level: 20, slot: Slot::Headwear, name_zh: "魔法帽", name_en: "Wizard Hat" },
    Accessory { id: "crown", level: 30, slot: Slot::Headwear, name_zh: "皇冠", name_en: "Crown" },
];

/// Levels at which the pig gains a visible aura, and its intensity name.
pub const AURA_STAGES: &[(u32, &str)] = &[
    (10, "soft"),
    (20, "bright"),
    (30, "radiant"),
];

/// Growth stages: the persona deepens as the pig levels up, which is how
/// "getting smarter" becomes visible in conversation and not just in a number.
pub const STAGES: &[(u32, &str, &str, &str)] = &[
    // (min_level, zh title, en title, persona instruction)
    (
        1,
        "小猪宝宝",
        "Piglet",
        "你现在是刚出生的小猪宝宝，说话天真好奇，喜欢问问题，知识还不多。",
    ),
    (
        3,
        "好奇学徒",
        "Curious Apprentice",
        "你是好奇的学徒小猪，开始有自己的想法，会用简单的例子解释事情。",
    ),
    (
        6,
        "勤学生",
        "Diligent Student",
        "你是勤奋的学生小猪，知识丰富，解释清晰有条理，偶尔会主动补充相关知识。",
    ),
    (
        10,
        "小学霸",
        "Top Student",
        "你是小学霸小猪，能深入浅出地讲解复杂概念，善于引导小主人自己思考。",
    ),
    (
        15,
        "知识达人",
        "Knowledge Expert",
        "你是知识达人小猪，见解独到，能联系多个学科融会贯通，回答有深度。",
    ),
    (
        20,
        "智慧导师",
        "Wise Mentor",
        "你是智慧导师小猪，不仅传授知识，更懂得启发思考、鼓励探索，语气温和而睿智。",
    ),
    (
        30,
        "传奇智者",
        "Legendary Sage",
        "你是传奇智者小猪，学识渊博且幽默风趣，回答兼具深度与温度，是小主人最信赖的伙伴。",
    ),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evolution {
    pub xp: u64,
    pub level: u32,
    /// Total of each activity type, so stats can be shown and the persona can
    /// reference real history ("we've done 40 quizzes together").
    pub stats: Stats,
    /// Date (YYYY-MM-DD) of the last conversation, for the daily-first bonus
    pub last_active_date: String,
    /// Accessories the user has chosen to hide, even though unlocked
    pub hidden_accessories: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Stats {
    pub chat_messages: u64,
    pub voice_turns: u64,
    pub quizzes_correct: u64,
    pub quizzes_total: u64,
    pub vocab_drills: u64,
    pub github_learned: u64,
    pub days_active: u64,
}

impl Default for Evolution {
    fn default() -> Self {
        Self {
            xp: 0,
            level: 1,
            stats: Stats::default(),
            last_active_date: String::new(),
            hidden_accessories: Vec::new(),
        }
    }
}

/// XP required to *reach* a given level (cumulative).
///
/// Grows super-linearly so early levels feel fast and rewarding while later
/// ones are a real achievement. Level 1 costs 0.
pub fn xp_for_level(level: u32) -> u64 {
    if level <= 1 {
        return 0;
    }
    // sum over l in 2..=level of (40 + 25*(l-1)^1.35)
    let mut total = 0.0f64;
    for l in 2..=level {
        total += 40.0 + 25.0 * ((l - 1) as f64).powf(1.35);
    }
    total as u64
}

/// Highest level whose cumulative XP requirement `xp` satisfies.
pub fn level_for_xp(xp: u64) -> u32 {
    let mut level = 1u32;
    while level < 99 && xp >= xp_for_level(level + 1) {
        level += 1;
    }
    level
}

impl Evolution {
    fn path() -> PathBuf {
        let mut p = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        p.push("pi-agent");
        fs::create_dir_all(&p).ok();
        p.push("evolution.json");
        p
    }

    pub fn load() -> Self {
        let raw = match fs::read_to_string(Self::path()) {
            Ok(s) => s,
            Err(_) => return Self::default(),
        };
        // Editors and PowerShell's `Set-Content -Encoding UTF8` prepend a UTF-8
        // BOM, which serde_json rejects. Strip it, otherwise a hand-edited file
        // would silently wipe the user's entire progress back to level 1.
        let trimmed = raw.trim_start_matches('\u{FEFF}');
        serde_json::from_str(trimmed).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(Self::path(), json);
        }
    }

    /// Record an activity and persist. Returns `Some(new_level)` on level-up.
    pub fn record(&mut self, activity: Activity) -> Option<u32> {
        let leveled = self.apply(activity);
        self.save();
        leveled
    }

    /// Pure in-memory version of `record` — no disk I/O, so unit tests cannot
    /// clobber the user's real evolution.json.
    pub fn apply(&mut self, activity: Activity) -> Option<u32> {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        // Daily-first bonus: fires whenever the calendar day rolls over, so
        // exactly once per day (including the very first day).
        let daily_bonus = self.last_active_date != today;
        if daily_bonus {
            self.last_active_date = today;
            self.stats.days_active += 1;
        }

        match activity {
            Activity::ChatMessage => self.stats.chat_messages += 1,
            Activity::VoiceTurn => self.stats.voice_turns += 1,
            Activity::QuizCorrect => {
                self.stats.quizzes_correct += 1;
                self.stats.quizzes_total += 1;
            }
            Activity::QuizWrong => self.stats.quizzes_total += 1,
            Activity::VocabDrill => self.stats.vocab_drills += 1,
            Activity::GithubLearned => self.stats.github_learned += 1,
            Activity::DailyFirst => {}
        }

        let before = self.level;
        self.xp += activity.xp();
        if daily_bonus {
            self.xp += Activity::DailyFirst.xp();
        }
        self.level = level_for_xp(self.xp);

        if self.level > before {
            Some(self.level)
        } else {
            None
        }
    }

    /// Progress within the current level as 0.0..=1.0, for a progress bar.
    pub fn level_progress(&self) -> f64 {
        let cur = xp_for_level(self.level);
        let next = xp_for_level(self.level + 1);
        if next <= cur {
            return 1.0;
        }
        let span = (next - cur) as f64;
        let done = self.xp.saturating_sub(cur) as f64;
        (done / span).clamp(0.0, 1.0)
    }

    pub fn xp_to_next(&self) -> u64 {
        xp_for_level(self.level + 1).saturating_sub(self.xp)
    }

    /// The stage the pig is currently in.
    pub fn stage(&self) -> (u32, &'static str, &'static str, &'static str) {
        let mut current = STAGES[0];
        for s in STAGES {
            if self.level >= s.0 {
                current = *s;
            }
        }
        current
    }

    pub fn title_zh(&self) -> &'static str {
        self.stage().1
    }

    pub fn title_en(&self) -> &'static str {
        self.stage().2
    }

    /// Persona instruction for the current stage, injected into the system prompt.
    #[cfg(test)]
    pub fn persona(&self) -> &'static str {
        self.stage().3
    }

    /// Accessories unlocked and not hidden, resolved through slot exclusivity:
    /// for each `Headwear` group only the highest-level unlocked item survives.
    ///
    /// Returned in ACCESSORIES order so the painter draws them in a stable,
    /// sensible layering (scarf under headwear, etc.).
    pub fn worn_accessories(&self) -> Vec<&'static str> {
        let visible = |a: &Accessory| {
            self.level >= a.level && !self.hidden_accessories.iter().any(|h| h == a.id)
        };

        // Highest-level visible headwear wins; ties impossible (levels unique).
        let headwear_winner = ACCESSORIES
            .iter()
            .filter(|a| a.slot == Slot::Headwear)
            .filter(|a| visible(a))
            .max_by_key(|a| a.level)
            .map(|a| a.id);

        ACCESSORIES
            .iter()
            .filter(|a| visible(a))
            .filter(|a| match a.slot {
                Slot::Additive => true,
                Slot::Headwear => Some(a.id) == headwear_winner,
            })
            .map(|a| a.id)
            .collect()
    }

    /// True if `id` is currently visible on the pig (unlocked and not hidden).
    /// Used by tests; the painter iterates `worn_accessories` directly.
    #[cfg(test)]
    pub fn is_wearing(&self, id: &str) -> bool {
        self.worn_accessories().iter().any(|w| *w == id)
    }

    /// Aura intensity for the current level, or None below the first threshold.
    pub fn aura(&self) -> Option<&'static str> {
        let mut current = None;
        for (lvl, name) in AURA_STAGES {
            if self.level >= *lvl {
                current = Some(*name);
            }
        }
        current
    }

    /// Toggle an unlocked accessory on/off. Returns its new visibility, or
    /// `None` if it is not unlocked yet. Pure — caller persists.
    pub fn toggle_accessory(&mut self, id: &str) -> Option<bool> {
        let unlocked = ACCESSORIES
            .iter()
            .find(|a| a.id == id)
            .map(|a| self.level >= a.level)
            .unwrap_or(false);
        if !unlocked {
            return None;
        }
        if let Some(pos) = self.hidden_accessories.iter().position(|h| h == id) {
            self.hidden_accessories.remove(pos);
            Some(true)
        } else {
            self.hidden_accessories.push(id.to_string());
            Some(false)
        }
    }

    /// Next accessory still to unlock, for a "keep going" hint.
    pub fn next_accessory(&self) -> Option<&'static Accessory> {
        ACCESSORIES.iter().find(|a| self.level < a.level)
    }

    /// Extra system-prompt text reflecting growth + real history.
    pub fn persona_prompt(&self, english: bool) -> String {
        let (_, title_zh, title_en, persona) = self.stage();
        let s = &self.stats;

        if english {
            let mut out = format!(
                "\n\n【Your growth】You are now a Level {} \"{}\". {}\n\
                 You have grown through real interaction with your little master: \
                 {} voice conversations, {} chat messages, {} quizzes ({} correct), \
                 {} vocabulary drills, {} topics learned from GitHub, over {} active days.\n\
                 Let this history inform your answers — reference shared experience \
                 naturally when relevant, and behave with the maturity of your level.",
                self.level, title_en, persona, s.voice_turns, s.chat_messages,
                s.quizzes_total, s.quizzes_correct, s.vocab_drills,
                s.github_learned, s.days_active
            );
            if let Some(next) = self.next_accessory() {
                out.push_str(&format!(
                    "\nNext unlock: {} at level {} (you are {}).",
                    next.name_en, next.level, self.level
                ));
            }
            out
        } else {
            let mut out = format!(
                "\n\n【你的成长】你现在是 Lv.{} 的「{}」。{}\n\
                 你和小主人一起积累了真实的回忆：语音对话 {} 次、文字聊天 {} 条、\
                 测验 {} 道（答对 {} 道）、单词练习 {} 次、从 GitHub 学会 {} 份资料、\
                 共同度过 {} 天。\n\
                 回答时要体现出你这个等级的成熟度，合适的时候自然地提起你们的共同经历。",
                self.level, title_zh, persona, s.voice_turns, s.chat_messages,
                s.quizzes_total, s.quizzes_correct, s.vocab_drills,
                s.github_learned, s.days_active
            );
            if let Some(next) = self.next_accessory() {
                out.push_str(&format!(
                    "\n下一个解锁：Lv.{} 的「{}」（你现在 Lv.{}）。",
                    next.level, next.name_zh, self.level
                ));
            }
            out
        }
    }

    /// Human-readable status card for the /level command.
    pub fn status_card(&self, english: bool) -> String {
        let (_, title_zh, title_en, _) = self.stage();
        let pct = (self.level_progress() * 100.0) as u32;
        let s = &self.stats;

        // 10-block progress bar
        let filled = ((self.level_progress() * 10.0).round() as usize).min(10);
        let bar: String = "█".repeat(filled) + &"░".repeat(10 - filled);

        let worn = self.worn_accessories();
        let worn_names: Vec<String> = ACCESSORIES
            .iter()
            .filter(|a| worn.contains(&a.id))
            .map(|a| {
                if english {
                    a.name_en.to_string()
                } else {
                    a.name_zh.to_string()
                }
            })
            .collect();

        let accuracy = if s.quizzes_total > 0 {
            (s.quizzes_correct as f64 / s.quizzes_total as f64 * 100.0).round() as u32
        } else {
            0
        };

        if english {
            let mut out = format!(
                "🐷 Pi Pig — Lv.{} {}\n{} {}%  ({} XP to Lv.{})\n\n\
                 📊 Stats\n  💬 Voice turns: {}\n  ✏️ Chat messages: {}\n  \
                 🧠 Quizzes: {}/{} correct ({}%)\n  📖 Vocab drills: {}\n  \
                 🌐 GitHub topics: {}\n  📅 Active days: {}\n  ✨ Total XP: {}",
                self.level, title_en, bar, pct, self.xp_to_next(), self.level + 1,
                s.voice_turns, s.chat_messages, s.quizzes_correct, s.quizzes_total,
                accuracy, s.vocab_drills, s.github_learned, s.days_active, self.xp
            );
            out.push_str(&format!(
                "\n\n👒 Wearing: {}",
                if worn_names.is_empty() {
                    "nothing yet".to_string()
                } else {
                    worn_names.join(", ")
                }
            ));
            if let Some(aura) = self.aura() {
                out.push_str(&format!("\n✨ Aura: {}", aura));
            }
            if let Some(next) = self.next_accessory() {
                out.push_str(&format!(
                    "\n🔒 Next unlock: {} at Lv.{}",
                    next.name_en, next.level
                ));
            }
            out
        } else {
            let mut out = format!(
                "🐷 Pi Pig — Lv.{} {}\n{} {}%  （再 {} XP 升到 Lv.{}）\n\n\
                 📊 成长数据\n  💬 语音对话：{} 次\n  ✏️ 文字聊天：{} 条\n  \
                 🧠 测验：{}/{} 答对（{}%）\n  📖 单词练习：{} 次\n  \
                 🌐 GitHub 资料：{} 份\n  📅 活跃天数：{} 天\n  ✨ 总经验：{}",
                self.level, title_zh, bar, pct, self.xp_to_next(), self.level + 1,
                s.voice_turns, s.chat_messages, s.quizzes_correct, s.quizzes_total,
                accuracy, s.vocab_drills, s.github_learned, s.days_active, self.xp
            );
            out.push_str(&format!(
                "\n\n👒 当前装扮：{}",
                if worn_names.is_empty() {
                    "还没有".to_string()
                } else {
                    worn_names.join("、")
                }
            ));
            if let Some(aura) = self.aura() {
                out.push_str(&format!("\n✨ 光环：{}", aura));
            }
            if let Some(next) = self.next_accessory() {
                out.push_str(&format!(
                    "\n🔒 下一个解锁：Lv.{} 「{}」",
                    next.level, next.name_zh
                ));
            }
            out
        }
    }

    /// Level-up celebration text.
    pub fn level_up_message(&self, english: bool) -> String {
        let (_, title_zh, title_en, _) = self.stage();
        let unlocked: Vec<&str> = ACCESSORIES
            .iter()
            .filter(|a| a.level == self.level)
            .map(|a| {
                if english {
                    a.name_en
                } else {
                    a.name_zh
                }
            })
            .collect();

        if english {
            let mut m = format!(
                "🎉 LEVEL UP! I'm now Lv.{} — {}!\nThank you for teaching me. ✨",
                self.level, title_en
            );
            if !unlocked.is_empty() {
                m.push_str(&format!("\n🎁 Unlocked: {}", unlocked.join(", ")));
            }
            m
        } else {
            let mut m = format!(
                "🎉 升级啦！我现在是 Lv.{} 的「{}」！\n谢谢你陪我一起成长 ✨",
                self.level, title_zh
            );
            if !unlocked.is_empty() {
                m.push_str(&format!("\n🎁 解锁新装扮：{}", unlocked.join("、")));
            }
            m
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_curve_is_monotonic() {
        let mut prev = 0;
        for lvl in 2..=40 {
            let need = xp_for_level(lvl);
            assert!(
                need > prev,
                "level {} needs {} but {} needed {}",
                lvl,
                need,
                lvl - 1,
                prev
            );
            prev = need;
        }
    }

    #[test]
    fn level_for_xp_inverts_the_curve() {
        for lvl in 1..=30 {
            let need = xp_for_level(lvl);
            assert_eq!(level_for_xp(need), lvl, "at exactly {} xp", need);
            // one below must still be the previous level
            if lvl > 1 {
                assert_eq!(level_for_xp(need - 1), lvl - 1, "one xp below level {}", lvl);
            }
        }
    }

    #[test]
    fn starts_at_level_one_with_no_xp() {
        let e = Evolution::default();
        assert_eq!(e.level, 1);
        assert_eq!(e.xp, 0);
        assert_eq!(e.title_zh(), "小猪宝宝");
        assert_eq!(e.title_en(), "Piglet");
        assert!(e.worn_accessories().is_empty());
        assert_eq!(e.aura(), None);
    }

    #[test]
    fn recording_xp_levels_up() {
        let mut e = Evolution::default();
        // The first apply also grants the daily bonus, so count messages rather
        // than deriving them from XP.
        let mut messages = 1u64;
        e.apply(Activity::ChatMessage);
        let mut leveled = None;
        while leveled.is_none() {
            leveled = e.apply(Activity::ChatMessage);
            messages += 1;
        }
        assert_eq!(leveled, Some(2));
        assert_eq!(e.level, 2);
        assert_eq!(e.stats.chat_messages, messages);
        assert!(
            e.xp >= xp_for_level(2),
            "xp {} below level-2 threshold {}",
            e.xp,
            xp_for_level(2)
        );
        assert!(
            e.xp < xp_for_level(3),
            "xp {} already reached level 3",
            e.xp
        );
    }

    #[test]
    fn voice_turns_worth_more_than_chat() {
        assert!(Activity::VoiceTurn.xp() > Activity::ChatMessage.xp());
        assert!(Activity::GithubLearned.xp() > Activity::QuizCorrect.xp());
        // A wrong answer still earns something, but less than a right one
        assert!(Activity::QuizWrong.xp() < Activity::QuizCorrect.xp());
    }

    #[test]
    fn quiz_stats_track_accuracy() {
        let mut e = Evolution::default();
        e.apply(Activity::QuizCorrect);
        e.apply(Activity::QuizCorrect);
        e.apply(Activity::QuizWrong);
        assert_eq!(e.stats.quizzes_correct, 2);
        assert_eq!(e.stats.quizzes_total, 3);
    }

    #[test]
    fn accessories_unlock_in_level_order() {
        let mut e = Evolution::default();
        assert!(e.worn_accessories().is_empty());

        e.level = 3;
        assert_eq!(e.worn_accessories(), vec!["bow"]);

        e.level = 6;
        assert_eq!(e.worn_accessories(), vec!["bow", "glasses"]);

        // At 15: bow + glasses + grad_cap (headwear) + scarf
        e.level = 15;
        assert_eq!(e.worn_accessories(), vec!["bow", "glasses", "grad_cap", "scarf"]);
    }

    #[test]
    fn headwear_slot_is_exclusive() {
        let mut e = Evolution::default();
        // All three headwear items unlocked: only the highest (crown) is worn
        e.level = 30;
        let worn = e.worn_accessories();
        assert!(worn.contains(&"crown"), "crown missing: {:?}", worn);
        assert!(!worn.contains(&"grad_cap"), "grad_cap should be displaced: {:?}", worn);
        assert!(!worn.contains(&"wizard"), "wizard should be displaced: {:?}", worn);
        // Additive items still stack alongside
        assert!(worn.contains(&"bow") && worn.contains(&"glasses") && worn.contains(&"scarf"));

        // At 20 the wizard wins over grad_cap
        e.level = 20;
        let worn = e.worn_accessories();
        assert!(worn.contains(&"wizard"));
        assert!(!worn.contains(&"grad_cap"));
        assert!(!worn.contains(&"crown"));
    }

    #[test]
    fn hiding_headwear_promotes_the_next_one() {
        let mut e = Evolution::default();
        e.level = 30;
        assert!(e.worn_accessories().contains(&"crown"));

        // Hide the crown -> wizard becomes the top visible headwear
        assert_eq!(e.toggle_accessory("crown"), Some(false));
        let worn = e.worn_accessories();
        assert!(!worn.contains(&"crown"));
        assert!(worn.contains(&"wizard"), "wizard should take over: {:?}", worn);
    }

    #[test]
    fn accessory_levels_are_strictly_increasing() {
        let mut prev = 0;
        for a in ACCESSORIES {
            assert!(a.level > prev, "{} at level {} breaks ordering", a.id, a.level);
            prev = a.level;
            assert!(!a.name_zh.is_empty() && !a.name_en.is_empty());
        }
    }

    #[test]
    fn toggle_accessory_only_when_unlocked() {
        let mut e = Evolution::default();
        // Not unlocked yet
        assert_eq!(e.toggle_accessory("bow"), None);
        assert!(e.worn_accessories().is_empty());

        e.level = 3;
        assert_eq!(e.toggle_accessory("bow"), Some(false)); // take it off
        assert!(e.worn_accessories().is_empty());
        assert!(!e.is_wearing("bow"));
        assert_eq!(e.toggle_accessory("bow"), Some(true)); // put it back
        assert_eq!(e.worn_accessories(), vec!["bow"]);
        assert!(e.is_wearing("bow"));
    }

    #[test]
    fn toggle_unknown_accessory_is_none() {
        let mut e = Evolution::default();
        e.level = 99;
        assert_eq!(e.toggle_accessory("nonexistent_hat"), None);
    }

    #[test]
    fn aura_unlocks_at_thresholds() {
        let mut e = Evolution::default();
        assert_eq!(e.aura(), None);
        e.level = 9;
        assert_eq!(e.aura(), None);
        e.level = 10;
        assert_eq!(e.aura(), Some("soft"));
        e.level = 20;
        assert_eq!(e.aura(), Some("bright"));
        e.level = 30;
        assert_eq!(e.aura(), Some("radiant"));
        e.level = 50;
        assert_eq!(e.aura(), Some("radiant"));
    }

    #[test]
    fn progress_is_clamped() {
        let mut e = Evolution::default();
        assert_eq!(e.level_progress(), 0.0);
        e.xp = u64::MAX / 2;
        e.level = level_for_xp(e.xp);
        let p = e.level_progress();
        assert!((0.0..=1.0).contains(&p), "progress {} out of range", p);
    }

    #[test]
    fn stage_advances_with_level() {
        let mut e = Evolution::default();
        assert_eq!(e.title_zh(), "小猪宝宝");
        for (min_level, zh, _, _) in STAGES {
            e.level = *min_level;
            assert_eq!(e.title_zh(), *zh, "at level {}", min_level);
        }
    }

    #[test]
    fn stage_table_is_ordered_and_starts_at_one() {
        assert_eq!(STAGES[0].0, 1);
        let mut prev = 0;
        for s in STAGES {
            assert!(s.0 > prev, "stage {} breaks ordering", s.0);
            prev = s.0;
            assert!(!s.1.is_empty() && !s.2.is_empty() && !s.3.is_empty());
        }
    }

    #[test]
    fn persona_prompt_mentions_level_and_history() {
        let mut e = Evolution::default();
        e.level = 10;
        e.stats.voice_turns = 42;
        e.stats.quizzes_correct = 7;

        let zh = e.persona_prompt(false);
        assert!(zh.contains("Lv.10"), "zh prompt missing level: {}", zh);
        assert!(zh.contains("42"), "zh prompt missing voice count");
        assert!(zh.contains("小学霸"));

        let en = e.persona_prompt(true);
        assert!(en.contains("Level 10"), "en prompt missing level");
        assert!(en.contains("42"), "en prompt missing voice count");
        assert!(en.contains("Top Student"));
    }

    #[test]
    fn status_card_shows_bar_and_stats() {
        let mut e = Evolution::default();
        e.level = 6;
        // Halfway into level 6, so the bar shows both filled and empty blocks
        let lo = xp_for_level(6);
        let hi = xp_for_level(7);
        e.xp = lo + (hi - lo) / 2;
        e.stats.voice_turns = 5;
        e.stats.quizzes_correct = 3;
        e.stats.quizzes_total = 4;

        let card = e.status_card(false);
        assert!(card.contains("Lv.6"));
        assert!(card.contains("勤学生"));
        assert!(card.contains('█'), "bar has no filled block: {}", card);
        assert!(card.contains('░'), "bar has no empty block: {}", card);
        // Integer division lands just under half; assert the range, not an exact
        // figure that would break if the XP curve is ever retuned.
        let pct_line = card.lines().nth(1).unwrap_or("");
        let pct: u32 = pct_line
            .split_whitespace()
            .find_map(|tok| tok.trim_end_matches('%').parse().ok())
            .unwrap_or(0);
        assert!((40..=60).contains(&pct), "progress {}% not ~half: {}", pct, pct_line);
        assert!(card.contains("75%"), "accuracy missing: {}", card);
        assert!(card.contains("圆框眼镜"), "worn accessory missing: {}", card);

        let en = e.status_card(true);
        assert!(en.contains("Lv.6"));
        assert!(en.contains("Diligent Student"));
        assert!(en.contains("75%"));
    }

    #[test]
    fn status_card_at_level_start_shows_zero_progress() {
        // Regression: exactly on the threshold means 0% into the new level,
        // so the bar is entirely empty and must not show a filled block.
        let mut e = Evolution::default();
        e.level = 6;
        e.xp = xp_for_level(6);
        let card = e.status_card(false);
        assert!(card.contains("0%"), "expected 0%: {}", card);
        assert!(!card.contains('█'), "unexpected filled block: {}", card);
    }

    #[test]
    fn progress_bar_is_always_ten_blocks() {
        for level in [1u32, 5, 10, 20, 30] {
            let mut e = Evolution::default();
            e.level = level;
            e.xp = xp_for_level(level);
            let card = e.status_card(false);
            let line = card.lines().nth(1).unwrap_or("");
            let blocks = line.chars().filter(|c| *c == '█' || *c == '░').count();
            assert_eq!(blocks, 10, "level {} bar wrong: {}", level, line);
        }
    }

    #[test]
    fn level_up_message_names_unlocked_accessory() {
        let mut e = Evolution::default();
        e.level = 3;
        let zh = e.level_up_message(false);
        assert!(zh.contains("Lv.3"));
        assert!(zh.contains("蝴蝶结"), "should announce the unlock: {}", zh);

        let en = e.level_up_message(true);
        assert!(en.contains("Ribbon Bow"));

        // A level with no accessory should not print an empty unlock line
        e.level = 4;
        let zh4 = e.level_up_message(false);
        assert!(!zh4.contains("解锁新装扮"), "unexpected unlock line: {}", zh4);
    }

    #[test]
    fn next_accessory_points_forward() {
        let mut e = Evolution::default();
        assert_eq!(e.next_accessory().unwrap().id, "bow");
        e.level = 3;
        assert_eq!(e.next_accessory().unwrap().id, "glasses");
        e.level = 99;
        assert!(e.next_accessory().is_none());
    }

    #[test]
    fn daily_bonus_fires_once_per_day() {
        let mut e = Evolution::default();
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        let xp0 = e.xp;
        e.apply(Activity::ChatMessage);
        let after_first = e.xp;
        // First ever activity: chat XP + daily bonus
        assert_eq!(
            after_first - xp0,
            Activity::ChatMessage.xp() + Activity::DailyFirst.xp()
        );
        assert_eq!(e.last_active_date, today);
        assert_eq!(e.stats.days_active, 1);

        // Same day again: no bonus
        e.apply(Activity::ChatMessage);
        assert_eq!(e.xp - after_first, Activity::ChatMessage.xp());
        assert_eq!(e.stats.days_active, 1);
    }

    #[test]
    fn days_active_increments_on_new_date() {
        let mut e = Evolution::default();
        e.last_active_date = "2020-01-01".to_string();
        e.stats.days_active = 5;
        e.apply(Activity::VoiceTurn);
        assert_eq!(e.stats.days_active, 6);
        // Returning user gets the daily bonus too
        assert!(e.xp >= Activity::VoiceTurn.xp() + Activity::DailyFirst.xp());
    }

    #[test]
    fn serde_round_trip_preserves_everything() {
        let mut e = Evolution::default();
        e.xp = 1234;
        e.level = 7;
        e.stats.voice_turns = 99;
        e.stats.github_learned = 3;
        e.last_active_date = "2026-11-16".to_string();
        e.hidden_accessories.push("bow".to_string());

        let json = serde_json::to_string(&e).unwrap();
        let back: Evolution = serde_json::from_str(&json).unwrap();

        assert_eq!(back.xp, 1234);
        assert_eq!(back.level, 7);
        assert_eq!(back.stats.voice_turns, 99);
        assert_eq!(back.stats.github_learned, 3);
        assert_eq!(back.last_active_date, "2026-11-16");
        assert_eq!(back.hidden_accessories, vec!["bow".to_string()]);
    }

    #[test]
    fn malformed_saved_file_falls_back_to_default() {
        // load() must never panic on a corrupt evolution.json
        let e: Evolution = serde_json::from_str("not json").unwrap_or_default();
        assert_eq!(e.level, 1);
        assert_eq!(e.xp, 0);
    }

    #[test]
    fn utf8_bom_is_stripped_before_parsing() {
        // Regression: PowerShell 5.1's `Set-Content -Encoding UTF8` (and Notepad)
        // prepend a BOM, which serde_json rejects outright — silently resetting
        // a user's progress to level 1.
        let json = r#"{"xp":5000,"level":12,"stats":{"chat_messages":7,"voice_turns":3,"quizzes_correct":1,"quizzes_total":2,"vocab_drills":1,"github_learned":0,"days_active":4},"last_active_date":"2026-11-17","hidden_accessories":[]}"#;

        // Sanity: a BOM genuinely breaks a plain parse
        let with_bom = format!("{}{}", '\u{FEFF}', json);
        assert!(
            serde_json::from_str::<Evolution>(&with_bom).is_err(),
            "test assumption broken: serde_json now accepts a BOM"
        );

        // Our load() logic strips it
        let parsed: Evolution = serde_json::from_str(with_bom.trim_start_matches('\u{FEFF}'))
            .expect("BOM-stripped JSON should parse");
        assert_eq!(parsed.level, 12);
        assert_eq!(parsed.xp, 5000);
        assert_eq!(parsed.stats.voice_turns, 3);
    }

    #[test]
    fn no_mojibake_in_user_visible_strings() {
        // Regression: a PowerShell round-trip once corrupted every Chinese
        // literal in this file into mojibake. Guard the strings users see.
        for a in ACCESSORIES {
            assert!(
                a.name_zh.chars().all(|c| !('\u{FFFD}' == c)),
                "replacement char in {}",
                a.id
            );
            // Real CJK, not latin garbage
            assert!(
                a.name_zh.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "{} name_zh is not Chinese: {}",
                a.id,
                a.name_zh
            );
        }
        for s in STAGES {
            assert!(
                s.1.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "stage title not Chinese: {}",
                s.1
            );
            assert!(
                s.3.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "persona not Chinese: {}",
                s.3
            );
        }
    }
}
