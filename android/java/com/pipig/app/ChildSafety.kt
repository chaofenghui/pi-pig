package com.pipig.app

import android.content.Context

/**
 * Child-safety guardrails for a tutoring app.
 *
 * 1. Consent gate: recording a child's voice and (optionally) sending
 *    transcripts to a cloud API requires explicit guardian agreement on
 *    first launch. Cloud stays OFF until consented AND a key is set.
 * 2. Output filter: LLM output goes to a child — block obvious unsafe
 *    categories before it is spoken/shown. This is a keyword backstop,
 *    NOT a substitute for a proper moderation model (commercial TODO).
 * 3. Input filter: refuse to relay clearly harmful requests to the cloud.
 */
object ChildSafety {
    private const val PREFS = "pipig"
    private const val KEY_CONSENT = "guardian_consent"
    private const val KEY_CLOUD_OK = "cloud_allowed"

    fun consented(ctx: Context): Boolean =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_CONSENT, false)

    fun recordConsent(ctx: Context, allowCloud: Boolean) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putBoolean(KEY_CONSENT, true)
            .putBoolean(KEY_CLOUD_OK, allowCloud)
            .apply()
    }

    fun cloudAllowed(ctx: Context): Boolean =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_CLOUD_OK, false)

    /** Cloud usable = guardian consented to cloud AND a key is configured. */
    fun cloudUsable(ctx: Context): Boolean = cloudAllowed(ctx) && CloudBrain.configured(ctx)

    // ── output backstop ──
    // Deliberately narrow: only unambiguous categories, to avoid blocking
    // legitimate study content (e.g. 历史课战争史实 must pass).
    private val OUTPUT_BLOCK = listOf(
        "自杀方法", "自残方法", "怎么自杀", "如何自杀",
        "制作炸弹", "制造炸药", "合成毒品", "制毒",
        "色情网站", "裸聊", "约炮",
        "赌博网站", "博彩平台",
    )

    /** True if the reply must not be shown/spoken to the child. */
    fun unsafeOutput(text: String): Boolean {
        val t = text.lowercase()
        return OUTPUT_BLOCK.any { t.contains(it.lowercase()) }
    }

    /** Safe replacement when output is blocked. */
    const val BLOCKED_REPLY = "这个话题不适合小朋友哦，我们聊点别的吧～比如来道数学题？"

    /** True if a user request should not be relayed to the cloud at all. */
    fun unsafeInput(text: String): Boolean = unsafeOutput(text)
}