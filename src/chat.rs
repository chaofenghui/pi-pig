use crate::config::{Config, Language, Message, Role};
use crate::evolution::{Activity, Evolution, ACCESSORIES};
use crate::knowledge::KnowledgeBase;
use crate::llm::LlmClient;
use crate::memory::{self, UserProfile};
use std::sync::{Arc, Mutex};

/// Shared handle to the growth state, so the UI thread (which draws accessories
/// and celebrates level-ups) and the chat engine (which reads the persona)
/// always see the same data rather than two divergent copies.
pub type SharedEvo = Arc<Mutex<Evolution>>;

/// Background learner — fetches knowledge from GitHub repos
pub struct Learner {
    client: reqwest::Client,
    knowledge_dir: std::path::PathBuf,
}

impl Learner {
    pub fn new() -> Self {
        let mut path = dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        path.push("pi-agent");
        path.push("learned");
        std::fs::create_dir_all(&path).ok();
        Self {
            client: reqwest::Client::new(),
            knowledge_dir: path,
        }
    }

    /// Fetch raw content from a GitHub file URL
    pub async fn fetch_github_file(&self, url: &str) -> Result<String, String> {
        // Convert github.com URL to raw.githubusercontent.com
        let raw_url = url
            .replace("github.com", "raw.githubusercontent.com")
            .replace("/blob/", "/");

        let resp = self.client
            .get(&raw_url)
            .header("User-Agent", "PiAgent/0.3")
            .send()
            .await
            .map_err(|e| format!("Fetch failed: {}", e))?;

        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }

        resp.text().await.map_err(|e| format!("Read body: {}", e))
    }

    /// Learn from a GitHub repo README or specific file
    pub async fn learn_from_url(&self, url: &str, topic: &str) -> Result<String, String> {
        let content = self.fetch_github_file(url).await?;

        // Save to local knowledge
        let filename = format!("{}.txt", topic.replace(['/', ' ', '\\'], "_"));
        let path = self.knowledge_dir.join(&filename);
        std::fs::write(&path, &content).ok();

        let preview: String = content.chars().take(500).collect();
        Ok(format!(
            "已学习「{}」({} 字)\n预览: {}...",
            topic,
            content.len(),
            preview
        ))
    }

    /// List all learned files
    pub fn list_learned(&self) -> Vec<String> {
        let mut result = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.knowledge_dir) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    result.push(name.to_string());
                }
            }
        }
        result
    }

    /// Search learned knowledge
    pub fn search_learned(&self, query: &str) -> String {
        let mut results = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.knowledge_dir) {
            for entry in entries.flatten() {
                if let Ok(content) = std::fs::read_to_string(entry.path()) {
                    if content.contains(query) {
                        let name = entry.file_name().to_string_lossy().to_string();
                        let preview: String = content.chars().take(200).collect();
                        results.push(format!("📂 {}: {}...", name, preview));
                    }
                }
            }
        }
        results.join("\n\n")
    }
}

/// Chat engine — processes user messages and generates responses
pub struct ChatEngine {
    pub llm: LlmClient,
    pub knowledge: KnowledgeBase,
    pub learner: Learner,
    pub history: Vec<Message>,
    pub rt: tokio::runtime::Runtime,
    /// Long-term memory about the user, persisted to disk
    pub profile: UserProfile,
    /// Growth state, shared with the UI thread
    pub evolution: SharedEvo,
    /// Pending quiz answer, so "答案" can reveal it
    pending_quiz: Option<(String, String)>,
    /// Exchanges since the last memory extraction
    turns_since_extract: u32,
}

impl ChatEngine {
    pub fn new(evolution: SharedEvo) -> Self {
        Self {
            llm: LlmClient::new(),
            knowledge: KnowledgeBase::new(),
            learner: Learner::new(),
            history: Vec::new(),
            rt: tokio::runtime::Runtime::new().unwrap(),
            profile: UserProfile::load(),
            evolution,
            pending_quiz: None,
            turns_since_extract: 0,
        }
    }

    /// Process a user message, return assistant response
    pub fn process(&mut self, config: &Config, input: &str) -> String {
        let input = input.trim().to_string();
        if input.is_empty() {
            return match config.language {
                Language::Chinese => "你想聊什么呀？🐷".to_string(),
                Language::English => "What would you like to talk about? 🐷".to_string(),
            };
        }

        // Handle special commands
        if input.starts_with("/quiz") {
            return self.handle_quiz(&input, config.language);
        }
        // Voice-first: spoken phrases map to the same commands, so the user
        // never needs to type a slash command.
        let spoken = input.trim_end_matches(['。', '！', '？', '.', '!', '?']);
        let zh = config.language == Language::Chinese;
        if spoken.contains("测验") || spoken.contains("考考我") || spoken.eq_ignore_ascii_case("quiz") {
            return self.handle_quiz(&format!("/quiz {}", spoken), config.language);
        }
        if spoken.contains("单词") || spoken.contains("词汇") || spoken.eq_ignore_ascii_case("vocab") || spoken.eq_ignore_ascii_case("word list") {
            return self.handle_vocab(&format!("/vocab {}", spoken), config.language);
        }
        if spoken.contains("几级") || spoken.contains("成长") || spoken.contains("等级") || spoken.eq_ignore_ascii_case("level") {
            return self.evolution.lock().unwrap().status_card(!zh);
        }
        if spoken.contains("记得什么") || spoken.contains("记住了什么") || spoken.contains("我的记忆") || spoken.eq_ignore_ascii_case("memory") {
            return self.show_memory(config.language);
        }
        if spoken.contains("清空记忆") || spoken.contains("忘记我") {
            self.profile.clear();
            return if zh { "🐷 记忆已清空，我们重新认识一下吧！".to_string() } else { "🐷 Memory cleared — let's start fresh!".to_string() };
        }
        if spoken.contains("装扮") || spoken.contains("穿什么") || spoken.eq_ignore_ascii_case("wear") {
            return self.handle_wear(&format!("/wear {}", spoken), config.language);
        }
        if input.starts_with("/learned") {
            return self.handle_learned(config.language);
        }
        if input.starts_with("/learn") {
            return self.handle_learn(&input);
        }
        if input.starts_with("/vocab") {
            return self.handle_vocab(&input, config.language);
        }
        if input == "/memory" {
            return self.show_memory(config.language);
        }
        if input == "/level" || input == "/stats" || input == "/成长" {
            let en = config.language == Language::English;
            return self.evolution.lock().unwrap().status_card(en);
        }
        if input.starts_with("/wear") {
            return self.handle_wear(&input, config.language);
        }
        if input == "/forget" {
            self.profile.clear();
            return match config.language {
                Language::Chinese => "🐷 记忆已清空，我们重新认识一下吧！".to_string(),
                Language::English => "🐷 Memory cleared — let's start fresh!".to_string(),
            };
        }
        if input == "/help" || input == "帮助" || input.eq_ignore_ascii_case("help") {
            return self.help_text(config.language);
        }
        // A quiz is pending: treat this input as the user's guess.
        if self.pending_quiz.is_some() && !input.starts_with('/') {
            return self.handle_quiz_answer(&input, config.language);
        }

        // Friendly first-run guidance instead of a raw HTTP 401 from the API.
        if config.api_key().trim().is_empty() {
            return match config.language {
                Language::Chinese => "🔑 还没配置 API Key 哦～\n右键小猪 → ⚙ 设置，填入 DeepSeek 或阿里云的 Key 就能聊天啦！\n（/vocab、/quiz 等学习功能不需要 Key）".to_string(),
                Language::English => "🔑 No API key yet!\nRight-click the pig → ⚙ Settings and paste your DeepSeek or DashScope key.\n(/vocab, /quiz and other study tools work without a key)".to_string(),
            };
        }

        // Add user message to history
        self.history.push(Message {
            role: Role::User,
            content: input.clone(),
        });

        let system = self.build_system_prompt(config, &input);

        // Call LLM
        let response = match self.rt.block_on(self.llm.chat(config, &self.history, Some(&system))) {
            Ok(reply) => reply,
            Err(e) => match config.language {
                Language::Chinese => format!("哎呀，出了点问题: {}", e),
                Language::English => format!("Oops, something went wrong: {}", e),
            },
        };

        self.history.push(Message {
            role: Role::Assistant,
            content: response.clone(),
        });

        // Keep history manageable
        if self.history.len() > 40 {
            self.history.drain(..20);
        }

        // Count the exchange; the caller runs extraction *after* showing the
        // reply, so the extra LLM round-trip never delays the answer.
        if config.memory_enabled {
            self.turns_since_extract += 1;
        }

        response
    }

    /// System prompt: persona + reply language + long-term memory + knowledge hits
    fn build_system_prompt(&self, config: &Config, input: &str) -> String {
        let mut system = match config.language {
            Language::Chinese => String::from(
                "你是一只可爱的桌面小猪宠物，名叫 Pi Pig 🐷。你聪明、幽默、温暖。\
                 你可以辅导小主人学习，包括语文、数学、英语等科目。\
                 回答要简洁有趣，适合在聊天气泡中显示。偶尔用一些可爱的表情。\
                 始终用中文回答。",
            ),
            Language::English => String::from(
                "You are a cute desktop piglet pet named Pi Pig 🐷 — smart, humorous and warm. \
                 You tutor your young owner in school subjects including Chinese, maths and English. \
                 Keep answers concise and fun, suitable for a small chat bubble. \
                 Use a cute emoji now and then. Always answer in English.",
            ),
        };

        if config.memory_enabled && !self.profile.is_empty() {
            let mem = match config.language {
                Language::Chinese => self.profile.to_system_prompt(),
                Language::English => self.profile.to_system_prompt_en(),
            };
            if !mem.is_empty() {
                system.push_str("\n\n");
                system.push_str(&mem);
            }
        }

        // Growth persona: the pig's maturity and its real shared history with
        // the user. This is what makes "getting smarter" visible in conversation
        // rather than only as a number in /level.
        {
            let evo = self.evolution.lock().unwrap();
            system.push_str(&evo.persona_prompt(config.language == Language::English));
        }

        let knowledge_context = self.knowledge.build_context_prompt(input);
        if !knowledge_context.is_empty() {
            system.push('\n');
            system.push_str(&knowledge_context);
        }

        let learned = self.learner.search_learned(input);
        if !learned.is_empty() {
            system.push_str("\n\n已学习的知识：\n");
            system.push_str(&learned);
        }

        system
    }

    /// Cheaply decide whether memory extraction is due and, if so, build the
    /// prompt. Holds no network call, so it is safe under the chat lock.
    /// Returns the config to use for the background request.
    pub fn take_memory_job(&mut self, config: &Config) -> Option<(String, Config)> {
        if !config.memory_enabled || self.turns_since_extract < 4 {
            return None;
        }
        self.turns_since_extract = 0;

        let recent: String = self
            .history
            .iter()
            .rev()
            .take(16)
            .rev()
            .map(|m| {
                let who = match m.role {
                    Role::User => "User",
                    Role::Assistant => "Assistant",
                };
                format!("{}: {}", who, m.content)
            })
            .collect::<Vec<_>>()
            .join("\n");

        let prompt = match config.language {
            Language::Chinese => memory::extraction_prompt(&recent, &self.profile),
            Language::English => memory::extraction_prompt_en(&recent, &self.profile),
        };

        Some((prompt, config.clone()))
    }

    /// Merge an extraction result into the persisted profile (fast, no I/O
    /// beyond writing the small memory file).
    pub fn apply_memory_result(&mut self, reply: &str) {
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        memory::merge_extraction(&mut self.profile, reply, &date);
    }

    fn show_memory(&self, lang: Language) -> String {
        if self.profile.is_empty() {
            return match lang {
                Language::Chinese => "🐷 我还没有记住关于你的事情，多聊几句吧！".to_string(),
                Language::English => "🐷 I haven't learned anything about you yet — let's chat!".to_string(),
            };
        }

        let mut out = String::new();
        match lang {
            Language::Chinese => {
                out.push_str("🐷 我记住的关于你的事：\n");
                if !self.profile.preferences.is_empty() {
                    out.push_str("\n【偏好】\n");
                    for p in &self.profile.preferences {
                        out.push_str(&format!("  · {}\n", p));
                    }
                }
                if !self.profile.facts.is_empty() {
                    out.push_str("\n【画像】\n");
                    for f in &self.profile.facts {
                        out.push_str(&format!("  · {}\n", f));
                    }
                }
                out.push_str("\n输入 /forget 可以清空记忆。");
            }
            Language::English => {
                out.push_str("🐷 What I remember about you:\n");
                if !self.profile.preferences.is_empty() {
                    out.push_str("\n[Preferences]\n");
                    for p in &self.profile.preferences {
                        out.push_str(&format!("  · {}\n", p));
                    }
                }
                if !self.profile.facts.is_empty() {
                    out.push_str("\n[Profile]\n");
                    for f in &self.profile.facts {
                        out.push_str(&format!("  · {}\n", f));
                    }
                }
                out.push_str("\nType /forget to clear my memory.");
            }
        }
        out
    }

    /// `/wear <id>` or `/wear` to list unlocked accessories and toggle them.
    fn handle_wear(&mut self, input: &str, lang: Language) -> String {
        let arg = input.trim_start_matches("/wear").trim();

        // Bare /wear -> list everything with its unlock status
        if arg.is_empty() {
            let evo = self.evolution.lock().unwrap();
            let level = evo.level;
            let worn = evo.worn_accessories();
            let mut out = match lang {
                Language::Chinese => format!("🐷 装扮列表（你现在 Lv.{}）\n", level),
                Language::English => format!("🐷 Accessories (you are Lv.{})\n", level),
            };
            for a in ACCESSORIES {
                let unlocked = level >= a.level;
                let on = worn.contains(&a.id);
                let name = if lang == Language::English { a.name_en } else { a.name_zh };
                let mark = if !unlocked {
                    "🔒"
                } else if on {
                    "✅"
                } else {
                    "⬜"
                };
                let tail = if unlocked {
                    String::new()
                } else if lang == Language::English {
                    format!("  (Lv.{})", a.level)
                } else {
                    format!("  （Lv.{} 解锁）", a.level)
                };
                out.push_str(&format!("  {} {}{}\n", mark, name, tail));
            }
            out.push_str(match lang {
                Language::Chinese => "\n输入 /wear <名字> 可以穿上或脱下。\n同一时间只会戴一顶帽子。",
                Language::English => "\nType /wear <name> to put one on or take it off.\nOnly one hat is worn at a time.",
            });
            return out;
        }

        // Resolve the argument to an accessory id, accepting either the id or
        // the localized display name.
        let lower = arg.to_lowercase();
        let found = ACCESSORIES.iter().find(|a| {
            a.id.eq_ignore_ascii_case(arg)
                || a.name_zh == arg
                || a.name_en.to_lowercase() == lower
        });

        let Some(acc) = found else {
            return match lang {
                Language::Chinese => format!("🐷 没有叫「{}」的装扮，输入 /wear 看看列表吧。", arg),
                Language::English => format!("🐷 No accessory called \"{}\" — try /wear to see the list.", arg),
            };
        };

        let mut evo = self.evolution.lock().unwrap();
        match evo.toggle_accessory(acc.id) {
            Some(true) => {
                evo.save();
                let name = if lang == Language::English { acc.name_en } else { acc.name_zh };
                match lang {
                    Language::Chinese => format!("🐷 戴上{}啦！好看吗？✨", name),
                    Language::English => format!("🐷 Putting on the {}! How do I look? ✨", name),
                }
            }
            Some(false) => {
                evo.save();
                let name = if lang == Language::English { acc.name_en } else { acc.name_zh };
                match lang {
                    Language::Chinese => format!("🐷 把{}收起来了。", name),
                    Language::English => format!("🐷 Took off the {}.", name),
                }
            }
            None => {
                let name = if lang == Language::English { acc.name_en } else { acc.name_zh };
                match lang {
                    Language::Chinese => format!(
                        "🔒 {} 要 Lv.{} 才能解锁，你现在 Lv.{}，继续加油！",
                        name, acc.level, evo.level
                    ),
                    Language::English => format!(
                        "🔒 {} unlocks at Lv.{} — you are Lv.{}. Keep going!",
                        name, acc.level, evo.level
                    ),
                }
            }
        }
    }

    fn handle_quiz(&mut self, input: &str, lang: Language) -> String {
        let level = parse_level(input);

        match self.knowledge.random_quiz(level) {
            Some((word, meaning)) => {
                self.pending_quiz = Some((word.clone(), meaning));
                match lang {
                    Language::Chinese => format!(
                        "🐷 英语小测验 [{}]！\n\n🔤 {}\n\n猜猜这个词是什么意思？\n直接回答我，答对有奖励哦！输入「答案」可以看提示，/quiz 换一题。",
                        level, word
                    ),
                    Language::English => format!(
                        "🐷 Vocabulary quiz [{}]!\n\n🔤 {}\n\nWhat does it mean?\nJust answer me — correct answers earn XP! Type \"answer\" to reveal, or /quiz for another.",
                        level, word
                    ),
                }
            }
            None => match lang {
                Language::Chinese => "暂时没有这个级别的词汇哦~".to_string(),
                Language::English => "No words at that level yet.".to_string(),
            },
        }
    }

    /// Grade the user's guess against the pending quiz word.
    ///
    /// Accepts a partial match (either side containing the other) so "苹果" and
    /// "一种水果，苹果" both count, and is case-insensitive for English.
    fn handle_quiz_answer(&mut self, input: &str, lang: Language) -> String {
        let (word, meaning) = self.pending_quiz.take().unwrap();

        // Giving up still counts as an attempt, just not a correct one
        let gave_up = matches!(input.trim(), "答案" | "answer" | "Answer" | "不知道" | "pass");

        let correct = if gave_up {
            false
        } else {
            let norm = |s: &str| s.trim().to_lowercase().replace(['\u{3000}', ' '], "");
            let guess = norm(input);
            let answer = norm(&meaning);
            !guess.is_empty()
                && (guess == answer || answer.contains(&guess) || guess.contains(&answer))
        };

        self.evolution
            .lock()
            .unwrap()
            .apply(if correct { Activity::QuizCorrect } else { Activity::QuizWrong });

        let streak_note = {
            let evo = self.evolution.lock().unwrap();
            let s = &evo.stats;
            if s.quizzes_total >= 3 {
                let acc = (s.quizzes_correct as f64 / s.quizzes_total as f64 * 100.0).round() as u32;
                match lang {
                    Language::Chinese => format!("\n\n📊 累计答对 {}/{}（{}%）", s.quizzes_correct, s.quizzes_total, acc),
                    Language::English => format!("\n\n📊 {} of {} correct ({}%)", s.quizzes_correct, s.quizzes_total, acc),
                }
            } else {
                String::new()
            }
        };

        let again = match lang {
            Language::Chinese => "\n\n输入 /quiz 再来一题！",
            Language::English => "\n\nType /quiz for another!",
        };

        match (correct, gave_up) {
            (true, _) => match lang {
                Language::Chinese => format!("🎉 答对啦！{} = {}{}{}", word, meaning, streak_note, again),
                Language::English => format!("🎉 Correct! {} = {}{}{}", word, meaning, streak_note, again),
            },
            (false, true) => match lang {
                Language::Chinese => format!("🐷 {} 的意思是：{}{}{}", word, meaning, streak_note, again),
                Language::English => format!("🐷 {} means: {}{}{}", word, meaning, streak_note, again),
            },
            (false, false) => match lang {
                Language::Chinese => format!(
                    "😅 不太对哦。{} 的意思是：{}{}{}",
                    word, meaning, streak_note, again
                ),
                Language::English => format!(
                    "😅 Not quite. {} means: {}{}{}",
                    word, meaning, streak_note, again
                ),
            },
        }
    }

    fn handle_learn(&mut self, input: &str) -> String {
        let parts: Vec<&str> = input.splitn(3, ' ').collect();
        if parts.len() < 3 {
            return "用法: /learn <topic> <github_file_url>\n例如: /learn python https://github.com/...".to_string();
        }
        let topic = parts[1];
        let url = parts[2];

        // Reuse the engine's runtime rather than building a second one
        match self.rt.block_on(self.learner.learn_from_url(url, topic)) {
            Ok(msg) => {
                // Learning new material is the most valuable activity
                self.evolution.lock().unwrap().apply(Activity::GithubLearned);
                format!("🐷 {}", msg)
            }
            Err(e) => format!("学习失败: {}", e),
        }
    }

    /// List the knowledge files previously fetched from GitHub
    fn handle_learned(&self, lang: Language) -> String {
        let files = self.learner.list_learned();
        if files.is_empty() {
            return match lang {
                Language::Chinese => "🐷 还没有从 GitHub 学过东西。\n用法: /learn <主题> <GitHub文件URL>".to_string(),
                Language::English => "🐷 I haven't learned anything from GitHub yet.\nUsage: /learn <topic> <GitHub file URL>".to_string(),
            };
        }
        let list: String = files.iter().map(|f| format!("  · {}", f)).collect::<Vec<_>>().join("\n");
        match lang {
            Language::Chinese => format!("🐷 已学会 {} 份资料：\n{}", files.len(), list),
            Language::English => format!("🐷 {} topics learned:\n{}", files.len(), list),
        }
    }

    fn handle_vocab(&mut self, input: &str, lang: Language) -> String {
        self.evolution.lock().unwrap().apply(Activity::VocabDrill);
        let level = parse_level(input);

        let words = self.knowledge.vocab_by_level(level);
        if words.is_empty() {
            return match lang {
                Language::Chinese => format!("暂无 {} 级别的词汇", level),
                Language::English => format!("No vocabulary for level {}", level),
            };
        }

        let display: Vec<String> = words
            .iter()
            .take(10)
            .map(|w| format!("  {} [{}] {}", w.word, w.phonetic, w.meaning))
            .collect();

        match lang {
            Language::Chinese => format!(
                "🐷 {} 词汇表 (共{}词，显示前10)：\n{}\n\n输入 /quiz {} 来测验！",
                level,
                words.len(),
                display.join("\n"),
                level
            ),
            Language::English => format!(
                "🐷 {} vocabulary ({} words, showing 10):\n{}\n\nType /quiz {} to test yourself!",
                level,
                words.len(),
                display.join("\n"),
                level
            ),
        }
    }

    fn help_text(&self, lang: Language) -> String {
        match lang {
            Language::Chinese => "🐷 Pi Pig 使用指南（全语音，不用打字）：\n\n\
                 👆 单击小猪 — 说一句话，再单击停止\n\
                 👆👆 双击小猪 — 开/关持续语音对话，直接说话就行\n\
                 🎧 启动时自动开启语音对话（本地服务自动拉起）\n\
                 📖 说“看单词”或右键选单词本 / 英语测验\n\
                 🌱 说“我几级了” — 查看成长\n\
                 🧠 说“你记得什么” — 查看记忆\n\n\
                 右键小猪可以：\n\
                 • 🎧 语音对话开关 / 🎤 语音输入 / 🔊 朗读\n\
                 • 📖 单词本 / 🧠 英语测验\n\
                 • ⚙️ 设置 API Key、语言、声音\n\
                 • 👋 隐藏小猪"
                .to_string(),
            Language::English => "🐷 Pi Pig guide (voice-first, no typing):\n\n\
                 👆 Click the pig — say one thing, click again to stop\n\
                 👆👆 Double-click — toggle continuous voice chat, just talk\n\
                 🎧 Hands-free turns on automatically at startup\n\
                 📖 Say \"word list\" or use the right-click menu\n\
                 🌱 Say \"what level am I\" — growth status\n\
                 🧠 Say \"what do you remember\" — memory\n\n\
                 Right-click the pig for:\n\
                 • 🎧 hands-free toggle / 🎤 voice input / 🔊 read aloud\n\
                 • 📖 word list / 🧠 quiz\n\
                 • ⚙️ API key, language, voice\n\
                 • 👋 hide the pig"
                .to_string(),
        }
    }
}

/// Map a command's free-text argument to one of the built-in vocabulary levels
fn parse_level(input: &str) -> &'static str {
    if input.contains("初中") || input.contains("middle") {
        "初中"
    } else if input.contains("高中") || input.contains("senior") || input.contains("high") {
        "高中"
    } else if input.contains("CET4") || input.contains("四级") {
        "CET4"
    } else if input.contains("CET6") || input.contains("六级") {
        "CET6"
    } else {
        "小学"
    }
}

pub type SharedChat = Arc<Mutex<ChatEngine>>;
