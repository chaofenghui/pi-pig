package com.pipig.app

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.spec.GCMParameterSpec

/**
 * Encrypted preferences for secrets (the cloud API key).
 *
 * Plain SharedPreferences stored the key in cleartext XML — readable on
 * rooted devices and in backups. This wraps values with AES-GCM using a
 * hardware-backed Android Keystore key (never leaves the secure element).
 *
 * Migration: on first read, a legacy plaintext "api_key" is moved into the
 * encrypted store and wiped from the plain prefs.
 */
object SecurePrefs {
    private const val TAG = "PiPigSecure"
    private const val KEY_ALIAS = "pipig_prefs_key"
    private const val ENC_PREFIX = "enc:"
    private const val PREFS = "pipig_secure"

    private fun prefs(ctx: Context): SharedPreferences =
        ctx.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private fun cipher(): Cipher {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (!ks.containsAlias(KEY_ALIAS)) {
            val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            gen.init(
                KeyGenParameterSpec.Builder(
                    KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
                )
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build()
            )
            gen.generateKey()
        }
        return Cipher.getInstance("AES/GCM/NoPadding")
    }

    fun put(ctx: Context, key: String, value: String) {
        try {
            val c = cipher()
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            c.init(Cipher.ENCRYPT_MODE, ks.getKey(KEY_ALIAS, null))
            val iv = c.iv
            val ct = c.doFinal(value.toByteArray(Charsets.UTF_8))
            val blob = ByteArray(iv.size + ct.size)
            iv.copyInto(blob); ct.copyInto(blob, iv.size)
            prefs(ctx).edit().putString(key, ENC_PREFIX + Base64.encodeToString(blob, Base64.NO_WRAP)).apply()
        } catch (t: Throwable) {
            Log.e(TAG, "encrypt failed", t)
        }
    }

    fun get(ctx: Context, key: String): String {
        val stored = prefs(ctx).getString(key, null) ?: return ""
        if (!stored.startsWith(ENC_PREFIX)) return stored
        return try {
            val blob = Base64.decode(stored.removePrefix(ENC_PREFIX), Base64.NO_WRAP)
            val c = cipher()
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            c.init(Cipher.DECRYPT_MODE, ks.getKey(KEY_ALIAS, null), GCMParameterSpec(128, blob, 0, 12))
            String(c.doFinal(blob, 12, blob.size - 12), Charsets.UTF_8)
        } catch (t: Throwable) {
            Log.e(TAG, "decrypt failed", t)
            ""
        }
    }

    /** One-time migration of the legacy plaintext api_key. */
    fun migrateLegacyApiKey(ctx: Context) {
        val plain = ctx.applicationContext.getSharedPreferences("pipig", Context.MODE_PRIVATE)
        val legacy = plain.getString("api_key", "") ?: ""
        if (legacy.isNotEmpty() && get(ctx, "api_key").isEmpty()) {
            put(ctx, "api_key", legacy)
            plain.edit().remove("api_key").apply()
            Log.i(TAG, "api_key migrated to encrypted storage")
        }
    }

    /** Read the API key (encrypted store first, legacy fallback). */
    fun apiKey(ctx: Context): String {
        migrateLegacyApiKey(ctx)
        return get(ctx, "api_key")
    }
}