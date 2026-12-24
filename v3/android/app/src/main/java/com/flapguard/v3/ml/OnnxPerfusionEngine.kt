package com.flapguard.v3.ml

import ai.onnxruntime.OnnxTensor
import ai.onnxruntime.OrtEnvironment
import ai.onnxruntime.OrtSession
import java.io.File
import java.nio.FloatBuffer
import java.security.MessageDigest

data class OnDeviceInferenceResult(
    val probs: List<Double>,
    val oodDistance: Double,
    val modelTag: String,
)

/**
 * Executes the exported 6-stream `FlapPerfusionMultimodalNet` ONNX model directly on-device
 * via ONNX Runtime Android 1.31.1 after verifying the `.onnx` file's SHA-256 digest.
 */
class OnnxPerfusionEngine private constructor(
    private val env: OrtEnvironment,
    private val session: OrtSession,
    val imageSize: Int,
    val modelSha256: String,
) : AutoCloseable {

    val modelTag: String = "ort-android-fp32:${modelSha256.take(12)}"

    fun infer(
        flapImageChw: FloatArray? = null,
        controlImageChw: FloatArray? = null,
        vitals: FloatArray,
        rppgFeatures: FloatArray = FloatArray(4),
        audioFeatures: FloatArray = FloatArray(8),
    ): OnDeviceInferenceResult {
        val imgLen = 3 * imageSize * imageSize
        val flapArr = flapImageChw ?: FloatArray(imgLen)
        val ctrlArr = controlImageChw ?: FloatArray(imgLen)
        val hasCtrl = floatArrayOf(if (controlImageChw != null) 1.0f else 0.0f)

        val tFlap = OnnxTensor.createTensor(env, FloatBuffer.wrap(flapArr), longArrayOf(1, 3, imageSize.toLong(), imageSize.toLong()))
        val tCtrl = OnnxTensor.createTensor(env, FloatBuffer.wrap(ctrlArr), longArrayOf(1, 3, imageSize.toLong(), imageSize.toLong()))
        val tHasCtrl = OnnxTensor.createTensor(env, FloatBuffer.wrap(hasCtrl), longArrayOf(1, 1))
        val tVitals = OnnxTensor.createTensor(env, FloatBuffer.wrap(vitals), longArrayOf(1, 8))
        val tRppg = OnnxTensor.createTensor(env, FloatBuffer.wrap(rppgFeatures), longArrayOf(1, 4))
        val tAudio = OnnxTensor.createTensor(env, FloatBuffer.wrap(audioFeatures), longArrayOf(1, 8))

        val inputs = mapOf(
            "flap_image" to tFlap,
            "control_image" to tCtrl,
            "has_control_image" to tHasCtrl,
            "vitals" to tVitals,
            "rppg_features" to tRppg,
            "audio_features" to tAudio,
        )

        return try {
            session.run(inputs).use { results ->
                @Suppress("UNCHECKED_CAST")
                val probsBatch = results.get("etiology_probs").get().value as Array<FloatArray>
                @Suppress("UNCHECKED_CAST")
                val oodBatch = results.get("ood_distance").get().value as Array<FloatArray>
                val p = probsBatch[0]
                OnDeviceInferenceResult(
                    probs = listOf(p[0].toDouble(), p[1].toDouble(), p[2].toDouble()),
                    oodDistance = oodBatch[0][0].toDouble(),
                    modelTag = modelTag,
                )
            }
        } finally {
            for (tensor in inputs.values) {
                try {
                    tensor.close()
                } catch (_: Exception) {
                    // Best-effort native tensor cleanup
                }
            }
        }
    }

    override fun close() {
        try {
            session.close()
        } catch (_: Exception) {
            // Best-effort session cleanup
        }
    }

    companion object {
        fun sha256Hex(file: File): String {
            val md = MessageDigest.getInstance("SHA-256")
            file.inputStream().use { ins ->
                val buf = ByteArray(16_384)
                while (true) {
                    val n = ins.read(buf)
                    if (n <= 0) break
                    md.update(buf, 0, n)
                }
            }
            return md.digest().joinToString("") { "%02x".format(it) }
        }

        fun loadVerified(
            modelFile: File,
            expectedSha256: String?,
            imageSize: Int = 128,
        ): Result<OnnxPerfusionEngine> {
            if (!modelFile.exists()) {
                return Result.failure(IllegalArgumentException("ONNX file missing: ${modelFile.absolutePath}"))
            }
            val actualSha = sha256Hex(modelFile)
            if (!expectedSha256.isNullOrBlank() && !actualSha.equals(expectedSha256.trim(), ignoreCase = true)) {
                return Result.failure(
                    SecurityException("ONNX SHA-256 mismatch: expected=$expectedSha256 actual=$actualSha"),
                )
            }
            val env = OrtEnvironment.getEnvironment()
            val opts = OrtSession.SessionOptions().apply {
                setIntraOpNumThreads(2)
            }
            val session = env.createSession(modelFile.absolutePath, opts)
            return Result.success(OnnxPerfusionEngine(env, session, imageSize, actualSha))
        }
    }
}
