package com.pipig.app

import android.content.Context
import android.util.Log
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors

/**
 * Auto-updates the knowledge base (vocab.json / textbooks.json) from the
 * project's GitHub repo — no user action, no file transfer.
 *
 * Flow: on service start (and at most once per day) download both files to
 * *.tmp, validate them as non-empty JSON arrays, then atomically rename over
 * the live files and call PigNative.reloadKnowledge(dir). Any failure keeps
 * the previous data; the Rust side additionally falls back to the compiled-in
 * copy if a file is missing or corrupt, so a bad download can never brick
 * the pig.
 *
 * Mirrors: raw.githubusercontent.com first, then gh-proxy style mirrors for
 * networks where GitHub raw is unreachable (China).
 */
object KnowledgeUpdater {
    private const val TAG = "PiPigKB"
    private const val PREF_KEY_LAST_CHECK = "kb_last_check"
    private const val CHECK_INTERVAL_MS = 24L * 60 * 60 * 1000 // 1 day

    private val BASES = listOf(
        "https://raw.githubusercontent.com/chaofenghui/pi-pig/main/core/data/",
        "https://ghproxy.net/https://raw.githubusercontent.com/chaofenghui/pi-pig/main/core/data/",
        "https://gh-proxy.com/https://raw.githubusercontent.com/chaofenghui/pi-pig/main/core/data/",
    )
    private val FILES = listOf("vocab.json", "textbooks.json", "exercises.json")

    private val executor = Executors.newSingleThreadExecutor()
    @Volatile private var running = false

    fun dir(ctx: Context): File = File(ctx.filesDir, "knowledge").apply { mkdirs() }

    /**
     * Kick off an update check on a background thread. Cheap to call on every
     * service start: throttled to once per day unless [force].
     * [onDone] (main thread not guaranteed) reports (updated, message).
     */
    fun checkAsync(ctx: Context, force: Boolean = false, onDone: ((Boolean, String) -> Unit)? = null) {
        if (running) { onDone?.invoke(false, "正在更新中"); return }
        val app = ctx.applicationContext
        val prefs = app.getSharedPreferences("pipig", Context.MODE_PRIVATE)
        val last = prefs.getLong(PREF_KEY_LAST_CHECK, 0)
        if (!force && System.currentTimeMillis() - last < CHECK_INTERVAL_MS) {
            onDone?.invoke(false, "今日已检查")
            return
        }
        running = true
        executor.execute {
            var updated = false
            var msg = "无更新"
            try {
                updated = update(app)
                msg = if (updated) "知识库已更新" else "知识库已是最新"
                prefs.edit().putLong(PREF_KEY_LAST_CHECK, System.currentTimeMillis()).apply()
                if (updated) {
                    PigNative.reloadKnowledge(dir(app).absolutePath)
                }
            } catch (t: Throwable) {
                Log.w(TAG, "update failed: ${t.message}")
                msg = "更新失败：${t.message ?: t.javaClass.simpleName}"
                // still record the attempt so a dead network doesn't retry
                // on every service restart
                prefs.edit().putLong(PREF_KEY_LAST_CHECK, System.currentTimeMillis()).apply()
            } finally {
                running = false
            }
            onDone?.invoke(updated, msg)
        }
    }

    /** Download + validate + swap. Returns true if any file changed. */
    private fun update(ctx: Context): Boolean {
        val target = dir(ctx)
        var anyChanged = false
        for (name in FILES) {
            val fresh = download(name) ?: continue // all mirrors failed → keep old
            if (!looksLikeJsonArray(fresh)) {
                Log.w(TAG, "$name rejected: not a non-empty JSON array")
                continue
            }
            val live = File(target, name)
            if (live.exists() && live.readBytes().contentEquals(fresh)) continue
            // atomic-ish swap: write tmp next to target, then rename over
            val tmp = File(target, "$name.tmp")
            tmp.writeBytes(fresh)
            if (live.exists()) live.delete()
            if (!tmp.renameTo(live)) {
                // rename can fail across weird filesystems; fall back to copy
                tmp.copyTo(live, overwrite = true)
                tmp.delete()
            }
            anyChanged = true
            Log.i(TAG, "$name updated (${fresh.size} bytes)")
        }
        return anyChanged
    }

    private fun download(name: String): ByteArray? {
        for (base in BASES) {
            try {
                val conn = URL(base + name).openConnection() as HttpURLConnection
                conn.connectTimeout = 10_000
                conn.readTimeout = 30_000
                conn.instanceFollowRedirects = true
                conn.setRequestProperty("User-Agent", "PiPig-KB-Updater")
                try {
                    if (conn.responseCode != 200) continue
                    val bytes = conn.inputStream.use { it.readBytes() }
                    // sanity: vocab is ~1.2MB, textbooks ~90KB; anything tiny
                    // is an error page, not data
                    if (bytes.size < 1024) continue
                    return bytes
                } finally {
                    conn.disconnect()
                }
            } catch (t: Throwable) {
                Log.d(TAG, "mirror failed for $name: $base (${t.message})")
            }
        }
        return null
    }

    /** Cheap structural check before handing data to the Rust loader. */
    private fun looksLikeJsonArray(bytes: ByteArray): Boolean {
        val head = bytes.take(64).toByteArray().toString(Charsets.UTF_8).trimStart()
        val tail = bytes.takeLast(64).toByteArray().toString(Charsets.UTF_8).trimEnd()
        return head.startsWith("[") && tail.endsWith("]")
    }
}