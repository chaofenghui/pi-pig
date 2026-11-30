package com.pipig.app

import android.content.Context
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.HttpURLConnection
import java.net.URL

/**
 * Cloud brain (DeepSeek / any OpenAI-compatible endpoint), STREAMING.
 *
 * The old cloud path was a blocking non-stream HTTP call — the child waited
 * for the ENTIRE reply before hearing anything. This one reads SSE chunks
 * and feeds VoiceBox sentence-by-sentence, so first-sentence latency is
 * network RTT (~0.3s measured) + first-sentence generation, comparable to
 * the on-device path but with cloud-grade quality.
 *
 * Used for: subjective grading, story generation, and hard questions the
 * on-device model answers poorly. Only active when the user configured a
 * key — without one everything stays on-device.
 */
object CloudBrain {
    private const val TAG = "PiPigCloud"

    fun configured(ctx: Context): Boolean {
        val prefs = ctx.getSharedPreferences("pipig", Context.MODE_PRIVATE)
        return !prefs.getString("api_key", "").isNullOrEmpty()
    }

    /**
     * Streaming chat. [onToken] fires per delta (worker thread). Returns the
     * full text, or "ERR:…" on failure. Blocking — call from a worker thread.
     */
    fun chatStream(
        ctx: Context,
        system: String,
        history: List<Pair<String, String>>,
        userText: String,
        maxTokens: Int = 256,
        onToken: (String) -> Unit,
    ): String {
        val prefs = ctx.getSharedPreferences("pipig", Context.MODE_PRIVATE)
        val apiKey = prefs.getString("api_key", "") ?: ""
        if (apiKey.isEmpty()) return "ERR:未配置云端API"
        val baseUrl = (prefs.getString("base_url", "https://api.deepseek.com/v1") ?: "https://api.deepseek.com/v1").trimEnd('/')
        val model = prefs.getString("model", "deepseek-chat") ?: "deepseek-chat"

        val messages = JSONArray()
        messages.put(JSONObject().put("role", "system").put("content", system))
        for ((role, content) in history) {
            messages.put(JSONObject().put("role", role).put("content", content))
        }
        messages.put(JSONObject().put("role", "user").put("content", userText))
        val body = JSONObject()
            .put("model", model)
            .put("messages", messages)
            .put("max_tokens", maxTokens)
            .put("stream", true)
            .toString()

        var conn: HttpURLConnection? = null
        return try {
            conn = URL("$baseUrl/chat/completions").openConnection() as HttpURLConnection
            conn.requestMethod = "POST"
            conn.connectTimeout = 10_000
            conn.readTimeout = 60_000
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/json")
            conn.setRequestProperty("Authorization", "Bearer $apiKey")
            conn.setRequestProperty("Accept", "text/event-stream")
            conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }

            if (conn.responseCode != 200) {
                val errBody = runCatching { conn.errorStream?.bufferedReader()?.readText() }.getOrNull() ?: ""
                return "ERR:云端API ${conn.responseCode}: ${errBody.take(120)}"
            }

            val sb = StringBuilder()
            BufferedReader(InputStreamReader(conn.inputStream, Charsets.UTF_8)).use { reader ->
                while (true) {
                    val line = reader.readLine() ?: break
                    if (!line.startsWith("data:")) continue
                    val data = line.removePrefix("data:").trim()
                    if (data == "[DONE]") break
                    try {
                        val delta = JSONObject(data)
                            .optJSONArray("choices")?.optJSONObject(0)
                            ?.optJSONObject("delta")
                            ?.optString("content", "") ?: ""
                        if (delta.isNotEmpty()) {
                            sb.append(delta)
                            onToken(delta)
                        }
                    } catch (_: Exception) { /* skip malformed chunk */ }
                }
            }
            val text = sb.toString().trim()
            if (text.isEmpty()) "ERR:云端没有输出" else text
        } catch (t: Throwable) {
            Log.w(TAG, "cloud chat failed", t)
            "ERR:云端请求失败：${t.message ?: t.javaClass.simpleName}"
        } finally {
            conn?.disconnect()
        }
    }
}