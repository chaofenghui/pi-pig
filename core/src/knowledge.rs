use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Built-in knowledge base: K-12 textbook knowledge points + English vocabulary.
/// Data lives in `core/data/*.json` and is embedded at compile time:
/// * vocab.json — 7900+ words, 人教版小学(三年级起)→初中→高中 + CET4/6
///   (converted from the open-source kajweb/dict word books, phonetics
///   backfilled from skywind3000/ECDICT)
/// * textbooks.json — 100+ knowledge-point entries covering 语文/数学/英语/
///   物理/化学/生物/历史/地理/道德与法治, grade 3 through senior high.

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VocabWord {
    pub word: String,
    pub phonetic: String,
    pub meaning: String,
    pub example: String,
    pub level: String, // "小学", "初中", "高中", "CET4", "CET6"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextbookEntry {
    pub subject: String,
    pub grade: String,
    pub chapter: String,
    pub content: String,
}

pub struct KnowledgeBase {
    pub vocab: Vec<VocabWord>,
    pub textbooks: Vec<TextbookEntry>,
    pub exercises: Vec<crate::mistakes::Exercise>,
    /// lowercase English word -> vocab index, for O(1) exact lookup
    word_index: HashMap<String, usize>,
}

const VOCAB_JSON: &str = include_str!("../data/vocab.json");
const TEXTBOOKS_JSON: &str = include_str!("../data/textbooks.json");
const EXERCISES_JSON: &str = include_str!("../data/exercises.json");

impl KnowledgeBase {
    pub fn new() -> Self {
        Self::from_json(VOCAB_JSON, TEXTBOOKS_JSON, EXERCISES_JSON)
    }

    /// Load with external overrides: if `dir/vocab.json` or
    /// `dir/textbooks.json` exists AND parses AND is non-empty, it replaces
    /// the built-in data for that half; anything missing/broken falls back
    /// to the embedded copy. A corrupt download can never brick the pig.
    pub fn load_from_dir(dir: &str) -> Self {
        let read = |name: &str, builtin: &str| -> String {
            let path = std::path::Path::new(dir).join(name);
            match std::fs::read_to_string(&path) {
                Ok(s) if !s.trim().is_empty() => s,
                _ => builtin.to_string(),
            }
        };
        let vocab_raw = read("vocab.json", VOCAB_JSON);
        let tb_raw = read("textbooks.json", TEXTBOOKS_JSON);
        let ex_raw = read("exercises.json", EXERCISES_JSON);
        // Validate each half independently so one bad file doesn't discard
        // the good one.
        let vocab_ok = serde_json::from_str::<Vec<VocabWord>>(&vocab_raw)
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let tb_ok = serde_json::from_str::<Vec<TextbookEntry>>(&tb_raw)
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let ex_ok = serde_json::from_str::<Vec<crate::mistakes::Exercise>>(&ex_raw)
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        Self::from_json(
            if vocab_ok { &vocab_raw } else { VOCAB_JSON },
            if tb_ok { &tb_raw } else { TEXTBOOKS_JSON },
            if ex_ok { &ex_raw } else { EXERCISES_JSON },
        )
    }

    fn from_json(vocab_json: &str, textbooks_json: &str, exercises_json: &str) -> Self {
        let vocab: Vec<VocabWord> =
            serde_json::from_str(vocab_json).expect("vocab json is valid");
        let textbooks: Vec<TextbookEntry> =
            serde_json::from_str(textbooks_json).expect("textbooks json is valid");
        let exercises: Vec<crate::mistakes::Exercise> =
            serde_json::from_str(exercises_json).expect("exercises json is valid");
        let word_index = vocab
            .iter()
            .enumerate()
            .map(|(i, w)| (w.word.to_lowercase(), i))
            .collect();
        Self { vocab, textbooks, exercises, word_index }
    }

    /// Exact word lookup (case-insensitive). O(1) via the index.
    pub fn find_word(&self, word: &str) -> Option<&VocabWord> {
        self.word_index.get(&word.to_lowercase()).map(|&i| &self.vocab[i])
    }

    /// Reverse lookup: first vocab word whose meaning contains `cjk`.
    /// Scans meanings only — 8k entries, still sub-millisecond.
    pub fn find_by_meaning(&self, cjk: &str) -> Option<&VocabWord> {
        if cjk.chars().count() < 2 {
            return None;
        }
        self.vocab.iter().find(|w| w.meaning.contains(cjk))
    }

    /// Get vocab words for a specific level
    pub fn vocab_by_level(&self, level: &str) -> Vec<&VocabWord> {
        self.vocab.iter().filter(|w| w.level == level).collect()
    }

    /// Random quiz question
    pub fn random_quiz(&self, level: &str) -> Option<(String, String)> {
        let words = self.vocab_by_level(level);
        if words.is_empty() {
            return None;
        }
        let idx = fastrand::usize(..words.len());
        let w = words[idx];
        Some((w.word.clone(), w.meaning.clone()))
    }

    /// Search knowledge for a natural-language query.
    ///
    /// The old implementation matched the WHOLE query as a substring, so
    /// "苹果用英语怎么说" never hit "apple". Now the query is tokenized:
    /// * English words (len>=2) → exact vocab lookup, then meaning search
    /// * Chinese 2-4 char n-grams → vocab meanings + textbook subject/
    ///   chapter/content, scored by token length (longer match = better)
    /// Results are ranked by score and capped so the prompt stays small.
    pub fn search(&self, query: &str) -> String {
        let q_lower = query.to_lowercase();
        let en_tokens = extract_english_tokens(&q_lower);
        let cjk_tokens = extract_cjk_ngrams(query);

        // score accumulators
        let mut vocab_scores: HashMap<usize, usize> = HashMap::new();
        let mut tb_scores: HashMap<usize, usize> = HashMap::new();

        // English: exact word hits are the strongest signal
        for t in &en_tokens {
            if let Some(&i) = self.word_index.get(t) {
                *vocab_scores.entry(i).or_insert(0) += 100 + t.len();
            }
        }
        // English substring in meaning — only for long tokens; short ones
        // ("not", "real") would substring-match half the dictionary.
        if vocab_scores.is_empty() {
            for t in &en_tokens {
                if t.len() < 5 {
                    continue;
                }
                for (i, w) in self.vocab.iter().enumerate() {
                    if w.word.to_lowercase().contains(t) {
                        *vocab_scores.entry(i).or_insert(0) += 10 + t.len();
                    }
                }
            }
        }
        // Chinese tokens: vocab meanings + textbook fields
        for t in &cjk_tokens {
            let score = t.chars().count() * t.chars().count(); // longer n-gram wins
            for (i, w) in self.vocab.iter().enumerate() {
                if w.meaning.contains(t) {
                    *vocab_scores.entry(i).or_insert(0) += score;
                }
            }
            for (i, tb) in self.textbooks.iter().enumerate() {
                if tb.chapter.contains(t) || tb.subject.contains(t) {
                    *tb_scores.entry(i).or_insert(0) += score * 3;
                } else if tb.content.contains(t) {
                    *tb_scores.entry(i).or_insert(0) += score;
                }
            }
        }

        // rank + cap: at most 5 vocab entries and 3 textbook entries
        let mut v: Vec<(usize, usize)> = vocab_scores.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut t: Vec<(usize, usize)> = tb_scores.into_iter().collect();
        t.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

        let mut results = Vec::new();
        for (i, _) in t.iter().take(3) {
            let tb = &self.textbooks[*i];
            results.push(format!(
                "📚 {} {} - {}\n   {}",
                tb.grade, tb.subject, tb.chapter,
                truncate_chars(&tb.content, 400)
            ));
        }
        for (i, _) in v.iter().take(5) {
            let w = &self.vocab[*i];
            let phone = if w.phonetic.is_empty() { String::new() } else { format!(" [{}]", w.phonetic) };
            let example = if w.example.is_empty() { String::new() } else { format!("\n   例: {}", w.example) };
            results.push(format!("📖 {}{} {}{}", w.word, phone, w.meaning, example));
        }
        results.join("\n\n")
    }

    /// Build a system prompt that includes knowledge context
    pub fn build_context_prompt(&self, user_message: &str) -> String {
        let knowledge = self.search(user_message);
        if knowledge.is_empty() {
            return String::new();
        }

        format!(
            "以下是与用户问题相关的知识库内容，请参考回答：\n\n{}\n\n请基于以上知识内容回答用户的问题。如果知识不够，诚实说明。",
            knowledge
        )
    }
}

/// English tokens: runs of ASCII letters (len >= 2), lowercased.
/// Underscores and digits count as word-internal so identifiers like
/// "zzzqqq_not_a_real_query" stay one token instead of matching "not"/"real".
fn extract_english_tokens(q_lower: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in q_lower.chars() {
        if c.is_ascii_alphabetic() || c == '_' || c.is_ascii_digit() {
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
    out.sort();
    out.dedup();
    out
}

/// Chinese candidate tokens: all 2-4 char n-grams of each CJK run.
/// Stopword-ish grams (question filler) are filtered so "怎么说" doesn't
/// match every vocab meaning containing "说".
fn extract_cjk_ngrams(query: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "怎么", "什么", "么说", "怎么说", "是什么", "是什", "意思", "思是", "意思是",
        "用英", "英语", "语怎", "英文", "文怎", "用英文", "英语怎", "英文怎",
        "告诉", "诉我", "告诉我", "知道", "道吗", "知道吗", "请问", "帮我", "一下",
        "这个", "那个", "可以", "能不", "不能", "能不能", "为什", "为什么", "么回",
        "回事", "么回事", "怎样", "如何", "多少", "哪些", "哪个", "哪里", "是不",
        "不是", "是不是", "有没", "没有", "有没有", "这个问", "个问题", "问题",
    ];
    let mut out = Vec::new();
    let mut run: Vec<char> = Vec::new();
    let mut flush = |run: &mut Vec<char>, out: &mut Vec<String>| {
        let chars = std::mem::take(run);
        let n = chars.len();
        for len in 2..=4.min(n) {
            for start in 0..=n - len {
                let gram: String = chars[start..start + len].iter().collect();
                if !STOP.contains(&gram.as_str()) {
                    out.push(gram);
                }
            }
        }
    };
    for c in query.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&c) {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
        }
    }
    flush(&mut run, &mut out);
    out.sort();
    out.dedup();
    out
}

/// Truncate to at most `max` Unicode scalar values, appending an ellipsis when
/// shortened. Slicing a `&str` by byte index would panic mid-character on CJK
/// text (3 bytes per char in UTF-8), so this counts chars instead.
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max).collect();
    format!("{}…", head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_from_dir_overrides_and_falls_back() {
        let dir = std::env::temp_dir().join(format!("pipig_kb_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 1. empty dir → built-in data
        let kb = KnowledgeBase::load_from_dir(dir.to_str().unwrap());
        assert!(kb.vocab.len() > 1000);
        // 2. valid override replaces vocab, textbooks stay built-in
        let custom = r#"[{"word":"piglet","phonetic":"/ˈpɪɡlət/","meaning":"小猪","example":"A piglet is a baby pig.","level":"小学"}]"#;
        std::fs::write(dir.join("vocab.json"), custom).unwrap();
        let kb = KnowledgeBase::load_from_dir(dir.to_str().unwrap());
        assert_eq!(kb.vocab.len(), 1);
        assert!(kb.search("piglet").contains("小猪"));
        assert!(kb.textbooks.len() > 50, "textbooks must fall back to built-in");
        // 3. corrupt override → fall back, never panic
        std::fs::write(dir.join("vocab.json"), "{not json!!").unwrap();
        let kb = KnowledgeBase::load_from_dir(dir.to_str().unwrap());
        assert!(kb.vocab.len() > 1000);
        // 4. empty-array override is rejected too (a truncated download)
        std::fs::write(dir.join("vocab.json"), "[]").unwrap();
        let kb = KnowledgeBase::load_from_dir(dir.to_str().unwrap());
        assert!(kb.vocab.len() > 1000);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_level_has_vocabulary() {
        let kb = KnowledgeBase::new();
        for level in ["小学", "初中", "高中", "CET4", "CET6"] {
            let words = kb.vocab_by_level(level);
            assert!(
                words.len() >= 100,
                "level {} has only {} words — too thin to be useful",
                level,
                words.len()
            );
        }
    }

    #[test]
    fn vocab_entries_are_complete() {
        let kb = KnowledgeBase::new();
        let mut with_phone = 0;
        let mut with_example = 0;
        for w in &kb.vocab {
            assert!(!w.word.trim().is_empty(), "empty word");
            assert!(!w.meaning.trim().is_empty(), "{} has no meaning", w.word);
            if !w.phonetic.is_empty() {
                assert!(
                    w.phonetic.starts_with('/') && w.phonetic.ends_with('/'),
                    "{} has a malformed phonetic: {}",
                    w.word, w.phonetic
                );
                with_phone += 1;
            }
            if !w.example.trim().is_empty() {
                with_example += 1;
            }
        }
        // Source dictionaries lack phonetics for some phrases/abbreviations;
        // require strong coverage rather than 100%.
        assert!(with_phone * 10 >= kb.vocab.len() * 8, "phonetic coverage < 80%");
        assert!(with_example * 10 >= kb.vocab.len() * 9, "example coverage < 90%");
    }

    #[test]
    fn search_finds_words_by_english_or_chinese() {
        let kb = KnowledgeBase::new();
        assert!(kb.search("apple").contains("苹果"));
        // Case-insensitive on the English side
        assert!(kb.search("APPLE").contains("苹果"));
        // And searchable from the Chinese meaning
        assert!(kb.search("苹果").contains("apple"));
    }

    #[test]
    fn search_handles_natural_language_questions() {
        let kb = KnowledgeBase::new();
        // The whole-sentence substring match used to miss all of these.
        let hit = kb.search("苹果用英语怎么说");
        assert!(hit.contains("apple"), "natural query missed apple: {}", hit);
        let hit = kb.search("environment是什么意思");
        assert!(hit.contains("环境"), "natural query missed environment: {}", hit);
        let hit = kb.search("帮我查一下勾股定理");
        assert!(hit.contains("勾股"), "natural query missed 勾股定理: {}", hit);
    }

    #[test]
    fn search_finds_textbook_content() {
        let kb = KnowledgeBase::new();
        let hit = kb.search("元谋人");
        assert!(hit.contains("170万年"), "textbook search missed: {}", hit);
    }

    #[test]
    fn search_covers_all_subjects() {
        let kb = KnowledgeBase::new();
        for (query, needle) in [
            ("咏柳", "贺知章"),
            ("光合作用", "叶绿体"),
            ("欧姆定律", "I=U/R"),
            ("辛亥革命", "武昌"),
            ("秦岭淮河", "800"),
            ("元素周期律", "同周期"),
        ] {
            let hit = kb.search(query);
            assert!(hit.contains(needle), "query {:?} missed {:?}", query, needle);
        }
    }

    #[test]
    fn search_returns_empty_for_unknown_query() {
        let kb = KnowledgeBase::new();
        assert_eq!(kb.search("zzzqqq_not_a_real_query"), "");
    }

    #[test]
    fn context_prompt_is_empty_when_nothing_matches() {
        let kb = KnowledgeBase::new();
        assert_eq!(kb.build_context_prompt("zzzqqq_not_a_real_query"), "");
    }

    #[test]
    fn context_prompt_wraps_matched_knowledge() {
        let kb = KnowledgeBase::new();
        let prompt = kb.build_context_prompt("apple");
        assert!(prompt.contains("知识库"));
        assert!(prompt.contains("苹果"));
    }

    #[test]
    fn context_prompt_stays_bounded() {
        let kb = KnowledgeBase::new();
        // A query hitting many entries must not blow up the LLM prompt.
        let prompt = kb.build_context_prompt("的");
        assert!(prompt.chars().count() < 3000, "prompt too long: {}", prompt.chars().count());
    }

    #[test]
    fn random_quiz_returns_a_real_pair() {
        let kb = KnowledgeBase::new();
        // Sample several times: randomness must always yield a valid pair
        for _ in 0..20 {
            let (word, meaning) = kb.random_quiz("小学").expect("no quiz generated");
            assert!(!word.is_empty());
            assert!(!meaning.is_empty());
            // The pair must actually exist together in the vocabulary
            assert!(
                kb.vocab.iter().any(|w| w.word == word && w.meaning == meaning),
                "quiz pair {:?} not found in vocab",
                (word, meaning)
            );
        }
    }

    #[test]
    fn random_quiz_handles_unknown_level() {
        let kb = KnowledgeBase::new();
        assert!(kb.random_quiz("博士后").is_none());
    }

    #[test]
    fn truncate_is_char_safe_on_cjk() {
        // Regression: slicing by byte index panicked mid-character on Chinese
        // text (3 bytes per char), crashing any textbook search hit.
        let s = "元".repeat(500);
        let out = truncate_chars(&s, 200);
        assert_eq!(out.chars().count(), 201); // 200 chars + ellipsis
        assert!(out.ends_with('…'));
    }

    #[test]
    fn truncate_leaves_short_strings_alone() {
        assert_eq!(truncate_chars("hello", 200), "hello");
        assert_eq!(truncate_chars("你好", 200), "你好");
        assert_eq!(truncate_chars("", 200), "");
    }

    #[test]
    fn every_textbook_entry_is_searchable_without_panicking() {
        // Exercise the truncation path across the whole built-in corpus.
        // Needle = first 3 CJK chars of the content (punctuation-free).
        let kb = KnowledgeBase::new();
        for t in &kb.textbooks {
            let needle: String = t.content.chars()
                .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
                .take(3)
                .collect();
            if needle.chars().count() < 2 {
                continue;
            }
            let hit = kb.search(&needle);
            assert!(!hit.is_empty(), "search for {:?} found nothing", needle);
        }
    }
}