package com.k2fsa.sherpa.onnx

import android.content.res.AssetManager

/**
 * Minimal sherpa-onnx speaker-embedding JNI bridge, matching the official
 * kotlin-api signatures (v1.12.x). The native libs (libsherpa-onnx-jni.so +
 * libonnxruntime.so) are extracted from the official speaker-identification
 * APK and bundled in lib/arm64-v8a/. CPU provider — speaker matching for a
 * handful of children needs no NPU.
 */

data class SpeakerEmbeddingExtractorConfig(
    val model: String = "",
    var numThreads: Int = 1,
    var debug: Boolean = false,
    var provider: String = "cpu",
)

class OnlineStream(var ptr: Long = 0) {
    fun acceptWaveform(samples: FloatArray, sampleRate: Int) = acceptWaveform(ptr, samples, sampleRate)
    fun inputFinished() = inputFinished(ptr)
    fun release() { if (ptr != 0L) { delete(ptr); ptr = 0 } }

    private external fun acceptWaveform(ptr: Long, samples: FloatArray, sampleRate: Int)
    private external fun inputFinished(ptr: Long)
    private external fun delete(ptr: Long)

    companion object { init { System.loadLibrary("sherpa-onnx-jni") } }
}

class SpeakerEmbeddingExtractor(
    assetManager: AssetManager? = null,
    config: SpeakerEmbeddingExtractorConfig,
) {
    private var ptr: Long = if (assetManager != null) newFromAsset(assetManager, config) else newFromFile(config)

    init { require(ptr != 0L) { "failed to create SpeakerEmbeddingExtractor" } }

    fun createStream(): OnlineStream = OnlineStream(createStream(ptr))
    fun isReady(stream: OnlineStream): Boolean = isReady(ptr, stream.ptr)
    fun compute(stream: OnlineStream): FloatArray = compute(ptr, stream.ptr)
    fun dim(): Int = dim(ptr)
    fun release() { if (ptr != 0L) { delete(ptr); ptr = 0 } }

    private external fun newFromAsset(assetManager: AssetManager, config: SpeakerEmbeddingExtractorConfig): Long
    private external fun newFromFile(config: SpeakerEmbeddingExtractorConfig): Long
    private external fun delete(ptr: Long)
    private external fun createStream(ptr: Long): Long
    private external fun isReady(ptr: Long, streamPtr: Long): Boolean
    private external fun compute(ptr: Long, streamPtr: Long): FloatArray
    private external fun dim(ptr: Long): Int

    companion object { init { System.loadLibrary("sherpa-onnx-jni") } }
}

class SpeakerEmbeddingManager(val dim: Int) {
    private var ptr: Long = create(dim)

    init { require(ptr != 0L) { "failed to create SpeakerEmbeddingManager" } }

    fun add(name: String, embedding: FloatArray): Boolean = add(ptr, name, embedding)
    fun remove(name: String): Boolean = remove(ptr, name)
    /** Returns the best-matching speaker name, or "" if below threshold. */
    fun search(embedding: FloatArray, threshold: Float): String = search(ptr, embedding, threshold)
    fun verify(name: String, embedding: FloatArray, threshold: Float): Boolean = verify(ptr, name, embedding, threshold)
    fun contains(name: String): Boolean = contains(ptr, name)
    fun numSpeakers(): Int = numSpeakers(ptr)
    fun release() { if (ptr != 0L) { delete(ptr); ptr = 0 } }

    private external fun create(dim: Int): Long
    private external fun delete(ptr: Long)
    private external fun add(ptr: Long, name: String, embedding: FloatArray): Boolean
    private external fun remove(ptr: Long, name: String): Boolean
    private external fun search(ptr: Long, embedding: FloatArray, threshold: Float): String
    private external fun verify(ptr: Long, name: String, embedding: FloatArray, threshold: Float): Boolean
    private external fun contains(ptr: Long, name: String): Boolean
    private external fun numSpeakers(ptr: Long): Int

    companion object { init { System.loadLibrary("sherpa-onnx-jni") } }
}