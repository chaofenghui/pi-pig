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
 * Flow: on service start (and at most once per day) download manifest.json,
 * VERIFY its RSA-SHA256 signature against the public key shipped in assets,
 * then download each data file and check its SHA-256 against the signed
 * manifest before the atomic swap + PigNative.reloadKnowledge(dir). A
 * hijacked mirror can no longer inject content: unsigned or hash-mismatched
 * files are rejected outright. Any failure keeps the previous data; the Rust
 * side additionally falls back to the compiled-in copy if a file is missing
 * or corrupt, so a bad download can never brick the pig.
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

    /** Download + verify signature + hashes + swap. Returns true if any file changed. */
    private fun update(ctx: Context): Boolean {
        val target = dir(ctx)
        // 1. signed manifest — the trust anchor for everything below
        val manifestBytes = download("manifest.json", minSize = 128)
            ?: throw IllegalStateException("无法下载签名清单")
        val manifest = org.json.JSONObject(String(manifestBytes, Charsets.UTF_8))
        val filesObj = manifest.getJSONObject("files")
        val sig = android.util.Base64.decode(manifest.getString("sig"), android.util.Base64.NO_WRAP)
        // canonical body must match tools/sign_kb.py: sorted keys, compact
        val keys = filesObj.keys().asSequence().sorted().toList()
        val canonical = keys.joinToString(",", "{", "}") { "\"$it\":\"${filesObj.getString(it)}\"" }
        if (!verifySignature(canonical.toByteArray(Charsets.UTF_8), sig, ctx)) {
            throw SecurityException("知识库签名验证失败 — 拒绝更新")
        }
        // 2. each file: download, hash-check against the SIGNED manifest, swap
        var anyChanged = false
        for (name in keys) {
            val expected = filesObj.getString(name)
            val fresh = download(name) ?: continue
            val actual = java.security.MessageDigest.getInstance("SHA-256")
                .digest(fresh).joinToString("") { "%02x".format(it) }
            if (actual != expected) {
                Log.w(TAG, "$name rejected: sha256 mismatch (mirror tampered?)")
                continue
            }
            if (!looksLikeJsonArray(fresh)) {
                Log.w(TAG, "$name rejected: not a non-empty JSON array")
                continue
            }
            val live = File(target, name)
            if (live.exists() && live.readBytes().contentEquals(fresh)) continue
            val tmp = File(target, "$name.tmp")
            tmp.writeBytes(fresh)
            if (live.exists()) live.delete()
            if (!tmp.renameTo(live)) {
                tmp.copyTo(live, overwrite = true)
                tmp.delete()
            }
            anyChanged = true
            Log.i(TAG, "$name updated + verified (${fresh.size} bytes)")
        }
        return anyChanged
    }

    /** RSA-SHA256 verify with the public key bundled in APK assets. */
    private fun verifySignature(body: ByteArray, sig: ByteArray, ctx: Context): Boolean {
        return try {
            val pem = ctx.assets.open("kb_signing_pub.pem").bufferedReader().use { it.readText() }
            val b64 = pem.replace("-----BEGIN PUBLIC KEY-----", "")
                .replace("-----END PUBLIC KEY-----", "").replace("\\s".toRegex(), "")
            val keyBytes = android.util.Base64.decode(b64, android.util.Base64.NO_WRAP)
            val pub = java.security.KeyFactory.getInstance("RSA")
                .generatePublic(java.security.spec.X509EncodedKeySpec(keyBytes))
            java.security.Signature.getInstance("SHA256withRSA").apply {
                initVerify(pub)
                update(body)
            }.verify(sig)
        } catch (t: Throwable) {
            Log.e(TAG, "signature verify error", t)
            false
        }
    }

    private fun download(name: String, minSize: Int = 1024): ByteArray? {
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
                    if (bytes.size < minSize) continue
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