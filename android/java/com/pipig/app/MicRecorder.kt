package com.pipig.app

import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Log
import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile

/**
 * Records 16 kHz mono PCM from the mic and writes a WAV file.
 * Used instead of the system SpeechRecognizer (MagicVoice never returns
 * results to third-party apps). Simple energy VAD stops after trailing silence.
 */
class MicRecorder(private val outFile: File) {
    private val sampleRate = 16000
    private var record: AudioRecord? = null
    @Volatile private var running = false
    private var thread: Thread? = null

    /** RMS energy of the last buffer, for UI feedback. */
    @Volatile var lastRms: Float = 0f; private set

    fun start(onDone: (File?) -> Unit) {
        val minBuf = AudioRecord.getMinBufferSize(
            sampleRate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT
        )
        if (minBuf <= 0) { onDone(null); return }
        val bufSize = maxOf(minBuf, sampleRate * 2) // 1s buffer
        val r = try {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                sampleRate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, bufSize
            )
        } catch (e: SecurityException) {
            Log.e("PiPigMic", "no mic permission", e); onDone(null); return
        }
        if (r.state != AudioRecord.STATE_INITIALIZED) { r.release(); onDone(null); return }
        record = r
        running = true
        r.startRecording()
        thread = Thread {
            val buf = ShortArray(sampleRate / 10) // 100ms frames
            val pcm = ArrayList<Short>(sampleRate * 10)
            // rolling 500ms pre-roll so the first syllable isn't clipped, but
            // leading silence is NOT fed to the audio encoder (it wrecks ASR)
            val preRoll = ArrayDeque<ShortArray>()
            var speechFrames = 0
            var silenceFrames = 0
            var started = false
            var noiseFloor = 300f
            val maxFrames = 150 // 15s hard cap
            var frames = 0
            // The tap that starts listening lands in the first ~100ms of audio
            // as a broadband click. If VAD treats it as speech, the "utterance"
            // is just the click and ASR outputs garbage. Skip the first 2 frames
            // for VAD purposes (still keep them in pre-roll for context).
            val ignoreVadFrames = 2
            while (running && frames < maxFrames) {
                val n = r.read(buf, 0, buf.size)
                if (n <= 0) break
                frames++
                var sum = 0.0
                for (i in 0 until n) { val v = buf[i].toDouble(); sum += v * v }
                val rms = Math.sqrt(sum / n).toFloat()
                lastRms = rms
                val frame = buf.copyOf(n)
                if (!started) {
                    // adapt noise floor from quiet frames; speech = 3x floor
                    if (rms < noiseFloor * 2) noiseFloor = noiseFloor * 0.9f + rms * 0.1f
                    preRoll.addLast(frame)
                    if (preRoll.size > 5) preRoll.removeFirst()
                } else {
                    for (v in frame) pcm.add(v)
                }
                val threshold = maxOf(400f, noiseFloor * 3f)
                val voiced = frames > ignoreVadFrames && rms > threshold
                if (voiced) {
                    if (!started) {
                        started = true
                        for (pf in preRoll) for (v in pf) pcm.add(v)
                        preRoll.clear()
                    }
                    speechFrames++; silenceFrames = 0
                } else if (started) silenceFrames++
                // stop after 0.8s trailing silence once we've heard speech —
                // 0.5s cut natural pauses between Chinese phrases mid-sentence
                if (started && silenceFrames >= 8) break
                // stop after 8s if never any speech
                if (!started && frames >= 80) break
            }
            running = false
            try { r.stop() } catch (_: Exception) {}
            r.release()
            record = null
            // need >= 0.4s of voiced audio; a tap click is ~1 frame
            if (speechFrames < 4) { onDone(null) } else {
                normalize(pcm)
                writeWav(pcm)
                onDone(outFile)
            }
        }.apply { start() }
    }

    /** Peak-normalize to ~73% full scale (cap gain 8x) so quiet speech is loud
     *  enough for the audio encoder without amplifying pure noise.
     *  Also strip leading/trailing near-silence: the encoder wastes capacity
     *  on dead air and short clips with long tails transcribe poorly. */
    private fun normalize(pcm: ArrayList<Short>) {
        // trim edges below 2% of peak (keep 100ms padding)
        var peak = 0
        for (v in pcm) { val a = kotlin.math.abs(v.toInt()); if (a > peak) peak = a }
        if (peak < 100) return
        val edge = (peak * 0.02f).toInt()
        val pad = sampleRate / 10
        var first = 0
        while (first < pcm.size && kotlin.math.abs(pcm[first].toInt()) < edge) first++
        var last = pcm.size - 1
        while (last > first && kotlin.math.abs(pcm[last].toInt()) < edge) last--
        first = (first - pad).coerceAtLeast(0)
        last = (last + pad).coerceAtMost(pcm.size - 1)
        if (first > 0 || last < pcm.size - 1) {
            val trimmed = ArrayList<Short>(last - first + 1)
            for (i in first..last) trimmed.add(pcm[i])
            pcm.clear(); pcm.addAll(trimmed)
        }
        val gain = minOf(24000f / peak, 8f)
        if (gain <= 1.05f) return
        for (i in pcm.indices) {
            pcm[i] = (pcm[i] * gain).toInt().coerceIn(-32768, 32767).toShort()
        }
    }

    fun stop() { running = false }

    private fun writeWav(pcm: ArrayList<Short>) {
        val dataSize = pcm.size * 2
        FileOutputStream(outFile).use { fos ->
            // WAV header
            val header = ByteArray(44)
            fun put32(off: Int, v: Int) { header[off] = (v and 0xff).toByte(); header[off+1] = ((v shr 8) and 0xff).toByte(); header[off+2] = ((v shr 16) and 0xff).toByte(); header[off+3] = ((v shr 24) and 0xff).toByte() }
            fun put16(off: Int, v: Int) { header[off] = (v and 0xff).toByte(); header[off+1] = ((v shr 8) and 0xff).toByte() }
            "RIFF".toByteArray().copyInto(header, 0)
            put32(4, 36 + dataSize)
            "WAVE".toByteArray().copyInto(header, 8)
            "fmt ".toByteArray().copyInto(header, 12)
            put32(16, 16); put16(20, 1); put16(22, 1)
            put32(24, sampleRate); put32(28, sampleRate * 2)
            put16(32, 2); put16(34, 16)
            "data".toByteArray().copyInto(header, 36)
            put32(40, dataSize)
            fos.write(header)
            val bb = java.nio.ByteBuffer.allocate(dataSize).order(java.nio.ByteOrder.LITTLE_ENDIAN)
            for (s in pcm) bb.putShort(s)
            fos.write(bb.array())
        }
    }
}