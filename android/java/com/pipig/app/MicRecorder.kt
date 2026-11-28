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
            var speechFrames = 0
            var silenceFrames = 0
            var started = false
            val maxFrames = 150 // 15s hard cap
            var frames = 0
            while (running && frames < maxFrames) {
                val n = r.read(buf, 0, buf.size)
                if (n <= 0) break
                frames++
                var sum = 0.0
                for (i in 0 until n) { val v = buf[i].toDouble(); sum += v * v }
                val rms = Math.sqrt(sum / n).toFloat()
                lastRms = rms
                for (i in 0 until n) pcm.add(buf[i])
                val voiced = rms > 500 // energy threshold
                if (voiced) { speechFrames++; silenceFrames = 0; started = true }
                else if (started) silenceFrames++
                // stop after 1.2s trailing silence once we've heard speech
                if (started && silenceFrames >= 12) break
                // stop after 8s if never any speech
                if (!started && frames >= 80) break
            }
            running = false
            try { r.stop() } catch (_: Exception) {}
            r.release()
            record = null
            if (speechFrames < 3) { onDone(null) } else { writeWav(pcm); onDone(outFile) }
        }.apply { start() }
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