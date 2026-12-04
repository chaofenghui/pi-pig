package com.pipig.app

import android.content.Context
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.util.Log
import java.util.Locale
import java.util.concurrent.ConcurrentLinkedQueue

/**
 * Streaming TTS + voice selection.
 *
 * speakStreaming(): sentences are queued as they are generated (split on
 * 。？！.?! and newline), so the child hears the first sentence while the
 * rest is still being generated — perceived latency drops from
 * "transcribe + full generation" to "transcribe + first sentence".
 *
 * Voice selection: enumerates the engine's Chinese voices and lets the user
 * pick (settings UI or voice command "换声音"). Naturalness tips applied:
 * pitch/rate tuned per voice, and a short leading "🐷" marker is stripped
 * before speaking so the engine never reads emoji aloud.
 */
object VoiceBox {
    private const val TAG = "PiPigVoice"
    private const val PREFS = "pipig"
    private const val KEY_VOICE = "tts_voice"

    private var tts: TextToSpeech? = null
    private var ready = false
    @Volatile private var speaking = false
    /** When a neural character voice is selected+ready, route through it. */
    private var appCtx: Context? = null
    private val neuralActive: Boolean get() {
        val ctx = appCtx ?: return false
        return NeuralVoice.isSelected(ctx) && NeuralVoice.state == "ready"
    }

    /** Chinese voices discovered on the engine, name → display label. */
    private var voices: List<Pair<String, String>> = emptyList()
    private var selectedVoice: String = ""

    // streaming state
    private val pending = ConcurrentLinkedQueue<String>()
    private var buffer = StringBuilder()
    private var lastUtterance = ""

    fun init(ctx: Context, onReady: (() -> Unit)? = null) {
        if (tts != null) return
        val app = ctx.applicationContext
        appCtx = app
        // neural character voice: preload if selected (async, non-blocking)
        if (NeuralVoice.isSelected(app)) NeuralVoice.ensure(app)
        tts = TextToSpeech(app) { status ->
            if (status != TextToSpeech.SUCCESS) {
                Log.w(TAG, "tts init failed: $status")
                return@TextToSpeech
            }
            val t = tts ?: return@TextToSpeech
            // list Chinese voices for the picker
            refreshVoices(t)
            // restore selection, or pick a female-zh voice as default
            val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            selectedVoice = prefs.getString(KEY_VOICE, "") ?: ""
            if (selectedVoice.isEmpty() || voices.none { it.first == selectedVoice }) {
                selectedVoice = voices.firstOrNull { it.second.contains("女") || it.second.contains("female", true) }?.first
                    ?: voices.firstOrNull()?.first ?: ""
            }
            applyVoice(t, selectedVoice)
            t.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                override fun onStart(id: String?) { speaking = true }
                override fun onDone(id: String?) {
                    if (id == "stream-last") {
                        speaking = false
                    }
                    // feed the next buffered sentence as soon as the current ends
                    val next = pending.poll()
                    if (next != null) {
                        speakNow(next, last = pending.isEmpty())
                    } else {
                        speaking = false
                    }
                }
                @Deprecated("deprecated in Java")
                override fun onError(id: String?) { speaking = false }
                override fun onError(utteranceId: String?, errorCode: Int) { speaking = false }
            })
            ready = true
            onReady?.invoke()
        }
    }

    private fun refreshVoices(t: TextToSpeech) {
        voices = t.voices
            ?.filter { it.locale.language == "zh" || it.locale == Locale.CHINESE }
            ?.map { v ->
                val label = v.name.substringAfterLast('/').replace('_', ' ')
                (v.name to label)
            }
            ?.distinctBy { it.first }
            ?: emptyList()
    }

    private fun applyVoice(t: TextToSpeech, voiceName: String) {
        val v = t.voices?.firstOrNull { it.name == voiceName }
        if (v != null) {
            t.voice = v
            // naturalness: kid-friendly — slightly higher pitch, unhurried rate
            t.setPitch(1.25f)
            t.setSpeechRate(0.95f)
        } else {
            t.language = Locale.CHINESE
            t.setPitch(1.25f)
            t.setSpeechRate(0.95f)
        }
    }

    /** Voice list for the settings picker: (name, display label). */
    fun voiceOptions(): List<Pair<String, String>> = voices

    /** Currently selected voice name ("" = engine default). */
    fun currentVoice(): String = selectedVoice

    /**
     * Cycle to the next Chinese voice — used by the voice command "换声音".
     * Returns the new display label ("" if no voices).
     */
    fun nextVoice(ctx: Context): String {
        if (voices.isEmpty()) return ""
        val idx = voices.indexOfFirst { it.first == selectedVoice }
        val next = voices[(idx + 1) % voices.size]
        selectedVoice = next.first
        ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putString(KEY_VOICE, selectedVoice).apply()
        tts?.let { applyVoice(it, selectedVoice) }
        return next.second
    }

    fun setVoice(ctx: Context, voiceName: String): Boolean {
        if (voices.none { it.first == voiceName }) return false
        selectedVoice = voiceName
        ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putString(KEY_VOICE, selectedVoice).apply()
        tts?.let { applyVoice(it, selectedVoice) }
        return true
    }

    /**
     * Feed a generation chunk; sentences are spoken as soon as they close.
     * Call [finishStream] when generation ends. Thread-safe: generation runs
     * on a worker thread while TTS callbacks fire on the engine's thread.
     */
    @Synchronized
    fun feed(chunk: String) {
        if (chunk.isEmpty()) return
        if (neuralActive) { NeuralVoice.feed(chunk); return }
        if (!ready) return
        buffer.append(chunk)
        var i = 0
        val b = buffer
        while (i < b.length) {
            val c = b[i]
            if (c == '。' || c == '！' || c == '？' || c == '!' || c == '?' || c == '\n') {
                val sentence = b.substring(0, i + 1).trim()
                if (sentence.isNotEmpty()) {
                    if (speaking) pending.add(clean(sentence)) else speakNow(clean(sentence), last = false)
                }
                b.delete(0, i + 1)
                i = 0
                continue
            }
            i++
        }
    }

    /** Generation done: flush the remaining buffer as the final sentence. */
    @Synchronized
    fun finishStream() {
        if (neuralActive) { NeuralVoice.finishStream(); return }
        val rest = buffer.toString().trim()
        buffer.setLength(0)
        if (rest.isNotEmpty()) {
            if (speaking) pending.add(clean(rest)) else speakNow(clean(rest), last = true)
        } else {
            // mark the last queued sentence as the real last one: drain the
            // queue, keep the final element
            var last = ""
            while (true) {
                val next = pending.poll() ?: break
                if (last.isNotEmpty()) speakNow(last, last = false)
                last = next
            }
            if (last.isNotEmpty()) {
                speakNow(last, last = true)
            }
        }
    }

    /** One-shot speak (non-streaming path: template answers, bubbles). */
    @Synchronized
    fun speak(text: String) {
        if (neuralActive) { NeuralVoice.speak(clean(text)); return }
        if (!ready) return
        stop()
        speakNow(clean(text), last = true)
    }

    @Synchronized
    fun stop() {
        NeuralVoice.stop()
        pending.clear()
        buffer.setLength(0)
        speaking = false
        try { tts?.stop() } catch (_: Exception) {}
    }

    val isSpeaking: Boolean get() = speaking || (neuralActive && NeuralVoice.speaking)

    private fun speakNow(sentence: String, last: Boolean) {
        val t = tts ?: return
        if (sentence.isEmpty()) {
            if (last) speaking = false
            return
        }
        speaking = true
        lastUtterance = sentence
        t.speak(sentence, TextToSpeech.QUEUE_ADD, null, if (last) "stream-last" else "stream-${System.nanoTime()}")
    }

    /** Strip emoji/markers the engine would read aloud ("🐷" etc.). */
    private fun clean(s: String): String {
        val sb = StringBuilder()
        for (c in s) {
            if (c.code in 0x1F300..0x1FAFF || c.code == 0xFE0F) continue // emoji
            sb.append(c)
        }
        var out = sb.toString().trim()
        // collapse the reading-unfriendly bits
        out = out.replace("📖", "").replace("📚", "").replace("🔤", "")
        return out.trim()
    }
}