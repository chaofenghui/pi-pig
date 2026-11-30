package com.pipig.app

import android.content.Context
import android.util.Log
import com.geniex.sdk.GenieXSdk
import com.geniex.sdk.ModelManagerWrapper
import com.geniex.sdk.VlmWrapper
import com.geniex.sdk.bean.GenerationConfig
import com.geniex.sdk.bean.HubSource
import com.geniex.sdk.bean.LlmStreamResult
import com.geniex.sdk.bean.ModelConfig
import com.geniex.sdk.bean.ModelPullInput
import com.geniex.sdk.bean.SamplerConfig
import com.geniex.sdk.bean.VlmChatMessage
import com.geniex.sdk.bean.VlmContent
import com.geniex.sdk.bean.VlmCreateInput
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

/**
 * On-device audio brain: Gemma-4-E2B-it (audio-capable VLM) via GenieX on the
 * Hexagon NPU. The pad's MagicVoice RecognitionService records but never returns
 * results to third-party apps, so we record PCM ourselves (AudioRecord) and let
 * the model hear the WAV directly — fully on-device, no cloud ASR.
 *
 * ~4 GB download on first use (weights + conformer audio mmproj), resumable,
 * from ModelScope in China locale. After that everything stays on the pad.
 */
object AudioBrain {
    private const val TAG = "PiPigAudio"
    // Primary: dedicated Qwen3-ASR (0.6B, Q8_0 + mmproj ~1GB) — the pinned
    // llama.cpp now has the qwen3a audio projector, so the old "HTP rejects
    // ASR encoder ops" blocker may be gone. UNVERIFIED on this pad: if load
    // or first transcription fails we fall back to Gemma automatically.
    const val ASR_MODEL = "ggml-org/Qwen3-ASR-0.6B-GGUF"
    const val ASR_PRECISION = "Q8_0"
    // Fallback: Gemma-4-E2B audio VLM (known-good on HTP, ~4GB).
    const val MODEL = "google/gemma-4-E2B-it-qat-q4_0-gguf"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile var state: String = "uninit"; private set
    @Volatile var detail: String = ""; private set
    @Volatile var progressPct: Int = 0; private set
    /** which engine is live: "asr" | "gemma" | "" */
    @Volatile var engineKind: String = ""; private set
    private var vlm: VlmWrapper? = null
    private var starting = false
    /** ASR failed at runtime once → don't retry it this process lifetime */
    @Volatile private var asrBroken = false

    val ready: Boolean get() = state == "ready"

    fun statusLine(): String = when (state) {
        "downloading" -> "📥 下载语音大脑 $progressPct%（仅首次）"
        "loading" -> "⏳ 正在把语音模型装进 NPU…"
        "ready" -> "🧠 语音大脑就绪 — 直接对我说话"
        "failed" -> "⚠️ 语音模型不可用：$detail"
        else -> ""
    }

    @Synchronized
    fun start(ctx: Context) {
        if (starting || state == "ready" || state == "downloading" || state == "loading") return
        starting = true
        state = "loading"; detail = ""
        val app = ctx.applicationContext
        val prefs = app.getSharedPreferences("pipig", Context.MODE_PRIVATE)
        val zh = java.util.Locale.getDefault().language == "zh"
        val hub = if (prefs.getString("model_source", if (zh) "ms" else "hf") == "ms") HubSource.MODELSCOPE else HubSource.HUGGINGFACE
        scope.launch {
            try {
                GenieXSdk.getInstance().init(app)
                // 1. try the dedicated ASR model (small, fast, purpose-built)
                if (!asrBroken) {
                    val ok = runCatching { loadModel(app, hub, ASR_MODEL, ASR_PRECISION) }
                        .onFailure { Log.w(TAG, "ASR load failed, falling back to Gemma", it) }
                        .isSuccess
                    if (ok) {
                        engineKind = "asr"
                        state = "ready"
                        Log.i(TAG, "audio engine: Qwen3-ASR")
                        return@launch
                    }
                }
                // 2. fallback: Gemma audio VLM (known-good)
                loadModel(app, hub, MODEL, "Q4_0")
                engineKind = "gemma"
                state = "ready"
                Log.i(TAG, "audio engine: Gemma fallback")
            } catch (t: Throwable) {
                Log.e(TAG, "audio brain init failed", t)
                state = "failed"
                detail = (t.message ?: t.javaClass.simpleName).take(120)
            } finally {
                starting = false
            }
        }
    }

    /** Pull (if needed) + build one VLM; throws on any failure. */
    private suspend fun loadModel(app: Context, hub: HubSource, model: String, precision: String) {
        var paths = runCatching { ModelManagerWrapper.getPaths(model) }.getOrNull()
        if (paths == null) {
            state = "downloading"; progressPct = 0
            var pullError: String? = null
            ModelManagerWrapper.pullFlow(
                ModelPullInput(model_name = model, precision = precision, hub = hub)
            ).collect { ev ->
                when (ev) {
                    is ModelManagerWrapper.PullEvent.Progress -> {
                        val done = ev.files.sumOf { it.downloaded_bytes }
                        val total = ev.files.sumOf { it.total_bytes }
                        if (total > 0) progressPct = ((done * 100) / total).toInt().coerceIn(0, 99)
                    }
                    is ModelManagerWrapper.PullEvent.Completed -> { progressPct = 100 }
                    is ModelManagerWrapper.PullEvent.Error -> { pullError = ev.message }
                }
            }
            if (pullError != null) error(pullError!!)
            paths = ModelManagerWrapper.getPaths(model)
        }
        state = "loading"
        val p = paths ?: error("模型路径解析失败")
        val mmproj = p.mmproj_path ?: error("缺少音频编码器 mmproj")
        val old = vlm
        vlm = VlmWrapper.builder()
            .vlmCreateInput(
                VlmCreateInput(
                    model_path = p.model_path,
                    mmproj_path = mmproj,
                    config = ModelConfig(nCtx = 4096),
                    runtime_id = "llama_cpp",
                    compute_unit = null, // NPU
                )
            )
            .build()
            .getOrThrow()
        runCatching { old?.close() }
    }

    /** Runtime ASR failure → swap to Gemma in the background. */
    @Synchronized
    private fun fallbackToGemma(ctx: Context) {
        if (asrBroken || engineKind != "asr") return
        asrBroken = true
        Log.w(TAG, "ASR runtime failure — switching to Gemma")
        val app = ctx.applicationContext
        val prefs = app.getSharedPreferences("pipig", Context.MODE_PRIVATE)
        val zh = java.util.Locale.getDefault().language == "zh"
        val hub = if (prefs.getString("model_source", if (zh) "ms" else "hf") == "ms") HubSource.MODELSCOPE else HubSource.HUGGINGFACE
        scope.launch {
            runCatching { loadModel(app, hub, MODEL, "Q4_0") }
                .onSuccess { engineKind = "gemma"; state = "ready" }
                .onFailure { state = "failed"; detail = (it.message ?: "").take(120) }
        }
    }

    /**
     * Two-stage voice turn:
     *  1. Gemma transcribes the clip (short, fast — no persona reasoning).
     *  2. The transcript goes to the text brain with knowledge-base context
     *     (Qwen3 on NPU, or cloud fallback), so answers use the built-in
     *     textbooks/vocab instead of free-associating from raw audio.
     * Returns "ERR:…" on failure, otherwise the spoken reply.
     */
    fun transcribe(wavPath: String, ctx: Context? = null): String {
        val engine = vlm ?: return "ERR:语音模型还没就绪"
        val result = run {
            try {
                val contents = listOf(
                    VlmContent("audio", wavPath),
                    VlmContent("text", "请把这段中文语音逐字转写为简体中文。只输出说的话本身，不要解释、不要标点以外的任何内容。如果听不清，输出最接近的内容。"),
                )
                val msgs = arrayOf(VlmChatMessage("user", contents))
                val templated = runBlocking {
                    engine.applyChatTemplate(msgs, null, false).getOrThrow()
                }
                // greedy decoding for ASR: sampling introduces random homophone
                // errors; 160 tokens covers ~40 Chinese chars (15s clip max)
                val cfg = engine.injectMediaPathsToConfig(
                    msgs,
                    GenerationConfig(
                        maxTokens = 160,
                        samplerConfig = SamplerConfig(temperature = 0f, topK = 1)
                    )
                )
                runBlocking { engine.reset() }
                val sb = StringBuilder()
                var err: Throwable? = null
                runBlocking {
                    engine.generateStreamFlow(templated.formattedText, cfg).collect { r ->
                        when (r) {
                            is LlmStreamResult.Token -> sb.append(r.text)
                            is LlmStreamResult.Error -> err = r.throwable
                            is LlmStreamResult.Completed -> {}
                        }
                    }
                }
                err?.let { return@run "ERR:${it.message ?: "转写失败"}" }
                var text = sb.toString().trim()
                text = text.replace(Regex("<\\|[^>]*\\|>"), "").trim()
                if (text.isEmpty()) "ERR:没听清内容" else text
            } catch (t: Throwable) {
                "ERR:${t.message ?: t.javaClass.simpleName}"
            }
        }
        // ASR engine failed at runtime (HTP op rejection etc.) → swap to
        // Gemma so the NEXT turn works; this turn reports the error honestly.
        if (result.startsWith("ERR:") && engineKind == "asr" && ctx != null) {
            fallbackToGemma(ctx)
        }
        return result
    }

    /**
     * Hear a WAV clip and reply as the pig. Blocking; call from a worker thread.
     * The model both transcribes and answers in one pass — no separate ASR.
     */
    fun hear(wavPath: String, system: String): String {
        val engine = vlm ?: return "ERR:语音模型还没就绪"
        return try {
            val contents = listOf(
                VlmContent("audio", wavPath),
                VlmContent("text", "请先用中文逐字转写这段语音，然后以桌面小猪宠物的身份简短口语化回答（1-3句）。"),
            )
            val msgs = arrayOf(
                VlmChatMessage("system", listOf(VlmContent("text", system))),
                VlmChatMessage("user", contents),
            )
            val templated = runBlocking {
                engine.applyChatTemplate(msgs, null, false).getOrThrow()
            }
            val cfg = engine.injectMediaPathsToConfig(msgs, GenerationConfig(maxTokens = 300))
            // Clear KV cache — audio prompts differ each turn, prefix reuse fails otherwise
            runBlocking { engine.reset() }
            val sb = StringBuilder()
            var err: Throwable? = null
            runBlocking {
                engine.generateStreamFlow(templated.formattedText, cfg).collect { r ->
                    when (r) {
                        is LlmStreamResult.Token -> sb.append(r.text)
                        is LlmStreamResult.Error -> err = r.throwable
                        is LlmStreamResult.Completed -> {}
                    }
                }
            }
            err?.let { return "ERR:${it.message ?: "推理失败"}" }
            val text = sb.toString().trim()
            if (text.isEmpty()) "ERR:模型没有输出" else text
        } catch (t: Throwable) {
            "ERR:${t.message ?: t.javaClass.simpleName}"
        }
    }

    fun shutdown() {
        runCatching { vlm?.close() }
        vlm = null
        state = "uninit"
    }
}