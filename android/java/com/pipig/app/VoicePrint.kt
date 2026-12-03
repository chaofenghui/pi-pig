package com.pipig.app

import android.content.Context
import android.util.Log
import com.k2fsa.sherpa.onnx.SpeakerEmbeddingExtractor
import com.k2fsa.sherpa.onnx.SpeakerEmbeddingExtractorConfig
import com.k2fsa.sherpa.onnx.SpeakerEmbeddingManager
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Voiceprint identification for multi-child households.
 *
 * CAM++ Chinese speaker model (28MB, CPU via sherpa-onnx) extracts a
 * 192-dim embedding per utterance; cosine search against enrolled children
 * picks the speaker. Embeddings persist per profile so recognition survives
 * restarts. The model is bundled in assets (no download).
 *
 * Flow: MicRecorder produces a 16k mono WAV → extract embedding →
 * manager.search(threshold) → switchProfile(name). Registration averages a
 * few enrollment clips per child for robustness.
 *
 * Privacy: voiceprints are biometric data — enrollment requires guardian
 * consent (ChildSafety) and everything stays on-device.
 */
object VoicePrint {
    private const val TAG = "PiPigVoicePrint"
    private const val MODEL_ASSET = "campplus_zh.onnx"
    /** Cosine threshold for a confident match. CAM++ zh-cn typical ~0.5-0.6;
     *  conservative to avoid mis-attributing a sibling's mistakes. */
    private const val MATCH_THRESHOLD = 0.55f
    /** Minimum voiced samples (~0.8s at 16k) for a usable embedding. */
    private const val MIN_SAMPLES = 12800

    private var extractor: SpeakerEmbeddingExtractor? = null
    private var manager: SpeakerEmbeddingManager? = null
    @Volatile var ready: Boolean = false; private set

    /** Load model + rebuild the manager from persisted embeddings. */
    @Synchronized
    fun init(ctx: Context) {
        if (ready) return
        try {
            val ex = SpeakerEmbeddingExtractor(
                assetManager = ctx.assets,
                config = SpeakerEmbeddingExtractorConfig(
                    model = MODEL_ASSET, numThreads = 2, debug = false, provider = "cpu"
                )
            )
            val mgr = SpeakerEmbeddingManager(ex.dim())
            // re-enroll persisted embeddings
            val dir = embDir(ctx)
            dir.listFiles()?.forEach { f ->
                if (f.extension == "emb") {
                    val emb = readEmb(f)
                    if (emb != null) mgr.add(f.nameWithoutExtension, emb)
                }
            }
            extractor = ex
            manager = mgr
            ready = true
            Log.i(TAG, "voiceprint ready: dim=${ex.dim()}, enrolled=${mgr.numSpeakers()}")
        } catch (t: Throwable) {
            Log.e(TAG, "voiceprint init failed", t)
        }
    }

    private fun embDir(ctx: Context): File =
        File(ctx.filesDir, "voiceprints").apply { mkdirs() }

    /** Extract an embedding from a 16k mono WAV file. Null if too short/bad. */
    fun embed(wav: File): FloatArray? {
        val ex = extractor ?: return null
        val samples = readWavSamples(wav) ?: return null
        if (samples.size < MIN_SAMPLES) return null
        return try {
            val stream = ex.createStream()
            stream.acceptWaveform(samples, 16000)
            stream.inputFinished()
            val emb = if (ex.isReady(stream)) ex.compute(stream) else null
            stream.release()
            emb
        } catch (t: Throwable) {
            Log.w(TAG, "embed failed: ${t.message}")
            null
        }
    }

    /** Enroll a child: average this clip with any existing embedding. */
    fun enroll(ctx: Context, name: String, wav: File): Boolean {
        val emb = embed(wav) ?: return false
        val mgr = manager ?: return false
        val f = File(embDir(ctx), "$name.emb")
        val prev = readEmb(f)
        val merged = if (prev != null && prev.size == emb.size) average(prev, emb) else emb
        mgr.remove(name)
        val ok = mgr.add(name, merged)
        if (ok) writeEmb(f, merged)
        Log.i(TAG, "enroll $name: $ok")
        return ok
    }

    /** Identify the speaker; returns the profile name or "" if no confident match. */
    fun identify(wav: File): String {
        val emb = embed(wav) ?: return ""
        val mgr = manager ?: return ""
        if (mgr.numSpeakers() == 0) return ""
        return try {
            mgr.search(emb, MATCH_THRESHOLD) ?: ""
        } catch (t: Throwable) {
            ""
        }
    }

    fun remove(ctx: Context, name: String) {
        manager?.remove(name)
        File(embDir(ctx), "$name.emb").delete()
    }

    fun enrolledCount(): Int = manager?.numSpeakers() ?: 0

    // ── helpers ──

    private fun average(a: FloatArray, b: FloatArray): FloatArray {
        val out = FloatArray(a.size)
        for (i in a.indices) out[i] = (a[i] + b[i]) / 2f
        // re-normalize to unit length (cosine search expects normalized)
        var norm = 0f
        for (v in out) norm += v * v
        norm = kotlin.math.sqrt(norm)
        if (norm > 0) for (i in out.indices) out[i] /= norm
        return out
    }

    private fun writeEmb(f: File, emb: FloatArray) {
        val bb = ByteBuffer.allocate(emb.size * 4).order(ByteOrder.LITTLE_ENDIAN)
        for (v in emb) bb.putFloat(v)
        f.writeBytes(bb.array())
    }

    private fun readEmb(f: File): FloatArray? {
        val bytes = runCatching { f.readBytes() }.getOrNull() ?: return null
        if (bytes.size % 4 != 0) return null
        val bb = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        return FloatArray(bytes.size / 4) { bb.getFloat() }
    }

    /** Read a 16k mono 16-bit WAV into normalized float samples [-1,1]. */
    private fun readWavSamples(wav: File): FloatArray? {
        return try {
            val bytes = wav.readBytes()
            if (bytes.size < 44) return null
            // find the data chunk (skip any extra headers)
            var off = 12
            var dataOff = -1; var dataLen = 0
            while (off + 8 <= bytes.size) {
                val id = String(bytes, off, 4, Charsets.US_ASCII)
                val len = ByteBuffer.wrap(bytes, off + 4, 4).order(ByteOrder.LITTLE_ENDIAN).int
                if (id == "data") { dataOff = off + 8; dataLen = len; break }
                off += 8 + len
            }
            if (dataOff < 0) return null
            val n = minOf(dataLen, bytes.size - dataOff) / 2
            val bb = ByteBuffer.wrap(bytes, dataOff, n * 2).order(ByteOrder.LITTLE_ENDIAN)
            FloatArray(n) { bb.getShort() / 32768f }
        } catch (t: Throwable) {
            null
        }
    }
}