use crate::knowledge::{KnowledgeBase, VocabWord};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Intent router + spaced-repetition word book + story generator.
///
/// The router classifies a transcript into an intent BEFORE any LLM call:
/// dictionary lookups and quizzes are answered instantly from structured
/// data (Duolingo-style: "if you can look it up, never call the model"),
/// only free chat and knowledge-point explanations go to the LLM.

// ─────────────────────────────────────────────────────────────────────────
// Intent routing
// ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// "apple什么意思" / "苹果用英语怎么说" → answer from vocab directly
    LookupWord { word: String },
    /// "考考我" / "背单词" / "quiz" → start a quiz turn
    StartQuiz { level: Option<String> },
    /// "来道数学题" / "批改" → all-subject exercise turn
    StartExercise { subject: Option<String> },
    /// "复习错题" → due mistakes first
    ReviewMistakes { subject: Option<String> },
    /// "错题整理" → per-subject/chapter summary
    MistakeSummary,
    /// "拍照批改" → open the camera flow
    PhotoGrade,
    /// "我的进度" / "我几级了" → XP/level/streak card
    MyProgress,
    /// "我是小明" / "切换到小红" → switch child profile
    SwitchChild { name: String },
    /// "讲个错词故事" / "今天的故事" → daily mistake-word story
    DailyStory,
    /// "现在几点" / "明天几号" → local tool answer
    DateTime,
    /// knowledge-point question → LLM with textbook context
    Knowledge,
    /// everything else → pet chat
    Chat,
}

const QUIZ_TRIGGERS: &[&str] = &[
    "考考我", "背单词", "测我", "抽我", "小测验", "quiz", "考我", "出题",
    "再来一题", "换一题", "再考", "下一题",
];
const EXERCISE_TRIGGERS: &[&str] = &[
    "做题", "练习题", "数学题", "物理题", "化学题", "语文题", "历史题", "地理题", "生物题",
    "来道题", "出一道题", "批改", "判作业", "检查作业",
];
const REVIEW_TRIGGERS: &[&str] = &["复习错题", "错题复习", "重做错题", "错题练习"];
const PHOTO_TRIGGERS: &[&str] = &["拍照批改", "拍照判", "拍作业", "批改照片", "照片批改", "拍张作业"];
const PROGRESS_TRIGGERS: &[&str] = &["我的进度", "我的等级", "我几级", "连续打卡", "学习进度", "我的经验", "打卡记录"];
const SWITCH_TRIGGERS: &[&str] = &["我是", "切换到", "换成", "我是小朋友"];
const SUMMARY_TRIGGERS: &[&str] = &["错题整理", "错题统计", "错题本", "哪些错", "错得最多", "薄弱"];
const STORY_TRIGGERS: &[&str] = &["错词故事", "今天的故事", "每日故事", "讲个故事", "听故事", "故事"];
const DT_TRIGGERS: &[&str] = &[
    "几点", "什么时间", "现在时间", "今天几号", "几号", "星期几", "日期",
    "what time", "what date", "what day",
];

/// Classify a transcript. Pure rules, no model, <0.1ms.
pub fn classify(text: &str, kb: &KnowledgeBase) -> Intent {
    let t = text.trim();
    let lower = t.to_lowercase();

    for q in QUIZ_TRIGGERS {
        if lower.contains(q) {
            return Intent::StartQuiz { level: parse_level_hint(t) };
        }
    }
    for r in REVIEW_TRIGGERS {
        if t.contains(r) {
            return Intent::ReviewMistakes { subject: parse_subject_hint(t) };
        }
    }
    // "复习数学错题" — subject sits between 复习 and 错题
    if t.contains("复习") && t.contains("错题") {
        return Intent::ReviewMistakes { subject: parse_subject_hint(t) };
    }
    for s in SUMMARY_TRIGGERS {
        if t.contains(s) {
            return Intent::MistakeSummary;
        }
    }
    for p in PHOTO_TRIGGERS {
        if t.contains(p) {
            return Intent::PhotoGrade;
        }
    }
    for p in PROGRESS_TRIGGERS {
        if t.contains(p) {
            return Intent::MyProgress;
        }
    }
    // "我是X" / "切换到X" — only when X looks like a name (short, no question)
    for prefix in ["切换到", "换成", "我是"] {
        if let Some(rest) = t.strip_prefix(prefix) {
            let name = rest.trim().trim_end_matches(['。', '！', '!', '呀', '哦', '啦']);
            let n = name.chars().count();
            if (1..=12).contains(&n)
                && !name.contains("什么") && !name.contains("吗") && !name.contains("谁")
                && !name.contains("喜欢") && !name.contains("讨厌") && !name.contains("每天")
            {
                return Intent::SwitchChild { name: name.to_string() };
            }
        }
    }
    for e in EXERCISE_TRIGGERS {
        if t.contains(e) {
            return Intent::StartExercise { subject: parse_subject_hint(t) };
        }
    }
    for s in STORY_TRIGGERS {
        if t.contains(s) {
            return Intent::DailyStory;
        }
    }
    for d in DT_TRIGGERS {
        if t.contains(d) {
            return Intent::DateTime;
        }
    }

    // "X是什么意思" / "X什么意思" / "X怎么说" / "X怎么拼" → lookup
    if let Some(word) = lookup_target(t, kb) {
        return Intent::LookupWord { word };
    }
    Intent::Chat
}

/// Extract the word being asked about, if it exists in the vocab.
/// Patterns: "apple是什么意思", "苹果用英语怎么说", "怎么拼apple".
fn lookup_target(t: &str, kb: &KnowledgeBase) -> Option<String> {
    let asks_meaning = t.contains("什么意思") || t.contains("啥意思") || t.contains("意思");
    let asks_say = t.contains("怎么说") || t.contains("怎么讲") || t.contains("怎么拼") || t.contains("怎么写");
    let asks_meaning_en = t.contains("mean") || t.contains("meaning");
    if !(asks_meaning || asks_say || asks_meaning_en) {
        return None;
    }
    // English token present → exact vocab lookup
    let en = english_tokens(t);
    for tok in &en {
        if let Some(w) = kb.find_word(tok) {
            return Some(w.word.clone());
        }
    }
    // Chinese meaning present → reverse lookup. The CJK run contains the
    // question filler ("苹果用英语怎么说"), so slide 2-4 char windows over
    // it and take the first vocab hit, preferring windows that do NOT sit
    // inside question filler (用英语怎么说/是什么意思 etc. are filler, not
    // the thing being asked about).
    let cjk = cjk_runs(t);
    const FILLER: &[&str] = &[
        "用英语怎么说", "用英文怎么说", "是什么意思", "什么意思", "怎么说", "怎么讲",
        "怎么写", "怎么拼", "怎么说呢", "啥意思", "英语怎么说", "英文怎么说",
    ];
    for run in &cjk {
        let chars: Vec<char> = run.chars().collect();
        // pass 1: windows that are NOT fully inside a filler phrase
        for len in (2..=4.min(chars.len())).rev() {
            for start in 0..=chars.len() - len {
                let gram: String = chars[start..start + len].iter().collect();
                if FILLER.iter().any(|f| f.contains(gram.as_str())) {
                    continue;
                }
                if let Some(w) = kb.find_by_meaning(&gram) {
                    return Some(w.word.clone());
                }
            }
        }
        // pass 2: anything (filler windows too) — better than no lookup
        for len in (2..=4.min(chars.len())).rev() {
            for start in 0..=chars.len() - len {
                let gram: String = chars[start..start + len].iter().collect();
                if let Some(w) = kb.find_by_meaning(&gram) {
                    return Some(w.word.clone());
                }
            }
        }
    }
    None
}

/// Subject hints: "来道物理题" → "物理".
fn parse_subject_hint(t: &str) -> Option<String> {
    for s in ["数学", "物理", "化学", "语文", "英语", "生物", "历史", "地理", "道德与法治", "政治"] {
        if t.contains(s) {
            return Some(if s == "政治" { "道德与法治".into() } else { s.into() });
        }
    }
    None
}

/// Level hints from quiz requests: "考考我小学的" → "小学".
fn parse_level_hint(t: &str) -> Option<String> {
    for lv in ["小学", "初中", "高中", "CET4", "CET6", "四级", "六级"] {
        if t.contains(lv) {
            return Some(match lv {
                "四级" => "CET4".into(),
                "六级" => "CET6".into(),
                other => other.into(),
            });
        }
    }
    None
}

fn english_tokens(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in t.to_lowercase().chars() {
        if c.is_ascii_alphabetic() {
            cur.push(c);
        } else {
            if cur.len() >= 2 {
                out.push(std::mem::take(&mut cur));
            }
            cur.clear();
        }
    }
    if cur.len() >= 2 {
        out.push(cur);
    }
    out
}

fn cjk_runs(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in t.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&c) {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

// ─────────────────────────────────────────────────────────────────────────
// Word book: SM-2 spaced repetition over the mistake history
// ─────────────────────────────────────────────────────────────────────────

/// One word's SM-2 state. `due_day` is days since the epoch (unix days),
/// stored as i64 so JSON stays portable across time bases.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordProgress {
    pub word: String,
    pub meaning: String,
    pub level: String,
    /// SM-2 easiness factor (2.5 default, floor 1.3)
    pub ef: f32,
    /// successful repetitions in a row
    pub reps: u32,
    /// unix-day on which the word is due again
    pub due_day: i64,
    /// total times answered wrong (across all time)
    pub wrong: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WordBook {
    pub words: HashMap<String, WordProgress>,
}

impl WordBook {
    pub fn load(path: &str) -> Self {
        std::fs::read_to_string(path)
            .ok()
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

    /// Record a quiz answer. quality: 0 = wrong, 1 = hard/so-so, 2 = easy.
    /// SM-2: wrong resets reps and shortens the interval; correct grows it
    /// geometrically (1d → 6d → ef-scaled).
    pub fn record(&mut self, w: &VocabWord, quality: u32) {
        let now = Self::now_day();
        let entry = self.words.entry(w.word.clone()).or_insert_with(|| WordProgress {
            word: w.word.clone(),
            meaning: w.meaning.clone(),
            level: w.level.clone(),
            ef: 2.5,
            reps: 0,
            due_day: now,
            wrong: 0,
        });
        if quality == 0 {
            entry.wrong += 1;
            entry.reps = 0;
            entry.ef = (entry.ef - 0.2).max(1.3);
            entry.due_day = now + 1; // retry tomorrow
        } else {
            entry.reps += 1;
            entry.ef = (entry.ef + 0.1).max(1.3);
            let interval = match entry.reps {
                1 => 1,
                2 => 6,
                n => ((n as f32 - 1.0) * entry.ef).round().max(1.0) as i64,
            };
            entry.due_day = now + interval;
        }
    }

    /// Words due today (or overdue), most-frequently-wrong first.
    /// Empty when nothing is due. A word recorded wrong today is due
    /// TOMORROW by SM-2 — but a child should also be able to practice the
    /// same-day misses, so same-day wrongs are included via `include_today`.
    pub fn due_words(&self, include_today: bool) -> Vec<&WordProgress> {
        let now = Self::now_day();
        let mut due: Vec<&WordProgress> = self
            .words
            .values()
            .filter(|p| p.due_day < now || (include_today && p.due_day == now + 1 && p.wrong > 0))
            .collect();
        due.sort_by(|a, b| b.wrong.cmp(&a.wrong).then(a.due_day.cmp(&b.due_day)));
        due
    }

    /// The N most stubborn words (for the daily story), regardless of due
    /// date — the story is about what the child keeps getting wrong.
    pub fn story_words(&self, n: usize) -> Vec<&WordProgress> {
        let mut all: Vec<&WordProgress> = self.words.values().collect();
        all.sort_by(|a, b| b.wrong.cmp(&a.wrong).then(b.due_day.cmp(&a.due_day)));
        all.into_iter().take(n).collect()
    }
}

// ─────────────────────────────────────────────────────────────────────────
// Daily story: template over the child's mistake words
// ─────────────────────────────────────────────────────────────────────────

/// Build the story prompt for the LLM. The template guarantees the output
/// is a short, simple English story that actually uses the target words,
/// with a Chinese gloss — even a 0.6B model can follow it. Returns
/// (prompt_for_llm, fallback_template_story) so the app can show a story
/// even with no model available.
pub fn story_prompt(words: &[WordProgress]) -> (String, String) {
    let list: Vec<String> = words
        .iter()
        .map(|p| format!("{}（{}）", p.word, p.meaning))
        .collect();
    let prompt = format!(
        "用下面这些英语单词写一个适合小学生的英文小故事，要求：\n1. 故事60-80个英文单词，句子简单（小学三年级水平），有趣、温暖。\n2. 每个目标单词至少出现一次，出现时紧跟中文释义，例如 elephant（大象）。\n3. 故事讲完后，用一句中文总结故事道理。\n4. 只输出故事本身和总结，不要解释。\n\n目标单词：{}",
        list.join("、")
    );
    let fallback = format!(
        "🐷 今天的错词小故事来啦！\n\nOnce upon a time, there was a little pig. He met his friends: {}.\nThey played together in the garden all day. When the sun went down, they went home and had a big dinner. \"See you tomorrow!\" they said.\n\n中文意思：{}。\n\n明天我还会用这些词考考你哦！",
        list.join(" and "),
        list.join("、")
    );
    (prompt, fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kb() -> KnowledgeBase {
        KnowledgeBase::new()
    }

    // ── router ──

    #[test]
    fn classify_routes_exercises_and_review() {
        let kb = kb();
        assert!(matches!(classify("来道数学题", &kb), Intent::StartExercise { subject: Some(s) } if s == "数学"));
        assert!(matches!(classify("出道物理题", &kb), Intent::StartExercise { subject: Some(s) } if s == "物理"));
        assert!(matches!(classify("帮我批改作业", &kb), Intent::StartExercise { .. }));
        assert!(matches!(classify("复习错题", &kb), Intent::ReviewMistakes { .. }));
        assert!(matches!(classify("复习数学错题", &kb), Intent::ReviewMistakes { subject: Some(s) } if s == "数学"));
        assert!(matches!(classify("错题整理一下", &kb), Intent::MistakeSummary));
        assert!(matches!(classify("我哪个章节错得最多", &kb), Intent::MistakeSummary));
    }

    #[test]
    fn classify_routes_quiz_and_story() {
        let kb = kb();
        assert!(matches!(classify("考考我", &kb), Intent::StartQuiz { .. }));
        assert!(matches!(classify("给我来个英语小测验", &kb), Intent::StartQuiz { .. }));
        assert!(matches!(classify("考考我初中的单词", &kb), Intent::StartQuiz { level: Some(l) } if l == "初中"));
        assert!(matches!(classify("讲个错词故事", &kb), Intent::DailyStory));
        assert!(matches!(classify("我想听今天的故事", &kb), Intent::DailyStory));
        assert!(matches!(classify("现在几点了", &kb), Intent::DateTime));
        assert!(matches!(classify("今天星期几", &kb), Intent::DateTime));
    }

    #[test]
    fn classify_routes_word_lookup() {
        let kb = kb();
        assert!(matches!(classify("apple是什么意思", &kb), Intent::LookupWord { word } if word == "apple"));
        assert!(matches!(classify("苹果用英语怎么说", &kb), Intent::LookupWord { word } if word == "apple"));
        assert!(matches!(classify("environment什么意思", &kb), Intent::LookupWord { word } if word == "environment"));
    }

    #[test]
    fn classify_falls_back_to_chat() {
        let kb = kb();
        assert_eq!(classify("你好呀小猪", &kb), Intent::Chat);
        assert_eq!(classify("给我讲个笑话", &kb), Intent::Chat);
    }

    // ── word book ──

    #[test]
    fn wordbook_sm2_progression() {
        let mut book = WordBook::default();
        let w = kb().find_word("apple").unwrap().clone();
        // wrong once → due tomorrow, ef drops
        book.record(&w, 0);
        assert_eq!(book.words["apple"].wrong, 1);
        assert_eq!(book.words["apple"].reps, 0);
        let d1 = book.words["apple"].due_day;
        // then correct twice → interval grows 1 → 6
        book.record(&w, 2);
        assert_eq!(book.words["apple"].reps, 1);
        book.record(&w, 2);
        assert_eq!(book.words["apple"].reps, 2);
        assert!(book.words["apple"].due_day > d1);
    }

    #[test]
    fn wordbook_due_and_story_words() {
        let mut book = WordBook::default();
        let kbb = kb();
        for word in ["apple", "book", "cat"] {
            let w = kbb.find_word(word).unwrap().clone();
            book.record(&w, 0); // all wrong once → all due
        }
        assert_eq!(book.due_words(true).len(), 3);
        // make apple the most stubborn
        let apple = kbb.find_word("apple").unwrap().clone();
        book.record(&apple, 0);
        book.record(&apple, 0);
        assert_eq!(book.story_words(2)[0].word, "apple");
    }

    #[test]
    fn wordbook_persists_roundtrip() {
        let dir = std::env::temp_dir().join(format!("pipig_wb_{}", std::process::id()));
        let path = dir.join("book.json");
        let mut book = WordBook::default();
        let w = kb().find_word("apple").unwrap().clone();
        book.record(&w, 0);
        book.save(path.to_str().unwrap());
        let loaded = WordBook::load(path.to_str().unwrap());
        assert_eq!(loaded.words["apple"].wrong, 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    // ── story ──

    #[test]
    fn story_prompt_contains_all_words() {
        let kbb = kb();
        let mut book = WordBook::default();
        for word in ["apple", "cat", "dog"] {
            let w = kbb.find_word(word).unwrap().clone();
            book.record(&w, 0);
        }
        let words: Vec<WordProgress> = book.story_words(3).into_iter().cloned().collect();
        let (prompt, fallback) = story_prompt(&words);
        for w in &words {
            assert!(prompt.contains(&w.word), "prompt missing {}", w.word);
            assert!(fallback.contains(&w.word), "fallback missing {}", w.word);
        }
    }
}