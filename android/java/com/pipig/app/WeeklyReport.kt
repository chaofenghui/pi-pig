package com.pipig.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import java.util.Calendar

/**
 * Weekly learning report — all statistics stay LOCAL.
 *
 * The progress book keeps all-time counters; this class snapshots them once
 * a week (SharedPreferences) and notifies the guardian with the DELTA:
 * days active, quizzes/exercises attempted and correct, photos graded,
 * stories heard, XP gained. Tapping opens the pig's progress card.
 *
 * Checked on service start (cheap, throttled to 7 days) — no extra alarm
 * needed; the daily reminder already wakes the service regularly.
 */
object WeeklyReport {
    private const val TAG = "PiPigWeekly"
    private const val PREFS = "pipig"
    private const val KEY_LAST = "weekly_last_ms"
    private const val KEY_SNAPSHOT = "weekly_snapshot"
    private const val INTERVAL_MS = 7L * 24 * 60 * 60 * 1000
    private const val NOTIFY_ID = 4002
    private const val CHANNEL = "pipig_reminder"

    /** Call on service start; posts a report if a week has passed. */
    fun check(ctx: Context) {
        val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val now = System.currentTimeMillis()
        val last = prefs.getLong(KEY_LAST, 0)
        val current = PigNative.weeklyStats()
        if (last == 0L) {
            // first run: establish the baseline, no report yet
            prefs.edit().putLong(KEY_LAST, now).putString(KEY_SNAPSHOT, current).apply()
            return
        }
        if (now - last < INTERVAL_MS) return
        val prev = prefs.getString(KEY_SNAPSHOT, "") ?: ""
        prefs.edit().putLong(KEY_LAST, now).putString(KEY_SNAPSHOT, current).apply()
        val report = buildReport(prev, current) ?: return
        post(ctx, report)
    }

    /** Delta report text, or null if nothing happened this week. */
    private fun buildReport(prev: String, current: String): String? {
        val p = prev.split("|").map { it.toLongOrNull() ?: 0 }
        val c = current.split("|").map { it.toLongOrNull() ?: 0 }
        if (p.size < 11 || c.size < 11) return null
        // indices: 0 days,1 streak,2 best,3 quizzes,4 qright,5 ex,6 exright,
        //          7 photos,8 stories,9 xp,10 level
        val quizzes = c[3] - p[3]
        val qright = c[4] - p[4]
        val ex = c[5] - p[5]
        val exright = c[6] - p[6]
        val photos = c[7] - p[7]
        val stories = c[8] - p[8]
        val xp = c[9] - p[9]
        val days = c[0] - p[0]
        if (quizzes + ex + photos + stories == 0L) return null
        val sb = StringBuilder("📊 本周学习报告：")
        sb.append("学习${days}天")
        if (quizzes > 0) sb.append("，单词测验${quizzes}题对${qright}")
        if (ex > 0) sb.append("，练习${ex}题对${exright}")
        if (photos > 0) sb.append("，批改作业${photos}次")
        if (stories > 0) sb.append("，听故事${stories}个")
        sb.append("。+${xp}经验，现在Lv.${c[10]}")
        if (c[1] > 0) sb.append("，连续${c[1]}天🔥")
        sb.append("。点我看看小猪的进步！")
        return sb.toString()
    }

    private fun post(ctx: Context, text: String) {
        val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (Build.VERSION.SDK_INT >= 26) {
            nm.createNotificationChannel(
                android.app.NotificationChannel(CHANNEL, "学习提醒", NotificationManager.IMPORTANCE_DEFAULT)
            )
        }
        val tap = Intent(ctx, PigService::class.java).setAction(PigService.ACTION_SHOW_PROGRESS)
        val pi = PendingIntent.getService(
            ctx, NOTIFY_ID, tap,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val n = Notification.Builder(ctx, CHANNEL)
            .setContentTitle("🐷 小猪的一周学习报告")
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setSmallIcon(android.R.drawable.ic_menu_compass)
            .setContentIntent(pi)
            .setAutoCancel(true)
            .build()
        try {
            nm.notify(NOTIFY_ID, n)
            Log.i(TAG, "weekly report posted")
        } catch (t: Throwable) {
            Log.w(TAG, "notify failed: ${t.message}")
        }
    }
}