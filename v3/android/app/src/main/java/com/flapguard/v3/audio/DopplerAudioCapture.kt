package com.flapguard.v3.audio

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import com.flapguard.v3.core.MobileDopplerReport
import com.flapguard.v3.safety.FlapGuardBridge
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

object DopplerAudioCapture {
    const val SAMPLE_RATE_HZ = 16_000

    /** Pure-Kotlin PCM16 normalization to `[-1.0, 1.0]` for Rust `flapguard-dsp` Doppler FFT. */
    fun normalizePcm16(samples: ShortArray, length: Int = samples.size): List<Float> {
        val n = length.coerceIn(0, samples.size)
        val out = ArrayList<Float>(n)
        for (i in 0 until n) {
            out.add((samples[i] / 32768.0f).coerceIn(-1.0f, 1.0f))
        }
        return out
    }

    /**
     * Records `durationSeconds` of 16 kHz mono 16-bit PCM acoustic Doppler audio using
     * `AudioSource.UNPROCESSED` (falling back to `MIC`) and runs Rust UniFFI 64-band Log-Mel analysis.
     * Caller must hold `Manifest.permission.RECORD_AUDIO`.
     */
    @SuppressLint("MissingPermission")
    suspend fun recordAndAnalyze(durationSeconds: Int = 2): Result<MobileDopplerReport> =
        withContext(Dispatchers.IO) {
            val targetSamples = SAMPLE_RATE_HZ * durationSeconds.coerceIn(1, 5)
            val minBuf = AudioRecord.getMinBufferSize(
                SAMPLE_RATE_HZ,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
            )
            if (minBuf <= 0) {
                return@withContext Result.failure(IllegalStateException("AudioRecord unavailable on device"))
            }

            val bufBytes = maxOf(minBuf * 2, SAMPLE_RATE_HZ)
            val recorder = createBestRecorder(bufBytes)
                ?: return@withContext Result.failure(IllegalStateException("Failed initializing AudioRecord"))

            val captured = ShortArray(targetSamples)
            var offset = 0
            try {
                recorder.startRecording()
                while (offset < targetSamples) {
                    val read = recorder.read(captured, offset, targetSamples - offset)
                    if (read <= 0) break
                    offset += read
                }
            } finally {
                try {
                    recorder.stop()
                } catch (_: IllegalStateException) {
                    // Already stopped
                }
                recorder.release()
            }

            if (offset < 1024) {
                return@withContext Result.failure(IllegalStateException("Captured insufficient Doppler samples ($offset)"))
            }
            val normalized = normalizePcm16(captured, offset)
            Result.success(FlapGuardBridge.analyzeDoppler(normalized, SAMPLE_RATE_HZ))
        }

    @SuppressLint("MissingPermission")
    private fun createBestRecorder(bufferBytes: Int): AudioRecord? {
        for (source in intArrayOf(MediaRecorder.AudioSource.UNPROCESSED, MediaRecorder.AudioSource.MIC)) {
            val candidate = try {
                AudioRecord(
                    source,
                    SAMPLE_RATE_HZ,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    bufferBytes,
                )
            } catch (_: Exception) {
                null
            }
            if (candidate != null && candidate.state == AudioRecord.STATE_INITIALIZED) {
                return candidate
            }
            candidate?.release()
        }
        return null
    }
}
