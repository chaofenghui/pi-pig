package com.pipig.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.util.Log
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors

/**
 * In-app self-update: the pad pulls new APKs from GitHub Releases by
 * itself — no more PC-side adb push for every build.
 *
 * Trust chain (same key as the knowledge base):
 *   update.json in the repo root carries {versionCode, versionName,
 *   sha256, url, notes} + an RSA-SHA256 signature over the canonical
 *   string-map (sorted keys, compact). We verify with the bundled
 *   public key BEFORE trusting anything, then hash-check the downloaded
 *   APK against the SIGNED sha256. A hijacked mirror cannot ship code.
 *
 * Install uses the PackageInstaller session API: the system shows its
 * own confirmation dialog (guardian taps 安装), no unknown-sources
 * permission dance. The APK signature must match the installed app —
 * Android enforces that itself, so a foreign-signed APK is rejected
 * even if every check above passed.
 *
 * NOTE: the FIRST build with this class still needs one manual install;
 * every version after it updates over the air.
 */
object AppUpdater {
    private const val TAG = "PiPigUpdate"
    private const val PREFS = "pipig"
    private const val LAST_CHECK = "app_update_last_check"
    private const val INTERVAL_MS = 24L * 60 * 60 * 1000
    private const val CHANNEL = "pipig_update"
    const val ACTION_DOWNLOAD = "com.pipig.app.UPDATE_DOWNLOAD"
    const val ACTION_INSTALL_STATUS = "com.pipig.app.UPDATE_INSTALL_STATUS"

    private val META_BASES = listOf(
        "https://raw.githubusercontent.com/chaofenghui/pi-pig/main/",
        "https://ghproxy.net/https://raw.githubusercontent.com/chaofenghui/pi-pig/main/",
        "https://gh-proxy.com/https://raw.githubusercontent.com/chaofenghui/pi-pig/main/",
    )

    private val executor = Executors.newSingleThreadExecutor()
    @Volatile private var running = false

    data class Meta(val code: Int, val name: String, val sha256: String, val url: String, val notes: String)
    @Volatile private var pending: Meta? = null

    fun checkAsync(ctx: Context, force: Boolean = false, onDone: ((String) -> Unit)? = null) {
        if (running) { onDone?.invoke("正在检查…"); return }
        val app = ctx.applicationContext
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (!force && System.currentTimeMillis() - prefs.getLong(LAST_CHECK, 0) < INTERVAL_MS) {
            onDone?.invoke("今日已检查"); return
        }
        running = true
        executor.execute {
            var msg: String
            try {
                val m = fetchMeta(app)
                prefs.edit().putLong(LAST_CHECK, System.currentTimeMillis()).apply()
                val cur = currentCode(app)
                if (m != null && m.code > cur) {
                    pending = m
                    msg = "发现新版本 v${m.name}"
                    if (!force) notify(app, 1, "🐷 小猪有新版本 v${m.name}",
                        m.notes.ifEmpty { "点我下载更新（约125MB）" }, downloadIntent(app))
                    else { downloadAndInstall(app); msg = "开始下载 v${m.name}…" }
                } else {
                    msg = "已是最新版本"
                }
            } catch (t: Throwable) {
                Log.w(TAG, "check failed: ${t.message}")
                msg = "检查失败：${t.message ?: t.javaClass.simpleName}"
                prefs.edit().putLong(LAST_CHECK, System.currentTimeMillis()).apply()
            } finally { running = false }
            onDone?.invoke(msg)
        }
    }

    /** Download the pending (or freshly fetched) APK, verify, launch installer. */
    fun downloadAndInstall(ctx: Context) {
        val app = ctx.applicationContext
        executor.execute {
            val m = pending ?: fetchMeta(app)?.also { pending = it }
            if (m == null || m.code <= currentCode(app)) {
                notify(app, 1, "🐷 已是最新版本", "无需更新", null); return@execute
            }
            try {
                ensureChannel(app)
                val nm = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                val out = File(app.filesDir, "update.apk")
                val urls = listOf(m.url,
                    "https://ghproxy.net/${m.url}", "https://gh-proxy.com/${m.url}")
                var ok = false
                for (u in urls) {
                    try {
                        val conn = URL(u).openConnection() as HttpURLConnection
                        conn.connectTimeout = 15_000; conn.readTimeout = 120_000
                        conn.instanceFollowRedirects = true
                        conn.setRequestProperty("User-Agent", "PiPig-Updater")
                        try {
                            if (conn.responseCode != 200) continue
                            val total = conn.contentLengthLong.takeIf { it > 0 } ?: 130_000_000L
                            var done = 0L; var lastPct = -1
                            val tmp = File(app.filesDir, "update.apk.tmp")
                            conn.inputStream.use { input ->
                                tmp.outputStream().use { o ->
                                    val buf = ByteArray(128 * 1024)
                                    while (true) {
                                        val n = input.read(buf); if (n <= 0) break
                                        o.write(buf, 0, n); done += n
                                        val pct = (done * 100 / total).toInt()
                                        if (pct / 10 != lastPct / 10) {
                                            lastPct = pct
                                            nm.notify(1, progress(app, "⬇️ 下载新版本 v${m.name}", pct))
                                        }
                                    }
                                }
                            }
                            tmp.renameTo(out)
                            ok = true; break
                        } finally { conn.disconnect() }
                    } catch (t: Throwable) { Log.d(TAG, "mirror failed: $u (${t.message})") }
                }
                if (!ok) throw IllegalStateException("下载失败（所有镜像不可达）")
                // hash against the SIGNED manifest — non-negotiable
                val actual = java.security.MessageDigest.getInstance("SHA-256")
                    .digest(out.readBytes()).joinToString("") { "%02x".format(it) }
                if (!actual.equals(m.sha256, ignoreCase = true)) {
                    out.delete()
                    throw SecurityException("安装包校验失败 — 已丢弃")
                }
                install(app, out)
            } catch (t: Throwable) {
                Log.e(TAG, "update failed", t)
                notify(app, 1, "⚠️ 更新失败", t.message ?: "未知错误", downloadIntent(app))
            }
        }
    }

    private fun install(ctx: Context, apk: File) {
        val pi = ctx.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setSize(apk.length())
        val id = pi.createSession(params)
        pi.openSession(id).use { session ->
            apk.inputStream().use { input ->
                session.openWrite("base", 0, apk.length()).use { o ->
                    input.copyTo(o); session.fsync(o)
                }
            }
            val intent = Intent(ctx, InstallReceiver::class.java).setAction(ACTION_INSTALL_STATUS)
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or
                (if (android.os.Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
            session.commit(PendingIntent.getBroadcast(ctx, id, intent, flags).intentSender)
        }
        // the system confirmation arrives via InstallReceiver
    }

    private fun fetchMeta(ctx: Context): Meta? {
        val bytes = downloadBytes("update.json") ?: return null
        val obj = org.json.JSONObject(String(bytes, Charsets.UTF_8))
        val info = obj.getJSONObject("info")
        val sig = android.util.Base64.decode(obj.getString("sig"), android.util.Base64.NO_WRAP)
        val keys = info.keys().asSequence().sorted().toList()
        val canonical = keys.joinToString(",", "{", "}") { "\"$it\":\"${info.getString(it)}\"" }
        if (!verify(ctx, canonical.toByteArray(Charsets.UTF_8), sig)) {
            throw SecurityException("更新清单签名验证失败 — 拒绝")
        }
        return Meta(
            code = info.getString("versionCode").toInt(),
            name = info.getString("versionName"),
            sha256 = info.getString("sha256"),
            url = info.getString("url"),
            notes = info.optString("notes", ""),
        )
    }

    private fun verify(ctx: Context, body: ByteArray, sig: ByteArray): Boolean = try {
        val pem = ctx.assets.open("kb_signing_pub.pem").bufferedReader().use { it.readText() }
        val b64 = pem.replace("-----BEGIN PUBLIC KEY-----", "")
            .replace("-----END PUBLIC KEY-----", "").replace("\\s".toRegex(), "")
        val pub = java.security.KeyFactory.getInstance("RSA")
            .generatePublic(java.security.spec.X509EncodedKeySpec(
                android.util.Base64.decode(b64, android.util.Base64.NO_WRAP)))
        java.security.Signature.getInstance("SHA256withRSA").apply {
            initVerify(pub); update(body)
        }.verify(sig)
    } catch (t: Throwable) { Log.e(TAG, "verify error", t); false }

    private fun downloadBytes(name: String): ByteArray? {
        for (base in META_BASES) {
            try {
                val conn = URL(base + name).openConnection() as HttpURLConnection
                conn.connectTimeout = 10_000; conn.readTimeout = 30_000
                conn.setRequestProperty("User-Agent", "PiPig-Updater")
                try {
                    if (conn.responseCode != 200) continue
                    return conn.inputStream.use { it.readBytes() }
                } finally { conn.disconnect() }
            } catch (t: Throwable) { Log.d(TAG, "meta mirror failed: $base") }
        }
        return null
    }

    private fun currentCode(ctx: Context): Int =
        @Suppress("DEPRECATION")
        ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionCode

    private fun downloadIntent(ctx: Context): PendingIntent =
        PendingIntent.getBroadcast(ctx, 4101,
            Intent(ctx, InstallReceiver::class.java).setAction(ACTION_DOWNLOAD),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)

    private fun ensureChannel(ctx: Context) {
        if (android.os.Build.VERSION.SDK_INT >= 26) {
            (ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager)
                .createNotificationChannel(android.app.NotificationChannel(
                    CHANNEL, "应用更新", NotificationManager.IMPORTANCE_DEFAULT))
        }
    }

    private fun progress(ctx: Context, title: String, pct: Int): Notification =
        Notification.Builder(ctx, CHANNEL)
            .setContentTitle(title).setContentText("$pct%")
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setProgress(100, pct, false).setOngoing(true).build()

    private fun notify(ctx: Context, id: Int, title: String, text: String, tap: PendingIntent?) {
        ensureChannel(ctx)
        val b = Notification.Builder(ctx, CHANNEL)
            .setContentTitle(title).setContentText(text)
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setAutoCancel(true)
        if (tap != null) b.setContentIntent(tap)
        (ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).notify(id, b.build())
    }

    /** Handles notification taps + PackageInstaller status callbacks. */
    class InstallReceiver : BroadcastReceiver() {
        override fun onReceive(ctx: Context, intent: Intent) {
            when (intent.action) {
                ACTION_DOWNLOAD -> downloadAndInstall(ctx)
                ACTION_INSTALL_STATUS -> {
                    val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, -999)
                    if (status == PackageInstaller.STATUS_SUCCESS) {
                        Log.i(TAG, "update installed")
                        (ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).cancel(1)
                    } else if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                        // Android 14+ forbids starting the confirm activity
                        // from a receiver — show a notification the user taps
                        @Suppress("DEPRECATION")
                        val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT)
                        if (confirm != null) {
                            ensureChannel(ctx)
                            val pi = PendingIntent.getActivity(ctx, 4102, confirm,
                                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
                            val n = Notification.Builder(ctx, CHANNEL)
                                .setContentTitle("🐷 新版本已就绪")
                                .setContentText("点我确认安装（系统安装器）")
                                .setSmallIcon(android.R.drawable.stat_sys_download_done)
                                .setContentIntent(pi).setAutoCancel(true).build()
                            (ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager)
                                .notify(2, n)
                        }
                    } else {
                        val msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "安装被取消"
                        Log.w(TAG, "install status=$status $msg")
                        notify(ctx, 1, "⚠️ 安装未完成", msg, downloadIntent(ctx))
                    }
                }
            }
        }
    }
}