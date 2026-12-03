package com.pipig.app

import android.content.Context

/** JNI bridge to the Rust pet core (libpi_pig_android.so). */
object PigNative {
    init { System.loadLibrary("pi_pig_android") }

    external fun initLog()
    external fun loadFrames(idle: ByteArray, blink: ByteArray, tiltL: ByteArray, tiltR: ByteArray, squash: ByteArray)
    external fun init(screenW: Int, screenH: Int, pigHeight: Int)
    external fun setMood(mood: Int) // 0 idle, 1 happy, 2 thinking, 3 talking
    external fun tick(): ByteArray  // RGBA frame, pig-sized
    external fun pigX(): Int
    external fun pigY(): Int
    external fun pigW(): Int
    external fun pigH(): Int
    external fun dragTo(x: Int, y: Int)
    external fun dragEnd()
    external fun chat(baseUrl: String, apiKey: String, model: String, system: String, userText: String): String
    external fun knowledgeContext(query: String): String
    /** (Re)load knowledge JSON from this dir; missing/corrupt files fall back to built-in. */
    external fun reloadKnowledge(dir: String)

    // ── intent routing + word book (Rust core, sub-millisecond) ──
    object IntentMsg {
        const val LOOKUP = "lookup"
        const val QUIZ = "quiz"
        const val EXERCISE = "exercise"
        const val REVIEW = "review"
        const val SUMMARY = "summary"
        const val PHOTO = "photo"
        const val PROGRESS = "progress"
        const val SWITCH = "switch"
        const val STORY = "story"
        const val DATETIME = "datetime"
        const val CHAT = "chat"
    }

    /** "lookup|word", "quiz|level", "story", "datetime", "chat" */
    external fun classify(text: String): String
    /** Template answer for a word ("" if unknown) — no LLM. */
    external fun lookupWord(word: String): String
    /** "word|meaning" for a quiz turn ("" if none). */
    external fun quizWord(level: String): String
    /** Grade a guess (partial match counts). */
    external fun checkQuizAnswer(word: String, guess: String): Boolean
    /** Record into the SM-2 word book and persist. */
    external fun recordQuizResult(word: String, correct: Boolean)
    /** "word|meaning;…" top-N stubborn words. */
    external fun storyWords(n: Int): String
    /** "prompt\u001Ffallback" for the daily story. */
    external fun storyPrompt(words: String): String

    // ── all-subject exercises + mistake book ──
    /** "id\u001Fsubject\u001Fquestion" ("" if none); review=true only due mistakes. */
    external fun pickExercise(subject: String, review: Boolean, grade: String): String
    /** "correct|wrong\u001Fanswer\u001Fhint" for the pending exercise; records result. */
    external fun gradeExercise(guess: String): String
    /** "subject|chapter|wrong|due;…" summary. */
    external fun mistakeSummary(): String
    /** Record a photo-graded wrong answer into the mistake book. */
    external fun recordPhotoMistake(subject: String, question: String, myAnswer: String, answer: String)
    /** "xp|levelup|daily|streak" award for a learning activity. */
    external fun awardXp(kind: String): String
    /** Progress card text for "我的进度". */
    external fun progressCard(): String
    /** Accessory name unlocked exactly at this level ("" if none). */
    external fun accessoryUnlockedAt(level: Int): String
    /** Extract+persist memories from an utterance; "kind|text;…" of new items. */
    external fun rememberFrom(utterance: String): String
    /** Persona context: child profile + values guidance ("" if unknown). */
    external fun memoryContext(): String
    /** "days|streak|best|quizzes|right|ex|exright|photos|stories|xp|level" */
    external fun weeklyStats(): String

    // ── child profiles (multi-child households) ──
    /** "id|name|grade" or "" (duplicate/invalid). */
    external fun addProfile(name: String, grade: String): String
    external fun removeProfile(id: String): Boolean
    /** Switch by name or id; reloads per-child state. "id|name|grade" or "". */
    external fun switchProfile(nameOrId: String): String
    /** "id|name|grade|active;…" */
    external fun listProfiles(): String
    external fun activeGrade(): String
    external fun activeName(): String

    /** Parsed classify() result. */
    sealed class Intent {
        data class LookupWord(val word: String) : Intent()
        data class StartQuiz(val level: String?) : Intent()
        data class StartExercise(val subject: String?) : Intent()
        data class ReviewMistakes(val subject: String?) : Intent()
        object MistakeSummary : Intent()
        object PhotoGrade : Intent()
        object MyProgress : Intent()
        data class SwitchChild(val name: String) : Intent()
        object DailyStory : Intent()
        object DateTime : Intent()
        object Chat : Intent()
    }

    fun parseIntent(raw: String): Intent {
        val parts = raw.split("|", limit = 2)
        return when (parts[0]) {
            IntentMsg.LOOKUP -> Intent.LookupWord(parts.getOrElse(1) { "" })
            IntentMsg.QUIZ -> Intent.StartQuiz(parts.getOrNull(1)?.ifEmpty { null })
            IntentMsg.EXERCISE -> Intent.StartExercise(parts.getOrNull(1)?.ifEmpty { null })
            IntentMsg.REVIEW -> Intent.ReviewMistakes(parts.getOrNull(1)?.ifEmpty { null })
            IntentMsg.SUMMARY -> Intent.MistakeSummary
            IntentMsg.PHOTO -> Intent.PhotoGrade
            IntentMsg.PROGRESS -> Intent.MyProgress
            IntentMsg.SWITCH -> Intent.SwitchChild(parts.getOrElse(1) { "" })
            IntentMsg.STORY -> Intent.DailyStory
            IntentMsg.DATETIME -> Intent.DateTime
            else -> Intent.Chat
        }
    }

    fun loadAssets(ctx: Context) {
        fun read(name: String): ByteArray = ctx.assets.open("frames/$name.png").use { it.readBytes() }
        loadFrames(read("idle"), read("blink"), read("tilt_l"), read("tilt_r"), read("squash"))
    }
}