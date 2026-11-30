use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// All-subject mistake book + exercise grading.
///
/// The English WordBook (router.rs) handles vocabulary; this module covers
/// every other subject: exercises with a unique answer (math numeric,
/// fill-in-the-blank, recitation) are graded by rules, wrong ones are
/// recorded with SM-2 scheduling, and review sessions pull due items first.
/// Subjective grading (essays, multi-step proofs) is out of scope here —
/// those go to the cloud LLM path.

// ─────────────────────────────────────────────────────────────────────────
// Exercises
// ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Exercise {
    pub id: String,
    pub subject: String,   // 数学/物理/化学/语文/英语/生物/历史/地理
    pub grade: String,     // 三年级…高中
    pub chapter: String,   // knowledge-point chapter this drills
    pub kind: String,      // "numeric" | "text" | "choice"
    pub question: String,
    pub answer: String,    // canonical answer ("5/4", "0.75", "B", "贺知章")
    pub hint: String,      // one-line hint shown on a wrong answer
}

/// Grade an answer against an exercise. Returns (correct, normalized_feedback).
/// numeric: fraction/decimal equivalence (3/4 == 0.75 == 75%).
/// choice: letter match, case-insensitive.
/// text: exact or containment match after normalization (recitation/fill-in).
pub fn grade(ex: &Exercise, guess: &str) -> bool {
    let g = normalize(guess);
    if g.is_empty() {
        return false;
    }
    match ex.kind.as_str() {
        "numeric" => {
            let a = parse_number(&normalize(&ex.answer));
            let b = parse_number(&g);
            match (a, b) {
                (Some(x), Some(y)) => (x - y).abs() < 1e-6 * x.abs().max(1.0),
                _ => false,
            }
        }
        "choice" => {
            let a = normalize(&ex.answer);
            g == a || g.starts_with(&a) && g.len() <= a.len() + 2
        }
        _ => {
            let a = normalize(&ex.answer);
            g == a || a.contains(&g) || g.contains(&a)
        }
    }
}

fn normalize(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .replace(['\u{3000}', '，', ',', '。'], "")
        .replace("等于", "")
        .replace("答案是", "")
        .replace("答案", "")
        .replace("我选", "")
        .replace("选", "")
        .trim()
        .to_string()
}

/// Parse a number written as integer, decimal, fraction a/b, percent, or
/// mixed number "1 1/4". The mixed form is checked FIRST — split_once('/')
/// would otherwise grab "1 1" as the numerator.
fn parse_number(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(pct) = s.strip_suffix('%') {
        return parse_number(pct).map(|v| v / 100.0);
    }
    // mixed number "1 1/4" (space separates whole from fraction)
    if let Some((whole, frac)) = s.split_once(' ') {
        if frac.contains('/') {
            if let (Ok(w), Some(f)) = (whole.trim().parse::<f64>(), parse_number(frac)) {
                return Some(w + f);
            }
        }
    }
    if let Some((a, b)) = s.split_once('/') {
        let x: f64 = a.trim().parse().ok()?;
        let y: f64 = b.trim().parse().ok()?;
        if y == 0.0 {
            return None;
        }
        return Some(x / y);
    }
    s.parse().ok()
}

// ─────────────────────────────────────────────────────────────────────────
// Mistake book (SM-2, same schedule as the word book)
// ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mistake {
    pub exercise_id: String,
    pub subject: String,
    pub chapter: String,
    pub question: String,
    pub answer: String,
    /// what the child said (last wrong attempt)
    pub my_answer: String,
    pub ef: f32,
    pub reps: u32,
    pub due_day: i64,
    pub wrong: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MistakeBook {
    pub items: HashMap<String, Mistake>,
}

impl MistakeBook {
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

    pub fn record(&mut self, ex: &Exercise, my_answer: &str, correct: bool) {
        let now = Self::now_day();
        let entry = self.items.entry(ex.id.clone()).or_insert_with(|| Mistake {
            exercise_id: ex.id.clone(),
            subject: ex.subject.clone(),
            chapter: ex.chapter.clone(),
            question: ex.question.clone(),
            answer: ex.answer.clone(),
            my_answer: String::new(),
            ef: 2.5,
            reps: 0,
            due_day: now,
            wrong: 0,
        });
        if correct {
            entry.reps += 1;
            entry.ef = (entry.ef + 0.1).max(1.3);
            let interval = match entry.reps {
                1 => 1,
                2 => 6,
                n => ((n as f32 - 1.0) * entry.ef).round().max(1.0) as i64,
            };
            entry.due_day = now + interval;
        } else {
            entry.wrong += 1;
            entry.reps = 0;
            entry.ef = (entry.ef - 0.2).max(1.3);
            entry.due_day = now + 1;
            entry.my_answer = my_answer.to_string();
        }
    }

    /// Due items (optionally filtered by subject), most-wrong first.
    pub fn due(&self, subject: Option<&str>, include_today: bool) -> Vec<&Mistake> {
        let now = Self::now_day();
        let mut due: Vec<&Mistake> = self
            .items
            .values()
            .filter(|m| {
                (subject.is_none() || subject == Some(m.subject.as_str()))
                    && (m.due_day < now
                        || (include_today && m.due_day == now + 1 && m.wrong > 0))
            })
            .collect();
        due.sort_by(|a, b| b.wrong.cmp(&a.wrong).then(a.due_day.cmp(&b.due_day)));
        due
    }

    /// Per-subject / per-chapter summary for "错题整理":
    /// (subject, chapter, total_wrong, due_count) sorted by wrong desc.
    pub fn summary(&self) -> Vec<(String, String, u32, usize)> {
        let now = Self::now_day();
        let mut agg: HashMap<(String, String), (u32, usize)> = HashMap::new();
        for m in self.items.values() {
            let e = agg.entry((m.subject.clone(), m.chapter.clone())).or_insert((0, 0));
            e.0 += m.wrong;
            if m.due_day <= now {
                e.1 += 1;
            }
        }
        let mut out: Vec<(String, String, u32, usize)> = agg
            .into_iter()
            .map(|((s, c), (w, d))| (s, c, w, d))
            .collect();
        out.sort_by(|a, b| b.2.cmp(&a.2));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(kind: &str, answer: &str) -> Exercise {
        Exercise {
            id: "t1".into(),
            subject: "数学".into(),
            grade: "五年级".into(),
            chapter: "分数".into(),
            kind: kind.into(),
            question: "3/4 + 1/2 = ?".into(),
            answer: answer.into(),
            hint: "先通分".into(),
        }
    }

    #[test]
    fn numeric_equivalence() {
        let e = ex("numeric", "5/4");
        assert!(grade(&e, "5/4"));
        assert!(grade(&e, "1.25"));
        assert!(grade(&e, "125%"));
        assert!(grade(&e, "答案是1.25"));
        assert!(!grade(&e, "4/5"));
        assert!(!grade(&e, "1.2"));
        let e2 = ex("numeric", "0.75");
        assert!(grade(&e2, "3/4"));
        assert!(grade(&e2, "75%"));
    }

    #[test]
    fn choice_and_text_grading() {
        let c = ex("choice", "B");
        assert!(grade(&c, "b"));
        assert!(grade(&c, "我选B"));
        assert!(!grade(&c, "C"));
        let t = ex("text", "贺知章");
        assert!(grade(&t, "贺知章"));
        assert!(grade(&t, "作者是贺知章"));
        assert!(!grade(&t, "李白"));
    }

    #[test]
    fn mistake_book_sm2_and_summary() {
        let mut book = MistakeBook::default();
        let e = ex("numeric", "5/4");
        book.record(&e, "4/5", false);
        assert_eq!(book.items["t1"].wrong, 1);
        assert_eq!(book.items["t1"].my_answer, "4/5");
        assert_eq!(book.due(Some("数学"), true).len(), 1);
        assert_eq!(book.due(Some("物理"), true).len(), 0);
        book.record(&e, "5/4", true);
        assert_eq!(book.items["t1"].reps, 1);
        let sum = book.summary();
        assert_eq!(sum[0].0, "数学");
        assert_eq!(sum[0].2, 1);
    }

    #[test]
    fn mistake_book_roundtrip() {
        let dir = std::env::temp_dir().join(format!("pipig_mb_{}", std::process::id()));
        let path = dir.join("mistakes.json");
        let mut book = MistakeBook::default();
        book.record(&ex("numeric", "5/4"), "1", false);
        book.save(path.to_str().unwrap());
        let loaded = MistakeBook::load(path.to_str().unwrap());
        assert_eq!(loaded.items["t1"].wrong, 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_number_forms() {
        assert_eq!(parse_number("3/4"), Some(0.75));
        assert_eq!(parse_number("75%"), Some(0.75));
        assert_eq!(parse_number("1 1/4"), Some(1.25));
        assert_eq!(parse_number("2"), Some(2.0));
        assert_eq!(parse_number("1/0"), None);
        assert_eq!(parse_number("abc"), None);
    }
}