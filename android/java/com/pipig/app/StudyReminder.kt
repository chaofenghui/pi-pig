package com.pipig.app

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import java.util.Calendar

/**
 * Daily study reminder — the engagement loop's heartbeat.
 *
 * Guardian opts in (settings) and picks an hour; an inexact repeating alarm
 * fires a notification inviting the child to today's quiz/story. Inexact on
 * purpose: exact alarms need SCHEDULE_EXACT_ALARM on API 31+ and a reminder
 * a few minutes late is fine. Re-armed on BOOT_COMPLETED and service start
 * (OEMs kill alarms aggressively; re-arming is cheap and idempotent).
 *
 * The notification deep-links into the pig with a story prompt so one tap
 * starts tonight's session.
 */
object StudyReminder {
    private const val TAG = "PiPigReminder"
    private const val PREFS = "pipig"
    const val KEY_ENABLED = "reminder_on"
    const val KEY_HOUR = "reminder_hour"
    private const val REQ_CODE = 4001
    private const val CHANNEL = "pipig_reminder"
    const val ACTION_FIRE = "com.pipig.app.REMINDER_FIRE"

    fun enabled(ctx: Context): Boolean =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_ENABLED, false)

    fun hour(ctx: Context): Int =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(KEY_HOUR, 19)

    /** (Re)schedule or cancel based on the stored preference. Idempotent. */
    fun sync(ctx: Context) {
        val am = ctx.getSystemService(Context.ALARM_SERVICE) as AlarmManager
        val pi = pendingIntent(ctx)
        am.cancel(pi)
        if (!enabled(ctx) || !ChildSafety.consented(ctx)) return
        val h = hour(ctx)
        val cal = Calendar.getInstance().apply {
            set(Calendar.HOUR_OF_DAY, h)
            set(Calendar.MINUTE, 0)
            set(Calendar.SECOND, 0)
            if (timeInMillis <= System.currentTimeMillis()) add(Calendar.DAY_OF_YEAR, 1)
        }
        am.setInexactRepeating(
            AlarmManager.RTC_WAKEUP, cal.timeInMillis, AlarmManager.INTERVAL_DAY, pi
        )
        Log.i(TAG, "reminder armed for ${h}:00 daily")
    }

    private fun pendingIntent(ctx: Context): PendingIntent {
        val i = Intent(ctx, ReminderReceiver::class.java).setAction(ACTION_FIRE)
        return PendingIntent.getBroadcast(
            ctx, REQ_CODE, i,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    /** Called by the receiver: post the invitation notification. */
    fun fire(ctx: Context) {
        if (!enabled(ctx) || !ChildSafety.consented(ctx)) return
        val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (Build.VERSION.SDK_INT >= 26) {
            nm.createNotificationChannel(
                android.app.NotificationChannel(CHANNEL, "学习提醒", NotificationManager.IMPORTANCE_DEFAULT)
            )
        }
        // one tap → pig service with a story turn queued
        val tap = Intent(ctx, PigService::class.java).setAction(PigService.ACTION_STUDY_NUDGE)
        val tapPi = PendingIntent.getService(
            ctx, REQ_CODE + 1, tap,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val n = Notification.Builder(ctx, CHANNEL)
            .setContentTitle("🐷 小猪在等你学习哦")
            .setContentText("今天的错词小故事准备好啦！点我来听，顺便打卡保连续～")
            .setSmallIcon(android.R.drawable.ic_menu_compass)
            .setContentIntent(tapPi)
            .setAutoCancel(true)
            .build()
        try {
            nm.notify(REQ_CODE, n)
        } catch (t: Throwable) {
            // POST_NOTIFICATIONS denied on 13+ — nothing we can do silently
            Log.w(TAG, "notify failed: ${t.message}")
        }
        // re-arm: some OEMs drop repeating alarms after fire
        sync(ctx)
    }
}

/** Fires the daily reminder; also re-arms after device reboot. */
class ReminderReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        when (intent.action) {
            StudyReminder.ACTION_FIRE -> StudyReminder.fire(ctx)
            Intent.ACTION_BOOT_COMPLETED -> StudyReminder.sync(ctx)
        }
    }
}