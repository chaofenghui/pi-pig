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
 * Photo homework grading: Qwen3-VL-4B (image-capable VLM) via GenieX on the
 * Hexagon NPU. Loaded LAZILY on first photo and RELEASED after each grading
 * turn — three models resident at once (Gemma audio + Qwen text + VL) would
 * exhaust pad memory. Weights stay on disk; reload is the price of coexistence.
 *
 * Output contract: one line per question, strictly
 *   题目|学科|学生答案|正确答案|对/错
 * so PigService can parse mistakes into the mistake book. Unparseable output
 * is still read aloud as-is (the child always gets feedback).
 */
object VisionBrain {
    private const val TAG = "PiPigVision"
    const val MODEL = "unsloth/Qwen3-VL-4B-Instruct-GGUF"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile var state: String = "uninit"; private set
    @Volatile var progressPct: Int = 0; private set
    private var vlm: VlmWrapper? = null
    private var starting = false

    val ready: Boolean get() = state == "ready"

    fun statusLine(): String = when (state) {
        "downloading" -> "📥 下载批改视觉模型 $progressPct%（约3GB，仅首次）"
        "loading" -> "⏳ 正在把视觉模型装进 NPU…"
        "ready" -> ""
        "failed" -> "⚠️ 视觉模型不可用"
        else -> "⏳ 视觉模型准备中…"
    }

    /** Begin download/load in the background; safe to call repeatedly. */
    @Synchronized
    fun start(ctx: Context) {
        if (!DeviceTier.onDeviceCapable) {
            state = "failed"
            return
        }
        if (starting || state == "ready" || state == "downloading" || state == "loading") return
        starting = true
        state = "loading"
        val app = ctx.applicationContext
        val prefs = app.getSharedPreferences("pipig", Context.MODE_PRIVATE)
        val zh = java.util.Locale.getDefault().language == "zh"
        val hub = if (prefs.getString("model_source", if (zh) "ms" else "hf") == "ms") HubSource.MODELSCOPE else HubSource.HUGGINGFACE
        scope.launch {
            try {
                GenieXSdk.getInstance().init(app)
                var paths = runCatching { ModelManagerWrapper.getPaths(MODEL) }.getOrNull()
                if (paths == null) {
                    state = "downloading"; progressPct = 0
                    var pullError: String? = null
                    ModelManagerWrapper.pullFlow(
                        ModelPullInput(model_name = MODEL, precision = "Q4_0", hub = hub)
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
                val mmproj = p.mmproj_path ?: error("缺少视觉编码器 mmproj")
                vlm = VlmWrapper.builder()
                    .vlmCreateInput(
                        VlmCreateInput(
                            model_path = p.model_path,
                            mmproj_path = mmproj,
                            config = ModelConfig(nCtx = 4096),
                            runtime_id = "llama_cpp",
                            compute_unit = DeviceTier.computeUnit,
                        )
                    )
                    .build()
                    .getOrThrow()
                state = "ready"
                Log.i(TAG, "vision model ready")
            } catch (t: Throwable) {
                Log.e(TAG, "vision init failed", t)
                state = "failed"
            } finally {
                starting = false
            }
        }
    }

    /**
     * Grade a homework photo. Blocking; call from a worker thread.
     * Returns the model's raw line-per-question output, or "ERR:…".
     */
    fun grade(imagePath: String): String {
        val engine = vlm ?: return "ERR:${statusLine().ifEmpty { "视觉模型还没就绪" }}"
        return try {
            val contents = listOf(
                VlmContent("image", imagePath),
                VlmContent("text",
                    "你是作业批改老师。仔细看这张作业照片，逐题批改。" +
                    "每道题严格输出一行，格式：题目|学科|学生答案|正确答案|对 或 错。" +
                    "学科只能是：数学、语文、英语、物理、化学、生物、历史、地理之一。" +
                    "学生没写的题，学生答案填「未作答」，判「错」。" +
                    "不要输出任何其他内容。如果照片看不清题目，只输出一行：看不清||||错"),
            )
            val msgs = arrayOf(VlmChatMessage("user", contents))
            val templated = runBlocking { engine.applyChatTemplate(msgs, null, false).getOrThrow() }
            val cfg = engine.injectMediaPathsToConfig(
                msgs,
                GenerationConfig(maxTokens = 512, samplerConfig = SamplerConfig(temperature = 0f, topK = 1))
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
            err?.let { return "ERR:${it.message ?: "批改失败"}" }
            val text = sb.toString().trim()
            if (text.isEmpty()) "ERR:没看清作业内容" else text
        } catch (t: Throwable) {
            "ERR:${t.message ?: t.javaClass.simpleName}"
        }
    }

    /** Free NPU/memory after a grading turn; weights remain on disk. */
    fun release() {
        runCatching { vlm?.close() }
        vlm = null
        if (state == "ready") state = "uninit"
    }
}