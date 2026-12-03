//! Pi Pig for Android — the same Rust pig brain as the desktop pet, running in
//! a floating overlay window so the pig wanders across the home screen.
//!
//! Architecture:
//! * Kotlin owns the Android surface: overlay window (TYPE_APPLICATION_OVERLAY),
//!   SpeechRecognizer (on-device ASR), TextToSpeech, permissions, service.
//! * Rust (this lib) owns the pet: animation state machine (shared `pi-pig-core`
//!   crate), frame decoding, wandering logic, and the LLM HTTP call.
//! * Kotlin drives `nativeTick` from a Choreographer callback (~30 fps) and
//!   blits the returned RGBA frame into the overlay's SurfaceView.
//!
//! All JNI entry points are cheap; the LLM round-trip runs on a Kotlin worker
//! thread via `nativeChat`, never on the UI thread.

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jbyteArray, jint, jboolean, jstring};
use jni::JNIEnv;
use pi_pig_core::memory::CompanionMemory;
use pi_pig_core::mistakes::{grade, MistakeBook};
use pi_pig_core::profiles::ProfileBook;
use pi_pig_core::progress::{LearnActivity, Progress};
use pi_pig_core::router::{classify, story_prompt, Intent, WordBook};
use pi_pig_core::{KnowledgeBase, Pig, PigMood};
use std::sync::Mutex;

static PIG: Mutex<Option<Pig>> = Mutex::new(None);
static KB: Mutex<Option<KnowledgeBase>> = Mutex::new(None);
static BOOK: Mutex<Option<WordBook>> = Mutex::new(None);
static MISTAKES: Mutex<Option<MistakeBook>> = Mutex::new(None);
static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);
static MEMORY: Mutex<Option<CompanionMemory>> = Mutex::new(None);
static PROFILES: Mutex<Option<ProfileBook>> = Mutex::new(None);
/// knowledge root (dir passed to reloadKnowledge), for profile paths
static KB_ROOT: Mutex<String> = Mutex::new(String::new());
/// (word, meaning) of a pending quiz turn, set by quiz_word
static PENDING: Mutex<Option<(String, String)>> = Mutex::new(None);
/// exercise id of a pending exercise turn
static PENDING_EX: Mutex<Option<String>> = Mutex::new(None);
/// dir where the word book persists (set at reload time)
static BOOK_DIR: Mutex<String> = Mutex::new(String::new());

fn kb_context(query: &str) -> String {
    let mut guard = KB.lock().unwrap();
    let kb = guard.get_or_insert_with(KnowledgeBase::new);
    kb.build_context_prompt(query)
}

/// (Re)load the knowledge base from an external directory (app filesDir).
/// Files missing/corrupt there fall back to the compiled-in data, so this is
/// always safe to call. Kotlin calls it at service start and after the
/// auto-updater swaps in fresh JSON.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_reloadKnowledge(
    mut env: JNIEnv,
    _class: JClass,
    dir: JString,
) {
    let dir: String = env.get_string(&dir).map(|v| v.into()).unwrap_or_default();
    let kb = if dir.is_empty() {
        KnowledgeBase::new()
    } else {
        KnowledgeBase::load_from_dir(&dir)
    };
    log(&format!("knowledge loaded: {} words, {} entries (dir={})", kb.vocab.len(), kb.textbooks.len(), dir));
    *KB.lock().unwrap() = Some(kb);
    *KB_ROOT.lock().unwrap() = dir.clone();
    // profiles: multi-child households. Each child's data lives under
    // <root>/profiles/<id>/; the active profile's state is loaded below.
    let prof_path = format!("{}/profiles.json", dir.trim_end_matches('/'));
    let profiles = if dir.is_empty() { ProfileBook::default() } else { ProfileBook::load(&prof_path) };
    let child_dir = profiles.active()
        .map(|p| ProfileBook::dir_for(&dir, &p.id))
        .unwrap_or_else(|| dir.clone()); // no profiles yet → legacy flat layout
    log(&format!("profiles: {} children, active={:?}, data dir={}",
        profiles.profiles.len(), profiles.active().map(|p| p.name.clone()), child_dir));
    *PROFILES.lock().unwrap() = Some(profiles);
    load_child_state(&child_dir);
}

/// Load all per-child state (word book / mistakes / progress / memory) from
/// a directory. Shared by reloadKnowledge and profile switching.
fn load_child_state(dir: &str) {
    let book_path = format!("{}/book.json", dir.trim_end_matches('/'));
    *BOOK_DIR.lock().unwrap() = book_path.clone();
    let book = if dir.is_empty() { WordBook::default() } else { WordBook::load(&book_path) };
    log(&format!("word book: {} tracked words", book.words.len()));
    *BOOK.lock().unwrap() = Some(book);
    let mpath = format!("{}/mistakes.json", dir.trim_end_matches('/'));
    let mb = if dir.is_empty() { MistakeBook::default() } else { MistakeBook::load(&mpath) };
    log(&format!("mistake book: {} tracked items", mb.items.len()));
    *MISTAKES.lock().unwrap() = Some(mb);
    let ppath = format!("{}/progress.json", dir.trim_end_matches('/'));
    let prog = if dir.is_empty() { Progress::default() } else { Progress::load(&ppath) };
    log(&format!("progress: Lv.{} xp={} streak={}", prog.level, prog.xp, prog.streak));
    *PROGRESS.lock().unwrap() = Some(prog);
    let mempath = format!("{}/memory.json", dir.trim_end_matches('/'));
    let mem = if dir.is_empty() { CompanionMemory::default() } else { CompanionMemory::load(&mempath) };
    log(&format!("companion memory: {} items", mem.items.len()));
    *MEMORY.lock().unwrap() = Some(mem);
    // a pending quiz/exercise belongs to the previous child — drop it
    *PENDING.lock().unwrap() = None;
    *PENDING_EX.lock().unwrap() = None;
}

// ── intent routing (all sub-millisecond, no LLM) ──

/// Serialized intent for Kotlin: "lookup|word", "quiz|level", "story",
/// "datetime", "chat".
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_classify(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
) -> jstring {
    let t: String = env.get_string(&text).map(|v| v.into()).unwrap_or_default();
    let kb = KB.lock().unwrap();
    let fallback = KnowledgeBase::new();
    let kb = kb.as_ref().unwrap_or(&fallback);
    let out = match classify(&t, kb) {
        Intent::LookupWord { word } => format!("lookup|{}", word),
        Intent::StartQuiz { level } => format!("quiz|{}", level.unwrap_or_default()),
        Intent::StartExercise { subject } => format!("exercise|{}", subject.unwrap_or_default()),
        Intent::ReviewMistakes { subject } => format!("review|{}", subject.unwrap_or_default()),
        Intent::MistakeSummary => "summary".into(),
        Intent::PhotoGrade => "photo".into(),
        Intent::MyProgress => "progress".into(),
        Intent::SwitchChild { name } => format!("switch|{}", name),
        Intent::DailyStory => "story".into(),
        Intent::DateTime => "datetime".into(),
        Intent::Knowledge => "chat".into(), // knowledge questions ride the chat path (KB context)
        Intent::Chat => "chat".into(),
    };
    env.new_string(out).unwrap().into_raw()
}

/// Template answer for a vocab word — no LLM, instant.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_lookupWord(
    mut env: JNIEnv,
    _class: JClass,
    word: JString,
) -> jstring {
    let w: String = env.get_string(&word).map(|v| v.into()).unwrap_or_default();
    let kb = KB.lock().unwrap();
    let fallback = KnowledgeBase::new();
    let kb = kb.as_ref().unwrap_or(&fallback);
    let out = kb.find_word(&w).map(|v| {
        let phone = if v.phonetic.is_empty() { String::new() } else { format!(" {}", v.phonetic) };
        let example = if v.example.is_empty() { String::new() } else { format!("\n例句：{}", v.example) };
        format!("📖 {}{} {}（{}）{}", v.word, phone, v.meaning, v.level, example)
    }).unwrap_or_default();
    env.new_string(out).unwrap().into_raw()
}

/// Pick a quiz word for a level; due (mistaken) words come first so the
/// child revisits what they got wrong. Returns "word|meaning" or "".
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_quizWord(
    mut env: JNIEnv,
    _class: JClass,
    level: JString,
) -> jstring {
    let lvl: String = env.get_string(&level).map(|v| v.into()).unwrap_or_default();
    let kb = KB.lock().unwrap();
    let fallback = KnowledgeBase::new();
    let kb = kb.as_ref().unwrap_or(&fallback);
    let book = BOOK.lock().unwrap();
    let book = book.as_ref();

    // 1. due mistaken words of this level (or any level if none for this one)
    let due: Vec<String> = book
        .map(|b| b.due_words(true).into_iter().map(|p| p.word.clone()).collect())
        .unwrap_or_default();
    for word in &due {
        if let Some(w) = kb.find_word(word) {
            if lvl.is_empty() || w.level == lvl {
                let out = format!("{}|{}", w.word, w.meaning);
                *PENDING.lock().unwrap() = Some((w.word.clone(), w.meaning.clone()));
                return env.new_string(out).unwrap().into_raw();
            }
        }
    }
    // 2. fresh random word of the level
    let (word, meaning) = match kb.random_quiz(if lvl.is_empty() { "小学" } else { lvl.as_str() }) {
        Some(p) => p,
        None => return env.new_string("").unwrap().into_raw(),
    };
    *PENDING.lock().unwrap() = Some((word.clone(), meaning.clone()));
    env.new_string(format!("{}|{}", word, meaning)).unwrap().into_raw()
}

/// Grade a guess against the pending quiz word (partial match counts).
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_checkQuizAnswer(
    mut env: JNIEnv,
    _class: JClass,
    word: JString,
    guess: JString,
) -> jboolean {
    let w: String = env.get_string(&word).map(|v| v.into()).unwrap_or_default();
    let g: String = env.get_string(&guess).map(|v| v.into()).unwrap_or_default();
    let kb = KB.lock().unwrap();
    let fallback = KnowledgeBase::new();
    let kb = kb.as_ref().unwrap_or(&fallback);
    let meaning = kb.find_word(&w).map(|v| v.meaning.clone()).unwrap_or_default();
    let norm = |s: &str| s.trim().to_lowercase().replace(['\u{3000}', ' '], "");
    let guess = norm(&g);
    let answer = norm(&meaning);
    let correct = !guess.is_empty()
        && (guess == answer || answer.contains(&guess) || guess.contains(&answer));
    correct as jboolean
}

/// Record the quiz result into the SM-2 word book and persist it.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_recordQuizResult(
    mut _env: JNIEnv,
    _class: JClass,
    word: JString,
    correct: jboolean,
) {
    let w: String = _env.get_string(&word).map(|v| v.into()).unwrap_or_default();
    let kb = KB.lock().unwrap();
    let fallback = KnowledgeBase::new();
    let kb = kb.as_ref().unwrap_or(&fallback);
    let Some(vw) = kb.find_word(&w).cloned() else { return };
    let quality: u32 = if correct != 0 { 2 } else { 0 };
    let mut book = BOOK.lock().unwrap();
    let b = book.get_or_insert_with(WordBook::default);
    b.record(&vw, quality);
    let path = BOOK_DIR.lock().unwrap().clone();
    if !path.is_empty() {
        b.save(&path);
    }
}

/// N most stubborn words for the daily story: "word|meaning;word|meaning…"
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_storyWords(
    mut env: JNIEnv,
    _class: JClass,
    n: jint,
) -> jstring {
    let book = BOOK.lock().unwrap();
    let words: Vec<String> = book
        .as_ref()
        .map(|b| b.story_words(n.max(1) as usize).into_iter().map(|p| format!("{}|{}", p.word, p.meaning)).collect())
        .unwrap_or_default();
    env.new_string(words.join(";")).unwrap().into_raw()
}

/// (llm_prompt, fallback_story) for the mistake-word story, "\u{1F}"-joined.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_storyPrompt(
    mut env: JNIEnv,
    _class: JClass,
    words: JString,
) -> jstring {
    let ws: String = env.get_string(&words).map(|v| v.into()).unwrap_or_default();
    let parsed: Vec<pi_pig_core::router::WordProgress> = ws
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut it = s.splitn(2, '|');
            let word = it.next().unwrap_or("").to_string();
            let meaning = it.next().unwrap_or("").to_string();
            pi_pig_core::router::WordProgress {
                word, meaning,
                level: String::new(), ef: 2.5, reps: 0, due_day: 0, wrong: 1,
            }
        })
        .collect();
    let (prompt, fallback) = story_prompt(&parsed);
    env.new_string(format!("{}\u{1F}{}", prompt, fallback)).unwrap().into_raw()
}

// ── all-subject exercises + mistake book ──

/// Pick an exercise: due mistakes of the subject first, then a fresh random
/// one of the child's grade band. Returns "id\u{1F}subject\u{1F}question" or "".
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pickExercise(
    mut env: JNIEnv,
    _class: JClass,
    subject: JString,
    review: jboolean,
    grade: JString,
) -> jstring {
    let subj: String = env.get_string(&subject).map(|v| v.into()).unwrap_or_default();
    let grade: String = env.get_string(&grade).map(|v| v.into()).unwrap_or_default();
    let kb = KB.lock().unwrap();
    let fallback = KnowledgeBase::new();
    let kb = kb.as_ref().unwrap_or(&fallback);
    let mb = MISTAKES.lock().unwrap();
    let empty = String::new();

    // review mode (or any mode): due mistakes first
    if let Some(b) = mb.as_ref() {
        let due = b.due(if subj.is_empty() { None } else { Some(&subj) }, true);
        if let Some(m) = due.first() {
            if let Some(ex) = kb.exercises.iter().find(|e| e.id == m.exercise_id) {
                *PENDING_EX.lock().unwrap() = Some(ex.id.clone());
                let out = format!("{}\u{1F}{}\u{1F}{}", ex.id, ex.subject, ex.question);
                return env.new_string(out).unwrap().into_raw();
            }
        }
    }
    if review != 0 {
        // review requested but nothing due
        return env.new_string(empty).unwrap().into_raw();
    }
    // fresh exercise of the subject (or any), preferring the child's grade
    let grade_match = |e: &pi_pig_core::mistakes::Exercise| -> bool {
        match grade.as_str() {
            "初中" => e.grade == "初中",
            "高中" => e.grade == "高中",
            "" => true,
            g => e.grade == g, // 三年级…六年级 exact
        }
    };
    let mut pool: Vec<&pi_pig_core::mistakes::Exercise> = kb.exercises.iter()
        .filter(|e| (subj.is_empty() || e.subject == subj) && grade_match(e))
        .collect();
    if pool.is_empty() {
        // no grade-matched exercises → widen to the subject, then anything
        pool = kb.exercises.iter()
            .filter(|e| subj.is_empty() || e.subject == subj)
            .collect();
    }
    if pool.is_empty() {
        return env.new_string(empty).unwrap().into_raw();
    }
    let ex = pool[fastrand::usize(..pool.len())];
    *PENDING_EX.lock().unwrap() = Some(ex.id.clone());
    let out = format!("{}\u{1F}{}\u{1F}{}", ex.id, ex.subject, ex.question);
    env.new_string(out).unwrap().into_raw()
}

/// Grade the pending exercise answer. Returns
/// "correct\u{1F}answer\u{1F}hint" or "wrong\u{1F}answer\u{1F}hint";
/// records the result into the mistake book either way.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_gradeExercise(
    mut env: JNIEnv,
    _class: JClass,
    guess: JString,
) -> jstring {
    let g: String = env.get_string(&guess).map(|v| v.into()).unwrap_or_default();
    let id = PENDING_EX.lock().unwrap().take();
    let Some(id) = id else { return env.new_string("").unwrap().into_raw() };
    let kb = KB.lock().unwrap();
    let fallback = KnowledgeBase::new();
    let kb = kb.as_ref().unwrap_or(&fallback);
    let Some(ex) = kb.exercises.iter().find(|e| e.id == id).cloned() else {
        return env.new_string("").unwrap().into_raw();
    };
    let correct = grade(&ex, &g);
    let mut mb = MISTAKES.lock().unwrap();
    let b = mb.get_or_insert_with(MistakeBook::default);
    b.record(&ex, &g, correct);
    let path = format!("{}/mistakes.json", BOOK_DIR.lock().unwrap().trim_end_matches('/'));
    if !path.starts_with("/") || !path.is_empty() {
        b.save(&path);
    }
    let verdict = if correct { "correct" } else { "wrong" };
    let out = format!("{}\u{1F}{}\u{1F}{}", verdict, ex.answer, ex.hint);
    env.new_string(out).unwrap().into_raw()
}

/// Record a photo-graded mistake directly (no pending exercise): the VLM
/// saw the child's written answer on paper. Creates/updates the mistake
/// book entry with SM-2 scheduling.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_recordPhotoMistake(
    mut env: JNIEnv,
    _class: JClass,
    subject: JString,
    question: JString,
    my_answer: JString,
    answer: JString,
) {
    let mut get = |s: JString| -> String { env.get_string(&s).map(|v| v.into()).unwrap_or_default() };
    let subject = get(subject);
    let question = get(question);
    let my_answer = get(my_answer);
    let answer = get(answer);
    if question.trim().is_empty() {
        return;
    }
    let ex = pi_pig_core::mistakes::Exercise {
        id: format!("photo-{}", {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            question.hash(&mut h);
            h.finish()
        }),
        subject: if subject.is_empty() { "其他".into() } else { subject },
        grade: String::new(),
        chapter: "拍照批改".into(),
        kind: "text".into(),
        question,
        answer,
        hint: String::new(),
    };
    let mut mb = MISTAKES.lock().unwrap();
    let b = mb.get_or_insert_with(MistakeBook::default);
    b.record(&ex, &my_answer, false);
    let dir = BOOK_DIR.lock().unwrap().clone();
    let path = format!("{}/mistakes.json", dir.trim_end_matches('/'));
    if !dir.is_empty() {
        b.save(&path);
    }
}

/// Record a learning activity into the progress book and persist.
/// kind: "voice"|"quiz_right"|"quiz_wrong"|"ex_right"|"ex_wrong"|"photo"|"story"
/// Returns "xp|levelup|daily|streak" (levelup 0 = none) for the UI to celebrate.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_awardXp(
    mut env: JNIEnv,
    _class: JClass,
    kind: JString,
) -> jstring {
    let k: String = env.get_string(&kind).map(|v| v.into()).unwrap_or_default();
    let act = match k.as_str() {
        "quiz_right" => LearnActivity::QuizCorrect,
        "quiz_wrong" => LearnActivity::QuizWrong,
        "ex_right" => LearnActivity::ExerciseRight,
        "ex_wrong" => LearnActivity::ExerciseWrong,
        "photo" => LearnActivity::PhotoGraded,
        "story" => LearnActivity::StoryListened,
        _ => LearnActivity::VoiceTurn,
    };
    let mut guard = PROGRESS.lock().unwrap();
    let p = guard.get_or_insert_with(Progress::default);
    let award = p.apply(act);
    let dir = BOOK_DIR.lock().unwrap().clone();
    // BOOK_DIR is .../book.json — progress lives next to it
    if let Some(parent) = std::path::Path::new(&dir).parent() {
        let path = parent.join("progress.json");
        p.save(path.to_str().unwrap_or("progress.json"));
    }
    let out = format!(
        "{}|{}|{}|{}",
        award.xp_gained,
        award.new_level.unwrap_or(0),
        if award.daily_first { 1 } else { 0 },
        award.streak
    );
    env.new_string(out).unwrap().into_raw()
}

/// Child-facing progress card for "我的进度".
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_progressCard(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let guard = PROGRESS.lock().unwrap();
    let fallback = Progress::default();
    let p = guard.as_ref().unwrap_or(&fallback);
    env.new_string(p.card()).unwrap().into_raw()
}

/// Accessory name unlocked exactly at this level ("" if none).
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_accessoryUnlockedAt(
    mut env: JNIEnv,
    _class: JClass,
    level: jint,
) -> jstring {
    let name = pi_pig_core::accessory::unlocked_at(level as u32).unwrap_or("");
    env.new_string(name).unwrap().into_raw()
}

// ── child profiles (multi-child households) ──

fn save_profiles() {
    let root = KB_ROOT.lock().unwrap().clone();
    if root.is_empty() { return; }
    let guard = PROFILES.lock().unwrap();
    if let Some(b) = guard.as_ref() {
        b.save(&format!("{}/profiles.json", root.trim_end_matches('/')));
    }
}

/// Add a child profile. Returns "id|name|grade" or "" (duplicate/invalid).
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_addProfile(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
    grade: JString,
) -> jstring {
    let name: String = env.get_string(&name).map(|v| v.into()).unwrap_or_default();
    let grade: String = env.get_string(&grade).map(|v| v.into()).unwrap_or_default();
    let mut guard = PROFILES.lock().unwrap();
    let b = guard.get_or_insert_with(ProfileBook::default);
    let out = match b.add(&name, &grade) {
        Some(p) => {
            // first profile: migrate legacy flat data into its directory
            let root = KB_ROOT.lock().unwrap().clone();
            if b.profiles.len() == 1 && !root.is_empty() {
                let dst = ProfileBook::dir_for(&root, &p.id);
                let _ = std::fs::create_dir_all(&dst);
                for f in ["book.json", "mistakes.json", "progress.json", "memory.json"] {
                    let src = format!("{}/{}", root.trim_end_matches('/'), f);
                    let to = format!("{}/{}", dst, f);
                    if std::path::Path::new(&src).exists() && !std::path::Path::new(&to).exists() {
                        let _ = std::fs::rename(&src, &to);
                    }
                }
            }
            format!("{}|{}|{}", p.id, p.name, p.grade)
        }
        None => String::new(),
    };
    drop(guard);
    save_profiles();
    env.new_string(out).unwrap().into_raw()
}

/// Remove a profile and its data directory. Returns true if removed.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_removeProfile(
    mut env: JNIEnv,
    _class: JClass,
    id: JString,
) -> jboolean {
    let id: String = env.get_string(&id).map(|v| v.into()).unwrap_or_default();
    let mut guard = PROFILES.lock().unwrap();
    let b = guard.get_or_insert_with(ProfileBook::default);
    let removed = b.remove(&id);
    let new_active = b.active().map(|p| p.id.clone());
    drop(guard);
    if removed {
        let root = KB_ROOT.lock().unwrap().clone();
        if !root.is_empty() {
            let _ = std::fs::remove_dir_all(ProfileBook::dir_for(&root, &id));
        }
        save_profiles();
        // reload whichever child is now active
        let root = KB_ROOT.lock().unwrap().clone();
        let dir = new_active.map(|aid| ProfileBook::dir_for(&root, &aid)).unwrap_or(root);
        load_child_state(&dir);
    }
    removed as jboolean
}

/// Switch the active child by name (spoken "我是X") or id. Reloads all
/// per-child state. Returns "id|name|grade" or "" if not found.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_switchProfile(
    mut env: JNIEnv,
    _class: JClass,
    name_or_id: JString,
) -> jstring {
    let key: String = env.get_string(&name_or_id).map(|v| v.into()).unwrap_or_default();
    let mut guard = PROFILES.lock().unwrap();
    let b = guard.get_or_insert_with(ProfileBook::default);
    let p = b.switch_by_name(&key).or_else(|| b.switch_by_id(&key));
    let out = match p {
        Some(ref p) => format!("{}|{}|{}", p.id, p.name, p.grade),
        None => String::new(),
    };
    let dir = p.map(|p| {
        let root = KB_ROOT.lock().unwrap().clone();
        ProfileBook::dir_for(&root, &p.id)
    });
    drop(guard);
    if let Some(d) = dir {
        save_profiles();
        let _ = std::fs::create_dir_all(&d);
        load_child_state(&d);
    }
    env.new_string(out).unwrap().into_raw()
}

/// List profiles: "id|name|grade|active;…" (active=1/0).
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_listProfiles(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let guard = PROFILES.lock().unwrap();
    let fallback = ProfileBook::default();
    let b = guard.as_ref().unwrap_or(&fallback);
    let out: Vec<String> = b.profiles.iter()
        .map(|p| format!("{}|{}|{}|{}", p.id, p.name, p.grade, if p.id == b.active { 1 } else { 0 }))
        .collect();
    env.new_string(out.join(";")).unwrap().into_raw()
}

/// Active child's grade ("" if no profile) — drives quiz/exercise filtering.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_activeGrade(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let guard = PROFILES.lock().unwrap();
    let fallback = ProfileBook::default();
    let b = guard.as_ref().unwrap_or(&fallback);
    let g = b.active().map(|p| p.grade.clone()).unwrap_or_default();
    env.new_string(g).unwrap().into_raw()
}

/// Active child's name ("" if none).
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_activeName(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let guard = PROFILES.lock().unwrap();
    let fallback = ProfileBook::default();
    let b = guard.as_ref().unwrap_or(&fallback);
    let n = b.active().map(|p| p.name.clone()).unwrap_or_default();
    env.new_string(n).unwrap().into_raw()
}

// ── companion memory (all local) ──

/// Extract explicit self-statements from a child utterance, persist, and
/// return newly remembered items as "kind|text;…" ("" if nothing new).
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_rememberFrom(
    mut env: JNIEnv,
    _class: JClass,
    utterance: JString,
) -> jstring {
    let t: String = env.get_string(&utterance).map(|v| v.into()).unwrap_or_default();
    let mut guard = MEMORY.lock().unwrap();
    let m = guard.get_or_insert_with(CompanionMemory::default);
    let added = m.extract(&t);
    if !added.is_empty() {
        let dir = BOOK_DIR.lock().unwrap().clone();
        if let Some(parent) = std::path::Path::new(&dir).parent() {
            m.save(parent.join("memory.json").to_str().unwrap_or("memory.json"));
        }
    }
    let out: Vec<String> = added.iter().map(|(k, v)| format!("{}|{}", k, v)).collect();
    env.new_string(out.join(";")).unwrap().into_raw()
}

/// Persona context (child profile + values guidance) for the system prompt.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_memoryContext(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let guard = MEMORY.lock().unwrap();
    let fallback = CompanionMemory::default();
    let m = guard.as_ref().unwrap_or(&fallback);
    env.new_string(m.persona_context()).unwrap().into_raw()
}

/// Weekly report card from local stats: "days|streak|best|quizzes|right|
/// exercises|exright|photos|stories|xp|level" (all-time counters; the
/// Kotlin side snapshots them weekly to compute the delta).
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_weeklyStats(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let guard = PROGRESS.lock().unwrap();
    let fallback = Progress::default();
    let p = guard.as_ref().unwrap_or(&fallback);
    let out = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        p.days_active, p.streak, p.best_streak,
        p.quizzes_total, p.quizzes_correct,
        p.exercises_total, p.exercises_right,
        p.photos_graded, p.stories, p.xp, p.level
    );
    env.new_string(out).unwrap().into_raw()
}

/// Mistake summary for "错题整理": "subject|chapter|wrong|due;…" top 8.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_mistakeSummary(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let mb = MISTAKES.lock().unwrap();
    let out: Vec<String> = mb.as_ref()
        .map(|b| b.summary().into_iter().take(8)
            .map(|(s, c, w, d)| format!("{}|{}|{}|{}", s, c, w, d)).collect())
        .unwrap_or_default();
    env.new_string(out.join(";")).unwrap().into_raw()
}

/// Decoded RGBA frames: (name, width, height, bytes). Mirrored variants are
/// produced at load time so the pig can face left without a canvas transform.
static FRAMES: Mutex<Vec<(&'static str, u32, u32, Vec<u8>)>> = Mutex::new(Vec::new());
static SCREEN: Mutex<(i32, i32)> = Mutex::new((1080, 2400));
/// Last rendered frame handed to Kotlin (RGBA, pig-sized canvas incl. bob room)
static LAST_FRAME: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static FRAME_DIMS: Mutex<(u32, u32)> = Mutex::new((0, 0));

const BOB_ROOM: i32 = 16;

fn log(msg: &str) {
    log::info!("pipig: {}", msg);
}

/// Load the five alpha PNG frames from the APK assets (passed as bytes from
/// Kotlin, which has the AssetManager). Called once at service start.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_loadFrames(
    mut env: JNIEnv,
    _class: JClass,
    idle: JByteArray,
    blink: JByteArray,
    tilt_l: JByteArray,
    tilt_r: JByteArray,
    squash: JByteArray,
) {
    let sources: [(&'static str, JByteArray); 5] = [
        ("idle", idle),
        ("blink", blink),
        ("tilt_l", tilt_l),
        ("tilt_r", tilt_r),
        ("squash", squash),
    ];
    let mut frames = Vec::new();
    for (name, arr) in sources {
        let Ok(bytes) = env.convert_byte_array(&arr) else { continue };
        let Ok(img) = image::load_from_memory(&bytes) else {
            log(&format!("decode failed: {}", name));
            continue;
        };
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        let raw = rgba.as_raw().clone();
        frames.push((name, w, h, raw.clone()));
        // mirrored copy
        let mut flipped = vec![0u8; raw.len()];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let src = (y * w as usize + (w as usize - 1 - x)) * 4;
                let dst = (y * w as usize + x) * 4;
                flipped[dst..dst + 4].copy_from_slice(&raw[src..src + 4]);
            }
        }
        let flip_name: &'static str = match name {
            "idle" => "idle_flip",
            "blink" => "blink_flip",
            "tilt_l" => "tilt_l_flip",
            "tilt_r" => "tilt_r_flip",
            _ => "squash_flip",
        };
        frames.push((flip_name, w, h, flipped));
    }
    log(&format!("loaded {} frames", frames.len()));
    *FRAMES.lock().unwrap() = frames;
}

/// (Re)create the pig for a screen size. `height` is the pig's on-screen height
/// in pixels; width follows the sprite aspect ratio.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_init(
    _env: JNIEnv,
    _class: JClass,
    screen_w: jint,
    screen_h: jint,
    pig_height: jint,
) {
    *SCREEN.lock().unwrap() = (screen_w, screen_h);
    let aspect = FRAMES
        .lock()
        .unwrap()
        .first()
        .map(|(_, w, h, _)| *w as f32 / *h as f32)
        .unwrap_or(0.92);
    let mut pig = Pig::new(screen_w, screen_h, pig_height, aspect);
    // Android: walk along the bottom of the screen, above the nav bar
    pig.y = screen_h - pig_height - 120;
    *PIG.lock().unwrap() = Some(pig);
    log("pig initialised");
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_setMood(
    _env: JNIEnv,
    _class: JClass,
    mood: jint,
) {
    if let Some(p) = PIG.lock().unwrap().as_mut() {
        p.mood = match mood {
            1 => PigMood::Happy,
            2 => PigMood::Thinking,
            3 => PigMood::Talking,
            _ => PigMood::Idle,
        };
        if mood == 1 {
            p.celebrate();
        }
    }
}

/// Advance the animation one tick and render the current frame into an RGBA
/// buffer sized to the pig (plus bob headroom). Returns the buffer; Kotlin
/// blits it at (nativeX, nativeY). Cheap: one memcpy of ~150×160×4 bytes.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_tick(
    env: JNIEnv,
    _class: JClass,
) -> jbyteArray {
    let (sw, sh) = *SCREEN.lock().unwrap();
    let mut pig_guard = PIG.lock().unwrap();
    let Some(pig) = pig_guard.as_mut() else {
        return env.new_byte_array(0).unwrap().into_raw();
    };
    pig.tick(sw, sh);
    // keep the Android floor line (Pig::tick recomputes a desktop-style floor)
    pig.y = sh - pig.height - 120;

    let name = pig.frame_name();
    let frames = FRAMES.lock().unwrap();
    let frame = frames.iter().find(|(n, _, _, _)| *n == name);
    let empty = env.new_byte_array(0).unwrap().into_raw();
    let Some((_, fw, fh, raw)) = frame else { return empty };

    // Scale the source to the pig's on-screen size with bilinear filtering and
    // sub-pixel bob offset — smooth, not chunky nearest-neighbour.
    let out_w = pig.width.max(1) as u32;
    let out_h = (pig.height + BOB_ROOM).max(1) as u32;
    let mut out = vec![0u8; (out_w * out_h * 4) as usize];
    let y_off = (BOB_ROOM as f32 + pig.bob_f).max(0.0);
    let fw = *fw as f32;
    let fh = *fh as f32;
    let scale_x = fw / out_w as f32;
    let scale_y = fh / pig.height.max(1) as f32;
    let fw_i = fw as i32;
    let fh_i = fh as i32;
    for y in 0..out_h {
        let sy = y as f32 - y_off;
        if sy < 0.0 || sy >= pig.height as f32 {
            continue;
        }
        let fy = sy * scale_y;
        let y0 = (fy.floor() as i32).clamp(0, fh_i - 1);
        let y1 = (y0 + 1).min(fh_i - 1);
        let wy = fy - y0 as f32;
        for x in 0..out_w {
            let fx = x as f32 * scale_x;
            let x0 = (fx.floor() as i32).clamp(0, fw_i - 1);
            let x1 = (x0 + 1).min(fw_i - 1);
            let wx = fx - x0 as f32;
            let i00 = ((y0 * fw_i + x0) * 4) as usize;
            let i01 = ((y0 * fw_i + x1) * 4) as usize;
            let i10 = ((y1 * fw_i + x0) * 4) as usize;
            let i11 = ((y1 * fw_i + x1) * 4) as usize;
            let dst = ((y * out_w + x) * 4) as usize;
            for c in 0..4 {
                let top = raw[i00 + c] as f32 * (1.0 - wx) + raw[i01 + c] as f32 * wx;
                let bot = raw[i10 + c] as f32 * (1.0 - wx) + raw[i11 + c] as f32 * wx;
                out[dst + c] = (top * (1.0 - wy) + bot * wy).round() as u8;
            }
        }
    }
    // Accessories + aura: painted after the sprite scale, anchored to the
    // same face fractions as the desktop GDI painter. Level comes from the
    // progress book; nothing is drawn below Lv.3.
    {
        let level = PROGRESS.lock().unwrap().as_ref().map(|p| p.level).unwrap_or(1);
        let worn = pi_pig_core::accessory::worn_for_level(level);
        let aura = pi_pig_core::accessory::aura_for_level(level);
        if !worn.is_empty() || aura.is_some() {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            pi_pig_core::accessory::paint(
                &mut out, out_w, out_h,
                pig.width, pig.height, y_off as i32,
                name, &worn, aura, t,
            );
        }
    }
    *FRAME_DIMS.lock().unwrap() = (out_w, out_h);
    *LAST_FRAME.lock().unwrap() = out.clone();
    match env.byte_array_from_slice(&out) {
        Ok(arr) => arr.into_raw(),
        Err(_) => empty,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigX(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.x).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigY(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.y - BOB_ROOM).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigW(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.width).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_pigH(_env: JNIEnv, _class: JClass) -> jint {
    PIG.lock().unwrap().as_ref().map(|p| p.height + BOB_ROOM).unwrap_or(0)
}

/// Drag support: Kotlin reports touch deltas while the user drags the pig.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_dragTo(
    _env: JNIEnv,
    _class: JClass,
    x: jint,
    y: jint,
) {
    let (sw, sh) = *SCREEN.lock().unwrap();
    if let Some(p) = PIG.lock().unwrap().as_mut() {
        p.dragging = true;
        p.auto_move = false;
        p.x = x.clamp(0, sw - p.width);
        p.y = y.clamp(0, sh - p.height);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_dragEnd(_env: JNIEnv, _class: JClass) {
    if let Some(p) = PIG.lock().unwrap().as_mut() {
        p.dragging = false;
        p.auto_move = true;
    }
}

/// One conversation turn: send the transcript to an OpenAI-compatible endpoint
/// and return the reply. Runs on a Kotlin worker thread (blocking HTTP is fine
/// there). Returns an error string prefixed with "ERR:" on failure.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_chat(
    mut env: JNIEnv,
    _class: JClass,
    base_url: JString,
    api_key: JString,
    model: JString,
    system: JString,
    user_text: JString,
) -> jstring {
    let mut get = |s: JString| -> String {
        env.get_string(&s).map(|v| v.into()).unwrap_or_default()
    };
    let base_url = get(base_url);
    let api_key = get(api_key);
    let model = get(model);
    let mut system = get(system);
    let user_text = get(user_text);

    // ground the answer in the built-in knowledge base when it matches
    let ctx = kb_context(&user_text);
    if !ctx.is_empty() {
        system.push_str("\n\n");
        system.push_str(&ctx);
    }

    let reply = chat_blocking(&base_url, &api_key, &model, &system, &user_text);
    env.new_string(reply).unwrap().into_raw()
}

/// Knowledge-base context for a transcript (used by the Kotlin two-stage
/// voice path before it calls the text brain). Empty string when nothing matches.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_knowledgeContext(
    mut env: JNIEnv,
    _class: JClass,
    query: JString,
) -> jstring {
    let q: String = env.get_string(&query).map(|v| v.into()).unwrap_or_default();
    let ctx = kb_context(&q);
    env.new_string(ctx).unwrap().into_raw()
}

fn chat_blocking(base_url: &str, api_key: &str, model: &str, system: &str, user: &str) -> String {
    if api_key.trim().is_empty() {
        return "ERR:🔑 还没配置 API Key～打开 Pi Pig 应用设置，填入 DeepSeek 或阿里云的 Key 就能聊天啦！".into();
    }
    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
        "stream": false,
    });
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(90))
        .build();
    match agent
        .post(&url)
        .set("Authorization", &format!("Bearer {}", api_key))
        .send_json(body)
    {
        Ok(resp) => match resp.into_json::<serde_json::Value>() {
            Ok(json) => json["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("ERR:回复解析失败")
                .to_string(),
            Err(e) => format!("ERR:回复解析失败: {}", e),
        },
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            format!("ERR:API 错误 {}: {}", code, text)
        }
        Err(e) => format!("ERR:请求失败: {}", e),
    }
}

/// android_logger init — called from Kotlin before anything else.
#[no_mangle]
pub extern "system" fn Java_com_pipig_app_PigNative_initLog(_env: JNIEnv, _class: JClass) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("pipig"),
    );
    log("native lib ready");
}