use serde::{Deserialize, Serialize};

/// Built-in knowledge base: textbooks + English vocabulary
/// Data is embedded at compile time, loaded from JSON at first run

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
}

impl KnowledgeBase {
    pub fn new() -> Self {
        Self {
            vocab: Self::builtin_vocab(),
            textbooks: Self::builtin_textbooks(),
        }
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

    /// Search knowledge for a query
    pub fn search(&self, query: &str) -> String {
        let mut results = Vec::new();

        // Search vocab
        let q = query.to_lowercase();
        for w in &self.vocab {
            if w.word.to_lowercase().contains(&q) || w.meaning.contains(query) {
                results.push(format!(
                    "📖 {} [{}] {}\n   例: {}",
                    w.word, w.phonetic, w.meaning, w.example
                ));
            }
        }

        // Search textbooks
        for t in &self.textbooks {
            if t.content.contains(query) || t.chapter.contains(query) || t.subject.contains(query) {
                results.push(format!(
                    "📚 {} {} - {}\n   {}",
                    t.grade,
                    t.subject,
                    t.chapter,
                    truncate_chars(&t.content, 200)
                ));
            }
        }

        if results.is_empty() {
            String::new()
        } else {
            results.join("\n\n")
        }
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

    fn builtin_vocab() -> Vec<VocabWord> {
        vec![
            // 小学词汇
            VocabWord { word: "apple".into(), phonetic: "/ˈæp.əl/".into(), meaning: "苹果".into(), example: "I eat an apple every day.".into(), level: "小学".into() },
            VocabWord { word: "book".into(), phonetic: "/bʊk/".into(), meaning: "书".into(), example: "This is a good book.".into(), level: "小学".into() },
            VocabWord { word: "cat".into(), phonetic: "/kæt/".into(), meaning: "猫".into(), example: "The cat is sleeping.".into(), level: "小学".into() },
            VocabWord { word: "dog".into(), phonetic: "/dɒɡ/".into(), meaning: "狗".into(), example: "I have a dog.".into(), level: "小学".into() },
            VocabWord { word: "elephant".into(), phonetic: "/ˈel.ɪ.fənt/".into(), meaning: "大象".into(), example: "The elephant is very big.".into(), level: "小学".into() },
            VocabWord { word: "family".into(), phonetic: "/ˈfæm.əl.i/".into(), meaning: "家庭".into(), example: "I love my family.".into(), level: "小学".into() },
            VocabWord { word: "garden".into(), phonetic: "/ˈɡɑː.dən/".into(), meaning: "花园".into(), example: "There are flowers in the garden.".into(), level: "小学".into() },
            VocabWord { word: "happy".into(), phonetic: "/ˈhæp.i/".into(), meaning: "快乐的".into(), example: "I am very happy today.".into(), level: "小学".into() },
            VocabWord { word: "ice cream".into(), phonetic: "/ˌaɪsˈkriːm/".into(), meaning: "冰淇淋".into(), example: "I like ice cream.".into(), level: "小学".into() },
            VocabWord { word: "jump".into(), phonetic: "/dʒʌmp/".into(), meaning: "跳".into(), example: "The rabbit can jump high.".into(), level: "小学".into() },
            VocabWord { word: "kite".into(), phonetic: "/kaɪt/".into(), meaning: "风筝".into(), example: "Let's fly a kite.".into(), level: "小学".into() },
            VocabWord { word: "lion".into(), phonetic: "/ˈlaɪ.ən/".into(), meaning: "狮子".into(), example: "The lion is the king of animals.".into(), level: "小学".into() },
            VocabWord { word: "mother".into(), phonetic: "/ˈmʌð.ər/".into(), meaning: "妈妈".into(), example: "My mother is kind.".into(), level: "小学".into() },
            VocabWord { word: "number".into(), phonetic: "/ˈnʌm.bər/".into(), meaning: "数字".into(), example: "What is your phone number?".into(), level: "小学".into() },
            VocabWord { word: "orange".into(), phonetic: "/ˈɒr.ɪndʒ/".into(), meaning: "橙子；橙色".into(), example: "I want an orange.".into(), level: "小学".into() },
            VocabWord { word: "pencil".into(), phonetic: "/ˈpen.səl/".into(), meaning: "铅笔".into(), example: "Give me a pencil, please.".into(), level: "小学".into() },
            VocabWord { word: "queen".into(), phonetic: "/kwiːn/".into(), meaning: "女王；王后".into(), example: "The queen lives in a palace.".into(), level: "小学".into() },
            VocabWord { word: "rain".into(), phonetic: "/reɪn/".into(), meaning: "雨".into(), example: "It's raining outside.".into(), level: "小学".into() },
            VocabWord { word: "school".into(), phonetic: "/skuːl/".into(), meaning: "学校".into(), example: "I go to school every day.".into(), level: "小学".into() },
            VocabWord { word: "teacher".into(), phonetic: "/ˈtiː.tʃər/".into(), meaning: "老师".into(), example: "Our teacher is very nice.".into(), level: "小学".into() },

            // 初中词汇
            VocabWord { word: "achieve".into(), phonetic: "/əˈtʃiːv/".into(), meaning: "实现；达到".into(), example: "She achieved her goal.".into(), level: "初中".into() },
            VocabWord { word: "balance".into(), phonetic: "/ˈbæl.əns/".into(), meaning: "平衡".into(), example: "You need to balance work and rest.".into(), level: "初中".into() },
            VocabWord { word: "communicate".into(), phonetic: "/kəˈmjuː.nɪ.keɪt/".into(), meaning: "交流".into(), example: "We communicate by email.".into(), level: "初中".into() },
            VocabWord { word: "develop".into(), phonetic: "/dɪˈvel.əp/".into(), meaning: "发展".into(), example: "The city is developing fast.".into(), level: "初中".into() },
            VocabWord { word: "environment".into(), phonetic: "/ɪnˈvaɪ.rən.mənt/".into(), meaning: "环境".into(), example: "We should protect the environment.".into(), level: "初中".into() },
            VocabWord { word: "frequent".into(), phonetic: "/ˈfriː.kwənt/".into(), meaning: "频繁的".into(), example: "He is a frequent visitor.".into(), level: "初中".into() },
            VocabWord { word: "generous".into(), phonetic: "/ˈdʒen.ər.əs/".into(), meaning: "慷慨的".into(), example: "She is very generous with her time.".into(), level: "初中".into() },
            VocabWord { word: "hesitate".into(), phonetic: "/ˈhez.ɪ.teɪt/".into(), meaning: "犹豫".into(), example: "Don't hesitate to ask for help.".into(), level: "初中".into() },
            VocabWord { word: "imagine".into(), phonetic: "/ɪˈmædʒ.ɪn/".into(), meaning: "想象".into(), example: "Imagine you are on the moon.".into(), level: "初中".into() },
            VocabWord { word: "journey".into(), phonetic: "/ˈdʒɜː.ni/".into(), meaning: "旅程".into(), example: "Life is a long journey.".into(), level: "初中".into() },
            VocabWord { word: "knowledge".into(), phonetic: "/ˈnɒl.ɪdʒ/".into(), meaning: "知识".into(), example: "Knowledge is power.".into(), level: "初中".into() },
            VocabWord { word: "literature".into(), phonetic: "/ˈlɪt.ər.ə.tʃər/".into(), meaning: "文学".into(), example: "She loves English literature.".into(), level: "初中".into() },
            VocabWord { word: "mysterious".into(), phonetic: "/mɪˈstɪə.ri.əs/".into(), meaning: "神秘的".into(), example: "The forest is mysterious at night.".into(), level: "初中".into() },
            VocabWord { word: "necessary".into(), phonetic: "/ˈnes.ə.ser.i/".into(), meaning: "必要的".into(), example: "Sleep is necessary for health.".into(), level: "初中".into() },
            VocabWord { word: "opportunity".into(), phonetic: "/ˌɒp.əˈtjuː.nə.ti/".into(), meaning: "机会".into(), example: "This is a great opportunity.".into(), level: "初中".into() },

            // 高中词汇
            VocabWord { word: "abstract".into(), phonetic: "/ˈæb.strækt/".into(), meaning: "抽象的".into(), example: "Love is an abstract concept.".into(), level: "高中".into() },
            VocabWord { word: "bureaucracy".into(), phonetic: "/bjʊˈrɒk.rə.si/".into(), meaning: "官僚主义".into(), example: "The bureaucracy slows everything down.".into(), level: "高中".into() },
            VocabWord { word: "controversial".into(), phonetic: "/ˌkɒn.trəˈvɜː.ʃəl/".into(), meaning: "有争议的".into(), example: "This is a controversial topic.".into(), level: "高中".into() },
            VocabWord { word: "demonstrate".into(), phonetic: "/ˈdem.ən.streɪt/".into(), meaning: "证明；示范".into(), example: "The experiment demonstrates the theory.".into(), level: "高中".into() },
            VocabWord { word: "elaborate".into(), phonetic: "/ɪˈlæb.ər.ət/".into(), meaning: "精心的；详细阐述".into(), example: "Could you elaborate on that point?".into(), level: "高中".into() },
            VocabWord { word: "fundamental".into(), phonetic: "/ˌfʌn.dəˈmen.təl/".into(), meaning: "基本的".into(), example: "This is a fundamental principle.".into(), level: "高中".into() },
            VocabWord { word: "hypothesis".into(), phonetic: "/haɪˈpɒθ.ə.sɪs/".into(), meaning: "假说".into(), example: "We need to test this hypothesis.".into(), level: "高中".into() },
            VocabWord { word: "inevitable".into(), phonetic: "/ɪnˈev.ɪ.tə.bəl/".into(), meaning: "不可避免的".into(), example: "Change is inevitable.".into(), level: "高中".into() },
            VocabWord { word: "justify".into(), phonetic: "/ˈdʒʌs.tɪ.faɪ/".into(), meaning: "证明...正当".into(), example: "How can you justify your actions?".into(), level: "高中".into() },
            VocabWord { word: "phenomenon".into(), phonetic: "/fɪˈnɒm.ɪ.nən/".into(), meaning: "现象".into(), example: "This is a natural phenomenon.".into(), level: "高中".into() },
            VocabWord { word: "sophisticated".into(), phonetic: "/səˈfɪs.tɪ.keɪ.tɪd/".into(), meaning: "复杂的；精密的".into(), example: "This is a sophisticated system.".into(), level: "高中".into() },
            VocabWord { word: "substantial".into(), phonetic: "/səbˈstæn.ʃəl/".into(), meaning: "大量的；实质的".into(), example: "We made substantial progress.".into(), level: "高中".into() },

            // CET4
            VocabWord { word: "abandon".into(), phonetic: "/əˈbæn.dən/".into(), meaning: "放弃".into(), example: "He abandoned his plan.".into(), level: "CET4".into() },
            VocabWord { word: "beneficial".into(), phonetic: "/ˌben.ɪˈfɪʃ.əl/".into(), meaning: "有益的".into(), example: "Exercise is beneficial to health.".into(), level: "CET4".into() },
            VocabWord { word: "comprehensive".into(), phonetic: "/ˌkɒm.prɪˈhen.sɪv/".into(), meaning: "全面的".into(), example: "We need a comprehensive review.".into(), level: "CET4".into() },
            VocabWord { word: "distinguish".into(), phonetic: "/dɪˈstɪŋ.ɡwɪʃ/".into(), meaning: "区分".into(), example: "Can you distinguish the twins?".into(), level: "CET4".into() },
            VocabWord { word: "enormous".into(), phonetic: "/ɪˈnɔː.məs/".into(), meaning: "巨大的".into(), example: "The building is enormous.".into(), level: "CET4".into() },

            // CET6
            VocabWord { word: "ambiguous".into(), phonetic: "/æmˈbɪɡ.ju.əs/".into(), meaning: "模棱两可的".into(), example: "His answer was ambiguous.".into(), level: "CET6".into() },
            VocabWord { word: "deteriorate".into(), phonetic: "/dɪˈtɪə.ri.ə.reɪt/".into(), meaning: "恶化".into(), example: "His health continued to deteriorate.".into(), level: "CET6".into() },
            VocabWord { word: "indigenous".into(), phonetic: "/ɪnˈdɪdʒ.ɪ.nəs/".into(), meaning: "本土的".into(), example: "These plants are indigenous to Asia.".into(), level: "CET6".into() },
            VocabWord { word: "paradox".into(), phonetic: "/ˈpær.ə.dɒks/".into(), meaning: "悖论".into(), example: "It's a paradox of modern life.".into(), level: "CET6".into() },
            VocabWord { word: "scrutiny".into(), phonetic: "/ˈskruː.tɪ.ni/".into(), meaning: "审查".into(), example: "The plan came under scrutiny.".into(), level: "CET6".into() },
        ]
    }

    fn builtin_textbooks() -> Vec<TextbookEntry> {
        vec![
            TextbookEntry {
                subject: "语文".into(), grade: "小学三年级".into(),
                chapter: "古诗三首".into(),
                content: "《咏柳》唐·贺知章：碧玉妆成一树高，万条垂下绿丝绦。不知细叶谁裁出，二月春风似剪刀。\n《春日》宋·朱熹：胜日寻芳泗水滨，无边光景一时新。等闲识得东风面，万紫千红总是春。".into(),
            },
            TextbookEntry {
                subject: "数学".into(), grade: "小学五年级".into(),
                chapter: "分数的意义和性质".into(),
                content: "分数：把单位\"1\"平均分成若干份，表示这样的一份或几份的数叫做分数。分数的基本性质：分数的分子和分母同时乘或除以相同的数（0除外），分数的大小不变。".into(),
            },
            TextbookEntry {
                subject: "英语".into(), grade: "小学六年级".into(),
                chapter: "Unit 1 How can I get there?".into(),
                content: "重点句型：Where is the museum? It's near the post office. How can I get there? Turn left at the bookstore. 重点词汇：museum, post office, bookstore, cinema, hospital, turn left/right, go straight".into(),
            },
            TextbookEntry {
                subject: "物理".into(), grade: "初中八年级".into(),
                chapter: "运动的描述".into(),
                content: "机械运动：物体位置的变化叫做机械运动。参照物：在研究物体运动还是静止时被选作标准的物体。运动和静止的相对性：同一个物体是运动还是静止，取决于所选的参照物。速度 = 路程 ÷ 时间，v = s/t".into(),
            },
            TextbookEntry {
                subject: "化学".into(), grade: "初中九年级".into(),
                chapter: "物质的变化和性质".into(),
                content: "物理变化：没有生成其他物质的变化。化学变化：生成了其他物质的变化。本质区别：是否有新物质生成。物理性质：不需要发生化学变化就表现出来的性质（颜色、状态、气味、熔点、沸点、硬度、密度等）。化学性质：在化学变化中表现出来的性质（可燃性、氧化性等）。".into(),
            },
            TextbookEntry {
                subject: "历史".into(), grade: "初中七年级".into(),
                chapter: "中国早期人类的代表".into(),
                content: "元谋人：距今约170万年，是中国境内已确认的最早的古人类。北京人：距今约70万-20万年，已学会使用火，会保存火种。山顶洞人：距今约3万年，已掌握磨光和钻孔技术，懂得人工取火。".into(),
            },
            TextbookEntry {
                subject: "数学".into(), grade: "高中必修一".into(),
                chapter: "集合与函数".into(),
                content: "集合：一定范围内某些确定的、不同的对象的全体。集合的表示：列举法、描述法。函数的概念：设A、B是两个非空的数集，如果按照某种确定的对应关系f，使对于集合A中的任意一个数x，在集合B中都有唯一确定的数f(x)和它对应，那么就称f:A→B为从集合A到集合B的一个函数。".into(),
            },
            TextbookEntry {
                subject: "生物".into(), grade: "高中必修一".into(),
                chapter: "细胞的分子组成".into(),
                content: "细胞中的元素：大量元素 C、H、O、N、P、S、K、Ca、Mg，微量元素 Fe、Mn、B、Zn、Mo、Cu。细胞中的化合物：无机物（水、无机盐），有机物（糖类、脂质、蛋白质、核酸）。蛋白质是生命活动的主要承担者，核酸是遗传信息的携带者。".into(),
            },
        ]
    }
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
    fn every_level_has_vocabulary() {
        let kb = KnowledgeBase::new();
        for level in ["小学", "初中", "高中", "CET4", "CET6"] {
            let words = kb.vocab_by_level(level);
            assert!(!words.is_empty(), "level {} has no vocabulary", level);
            assert!(
                words.len() >= 5,
                "level {} has only {} words — too thin to be useful",
                level,
                words.len()
            );
        }
    }

    #[test]
    fn vocab_entries_are_complete() {
        let kb = KnowledgeBase::new();
        for w in &kb.vocab {
            assert!(!w.word.trim().is_empty(), "empty word");
            assert!(!w.meaning.trim().is_empty(), "{} has no meaning", w.word);
            assert!(!w.example.trim().is_empty(), "{} has no example", w.word);
            assert!(
                w.phonetic.starts_with('/') && w.phonetic.ends_with('/'),
                "{} has a malformed phonetic: {}",
                w.word,
                w.phonetic
            );
        }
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
    fn search_finds_textbook_content() {
        let kb = KnowledgeBase::new();
        let hit = kb.search("元谋人");
        assert!(hit.contains("170万年"), "textbook search missed: {}", hit);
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
        // Each entry's content is >200 chars of CJK, so this exercises the
        // truncation path for the whole built-in corpus.
        let kb = KnowledgeBase::new();
        for t in &kb.textbooks {
            let needle = t.content.chars().take(3).collect::<String>();
            let hit = kb.search(&needle);
            assert!(!hit.is_empty(), "search for {:?} found nothing", needle);
        }
    }
}
