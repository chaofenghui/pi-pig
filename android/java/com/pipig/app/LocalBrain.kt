package com.pipig.app

import android.content.Context
import android.util.Log
import com.geniex.sdk.GenieXSdk
import com.geniex.sdk.LlmWrapper
import com.geniex.sdk.ModelManagerWrapper
import com.geniex.sdk.bean.ChatMessage
import com.geniex.sdk.bean.GenerationConfig
import com.geniex.sdk.bean.HubSource
import com.geniex.sdk.bean.LlmCreateInput
import com.geniex.sdk.bean.LlmStreamResult
import com.geniex.sdk.bean.ModelConfig
import com.geniex.sdk.bean.ModelPullInput
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

/**
 * On-device LLM brain via Qualcomm GenieX (Hexagon NPU).
 *
 * Default model: Qwen3-4B-Instruct-2507 GGUF (Q4_0, ~2.4GB) — non-thinking,
 * multilingual, runs on the Snapdragon 8 Elite Gen 5 NPU through the
 * llama.cpp runtime. Weights are pulled once (resumable) from HuggingFace,
 * or ModelScope when the user picks the China mirror. After download
 * everything stays on the device.
 *
 * States: Uninit → Downloading(pct) → Loading → Ready | Failed(msg).
 * PigService polls [statusLine] for the bubble and calls [chat] only when ready.
 */
object LocalBrain {
    private const val TAG = "PiPigBrain"
    /** Tier-sized: 4B on flagship NPU, 1.7B on the GPU path. */
    val MODEL: String get() = DeviceTier.textModel
    private const val PRECISION = "Q4_0"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile var state: String = "uninit"; private set
    @Volatile var detail: String = ""; private set
    @Volatile var progressPct: Int = 0; private set
    private var llm: LlmWrapper? = null
    private var starting = false

    val ready: Boolean get() = state == "ready"

    fun statusLine(): String = when (state) {
        "downloading" -> "📥 下载端侧模型 $progressPct%（仅首次，之后完全离线）"
        "loading" -> "⏳ 正在把模型装进 NPU…"
        "ready" -> "🧠 端侧大脑已就绪 — 数据不出机"
        "failed" -> "⚠️ 端侧模型不可用：$detail"
        else -> ""
    }

    /** Idempotent; safe to call on every service start. */
    @Synchronized
    fun start(ctx: Context) {
        if (!DeviceTier.onDeviceCapable) {
            state = "failed"; detail = "此设备不支持端侧模型，请配置云端API"
            return
        }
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
                // Fast path: weights already on disk → skip the network entirely.
                var paths = runCatching { ModelManagerWrapper.getPaths(MODEL) }.getOrNull()
                if (paths == null) {
                    state = "downloading"; progressPct = 0
                    var pullError: String? = null
                    ModelManagerWrapper.pullFlow(
                        ModelPullInput(model_name = MODEL, precision = PRECISION, hub = hub)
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
                    paths = ModelManagerWrapper.getPaths(MODEL)
                }
                state = "loading"
                val p = paths ?: error("模型路径解析失败")
                llm = LlmWrapper.builder()
                    .llmCreateInput(
                        LlmCreateInput(
                            model_path = p.model_path,
                            config = ModelConfig(nCtx = 4096),
                            runtime_id = "llama_cpp",
                            compute_unit = DeviceTier.computeUnit,
                        )
                    )
                    .build()
                    .getOrThrow()
                state = "ready"
                Log.i(TAG, "local model ready: ${p.model_path}")
            } catch (t: Throwable) {
                Log.e(TAG, "local brain init failed", t)
                state = "failed"
                detail = (t.message ?: t.javaClass.simpleName).take(120)
            } finally {
                starting = false
            }
        }
    }

    /**
     * Blocking one-shot chat for the service's worker thread.
     * Returns the reply, or "ERR:<reason>". Qwen3 thinking mode is disabled —
     * a voice pet wants short spoken answers, not an essay of deliberation.
     */
    fun chat(system: String, history: List<Pair<String, String>>, userText: String): String =
        chat(system, history, userText, 128)

    fun chat(system: String, history: List<Pair<String, String>>, userText: String, maxTokens: Int): String {
        val sb = StringBuilder()
        val err = chatStream(system, history, userText, maxTokens) { sb.append(it) }
        if (err != null) return "ERR:$err"
        val text = sb.toString()
            .replace(Regex("<[\\s\\S]*?</think>"), "")
            .trim()
        return if (text.isEmpty()) "ERR:模型没有输出" else text
    }

    /**
     * Streaming chat: [onToken] fires per generated token (worker thread —
     * feed VoiceBox directly, it is thread-safe). Returns null on success or
     * an error message. The caller accumulates the full text for the bubble.
     */
    fun chatStream(
        system: String,
        history: List<Pair<String, String>>,
        userText: String,
        maxTokens: Int,
        onToken: (String) -> Unit,
    ): String? {
        val engine = llm ?: return "端侧模型还没就绪"
        return try {
            val msgs = ArrayList<ChatMessage>()
            msgs.add(ChatMessage("system", system))
            for ((role, content) in history) msgs.add(ChatMessage(role, content))
            msgs.add(ChatMessage("user", userText))
            val templated = runBlocking {
                engine.applyChatTemplate(msgs.toTypedArray(), null, false).getOrThrow()
            }
            var err: Throwable? = null
            runBlocking {
                engine.generateStreamFlow(
                    templated.formattedText,
                    null, null, 0,
                    GenerationConfig(maxTokens = maxTokens),
                ).collect { r ->
                    when (r) {
                        is LlmStreamResult.Token -> onToken(r.text)
                        is LlmStreamResult.Error -> err = r.throwable
                        is LlmStreamResult.Completed -> {}
                    }
                }
            }
            err?.let { it.message ?: "推理失败" }
        } catch (t: Throwable) {
            t.message ?: t.javaClass.simpleName
        }
    }

    fun shutdown() {
        runCatching { llm?.close() }
        llm = null
        state = "uninit"
    }
}