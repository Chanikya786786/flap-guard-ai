package com.flapguard.v3.storage

import java.security.SecureRandom

/**
 * Monotonic RFC 9562 UUIDv7 generator for offline bedside Idempotency-Key deduplication.
 */
object UuidV7 {
    private val rng = SecureRandom()
    private var lastMs = -1L
    private var seqCounter = 0

    @Synchronized
    fun generate(nowEpochMs: Long = System.currentTimeMillis()): String {
        val ms = if (nowEpochMs >= lastMs) nowEpochMs else lastMs
        if (ms == lastMs) {
            seqCounter = (seqCounter + 1) and 0x0FFF
        } else {
            lastMs = ms
            seqCounter = rng.nextInt(0x0FFF)
        }
        val randB = ByteArray(8)
        rng.nextBytes(randB)

        val msb = ((ms and 0xFFFFFFFFFFFFL) shl 16) or
            0x7000L or
            (seqCounter.toLong() and 0x0FFFL)

        var lsb = 0L
        for (i in 0 until 8) {
            lsb = (lsb shl 8) or (randB[i].toLong() and 0xFFL)
        }
        // RFC 9562 variant 10xx
        lsb = (lsb and 0x3FFFFFFFFFFFFFFFL) or Long.MIN_VALUE

        return String.format(
            "%08x-%04x-%04x-%04x-%012x",
            (msb ushr 32) and 0xFFFFFFFFL,
            (msb ushr 16) and 0xFFFFL,
            msb and 0xFFFFL,
            (lsb ushr 48) and 0xFFFFL,
            lsb and 0xFFFFFFFFFFFFL,
        )
    }
}

data class QueuedAssessment(
    val idempotencyKey: String,
    val queuedAtEpochMs: Long,
    val patientId: String,
    val actorId: String,
    val hoursPostOp: Double,
    val flapTempC: Double?,
    val controlTempC: Double?,
    val tissueSpo2Pct: Double?,
    val dopplerFlowCms: Double?,
    val rppgFeatures: List<Float>? = null,
    val audioFeatures: List<Float>? = null,
    val flapImageB64: String? = null,
    val controlImageB64: String? = null,
)

/**
 * Zero-reflection, R8-safe JSON codec shared between the Tink-encrypted DataStore outbox
 * and the OkHttp server sync client (works identically on Android and JVM unit tests).
 */
object ClinicalJson {
    fun escape(value: String): String {
        val sb = StringBuilder(value.length + 8)
        sb.append('"')
        for (ch in value) {
            when (ch) {
                '\\' -> sb.append("\\\\")
                '"' -> sb.append("\\\"")
                '\n' -> sb.append("\\n")
                '\r' -> sb.append("\\r")
                '\t' -> sb.append("\\t")
                else -> if (ch.code < 0x20) {
                    sb.append(String.format("\\u%04x", ch.code))
                } else {
                    sb.append(ch)
                }
            }
        }
        sb.append('"')
        return sb.toString()
    }

    fun encodeServerPayload(item: QueuedAssessment): String {
        val parts = mutableListOf(
            "\"patient_id\":${escape(item.patientId)}",
            "\"actor_id\":${escape(item.actorId)}",
            "\"hours_post_op\":${item.hoursPostOp}",
            "\"flap_temp_c\":${item.flapTempC?.toString() ?: "null"}",
            "\"control_temp_c\":${item.controlTempC?.toString() ?: "null"}",
            "\"tissue_spo2_pct\":${item.tissueSpo2Pct?.toString() ?: "null"}",
            "\"doppler_flow_cms\":${item.dopplerFlowCms?.toString() ?: "null"}",
            "\"has_raw_photo\":${item.flapImageB64 != null}",
            "\"has_video_rppg\":${item.rppgFeatures != null}",
            "\"has_doppler_audio\":${item.audioFeatures != null}",
        )
        item.rppgFeatures?.let { arr ->
            parts.add("\"rppg_features\":[${arr.joinToString(",")}]")
        }
        item.audioFeatures?.let { arr ->
            parts.add("\"audio_features\":[${arr.joinToString(",")}]")
        }
        item.flapImageB64?.let { b64 ->
            parts.add("\"flap_image_b64\":${escape(b64)}")
        }
        item.controlImageB64?.let { b64 ->
            parts.add("\"control_image_b64\":${escape(b64)}")
        }
        return "{${parts.joinToString(",")}}"
    }

    fun encodeOutboxList(items: List<QueuedAssessment>): String {
        val sb = StringBuilder()
        sb.append("v1\n")
        for (it in items) {
            val fields = listOf(
                encodeField(it.idempotencyKey),
                it.queuedAtEpochMs.toString(),
                encodeField(it.patientId),
                encodeField(it.actorId),
                it.hoursPostOp.toString(),
                it.flapTempC?.toString() ?: "",
                it.controlTempC?.toString() ?: "",
                it.tissueSpo2Pct?.toString() ?: "",
                it.dopplerFlowCms?.toString() ?: "",
                it.rppgFeatures?.joinToString(",") ?: "",
                it.audioFeatures?.joinToString(",") ?: "",
                it.flapImageB64 ?: "",
                it.controlImageB64 ?: "",
            )
            sb.append(fields.joinToString("\t")).append('\n')
        }
        return sb.toString()
    }

    fun decodeOutboxList(raw: String): List<QueuedAssessment> {
        if (raw.isBlank()) return emptyList()
        val lines = raw.split('\n').filter { it.isNotEmpty() }
        if (lines.isEmpty() || lines.first() != "v1") {
            throw IllegalArgumentException("Unsupported outbox encoding version")
        }
        val out = ArrayList<QueuedAssessment>(lines.size - 1)
        for (i in 1 until lines.size) {
            val cols = lines[i].split('\t')
            if (cols.size < 13) throw IllegalArgumentException("Corrupted outbox row $i")
            out.add(
                QueuedAssessment(
                    idempotencyKey = decodeField(cols[0]),
                    queuedAtEpochMs = cols[1].toLong(),
                    patientId = decodeField(cols[2]),
                    actorId = decodeField(cols[3]),
                    hoursPostOp = cols[4].toDouble(),
                    flapTempC = cols[5].ifEmpty { null }?.toDouble(),
                    controlTempC = cols[6].ifEmpty { null }?.toDouble(),
                    tissueSpo2Pct = cols[7].ifEmpty { null }?.toDouble(),
                    dopplerFlowCms = cols[8].ifEmpty { null }?.toDouble(),
                    rppgFeatures = cols[9].ifEmpty { null }?.split(',')?.map { it.toFloat() },
                    audioFeatures = cols[10].ifEmpty { null }?.split(',')?.map { it.toFloat() },
                    flapImageB64 = cols[11].ifEmpty { null },
                    controlImageB64 = cols[12].ifEmpty { null },
                ),
            )
        }
        return out
    }

    fun extractJsonString(json: String, key: String): String? {
        val m = Regex("\"$key\"\\s*:\\s*\"([^\"]*)\"").find(json)
        return m?.groupValues?.getOrNull(1)
    }

    fun extractJsonLong(json: String, key: String): Long? {
        val m = Regex("\"$key\"\\s*:\\s*(-?\\d+)").find(json)
        return m?.groupValues?.getOrNull(1)?.toLongOrNull()
    }

    fun extractJsonInt(json: String, key: String): Int? = extractJsonLong(json, key)?.toInt()

    private fun encodeField(s: String): String =
        s.replace("%", "%25").replace("\t", "%09").replace("\n", "%0A").replace("\r", "%0D")

    private fun decodeField(s: String): String =
        s.replace("%0D", "\r").replace("%0A", "\n").replace("%09", "\t").replace("%25", "%")
}
