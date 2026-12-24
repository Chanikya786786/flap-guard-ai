package com.flapguard.v3.network

import com.flapguard.v3.storage.ClinicalJson
import com.flapguard.v3.storage.QueuedAssessment
import java.io.IOException
import java.net.URI
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

data class SyncOutcome(
    val accepted: Boolean,
    val httpStatus: Int,
    val auditSeq: Long?,
    val openAlerts: Int?,
    val idempotentReplay: Boolean,
    val message: String,
)

/**
 * Authenticated OkHttp 5.5.1 client for syncing the Tink-encrypted Android bedside outbox
 * with `flapguard-server`. Rejects cleartext `http://` for any non-loopback LAN host.
 */
class FlapGuardSyncClient(
    private val httpClient: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(20, TimeUnit.SECONDS)
        .writeTimeout(20, TimeUnit.SECONDS)
        .build(),
) {
    private val jsonMediaType = "application/json; charset=utf-8".toMediaType()

    fun validateEndpointUrl(baseUrl: String): String {
        val clean = baseUrl.trim().trimEnd('/')
        val uri = URI(clean)
        val scheme = uri.scheme?.lowercase() ?: throw IllegalArgumentException("URL missing scheme")
        val host = uri.host?.lowercase() ?: throw IllegalArgumentException("URL missing host")
        if (scheme == "http" && host !in setOf("127.0.0.1", "localhost", "10.0.2.2", "::1")) {
            throw SecurityException("Refusing cleartext HTTP to non-loopback hospital host '$host'; use HTTPS.")
        }
        if (scheme != "https" && scheme != "http") {
            throw IllegalArgumentException("Unsupported URL scheme '$scheme'")
        }
        return clean
    }

    suspend fun submitAssessment(
        baseUrl: String,
        item: QueuedAssessment,
        bearerToken: String? = null,
    ): SyncOutcome = withContext(Dispatchers.IO) {
        val cleanBase = validateEndpointUrl(baseUrl)
        val route = if (item.flapImageB64 != null || item.controlImageB64 != null) {
            "/v3/assessments/evaluate-multimodal"
        } else {
            "/v3/assessments/evaluate"
        }

        val reqBuilder = Request.Builder()
            .url("$cleanBase$route")
            .header("Idempotency-Key", item.idempotencyKey)
            .post(ClinicalJson.encodeServerPayload(item).toRequestBody(jsonMediaType))

        val trimmedToken = bearerToken?.trim()
        if (!trimmedToken.isNullOrEmpty()) {
            reqBuilder.header("Authorization", "Bearer $trimmedToken")
        }

        try {
            httpClient.newCall(reqBuilder.build()).execute().use { res ->
                val body = res.body.string()
                val replay = res.header("X-Idempotent-Replay").equals("true", ignoreCase = true)
                if (res.isSuccessful) {
                    SyncOutcome(
                        accepted = true,
                        httpStatus = res.code,
                        auditSeq = ClinicalJson.extractJsonLong(body, "audit_seq"),
                        openAlerts = ClinicalJson.extractJsonInt(body, "open_alerts_for_patient"),
                        idempotentReplay = replay,
                        message = if (replay) "Replayed idempotent record" else "Synced to Rust server",
                    )
                } else {
                    SyncOutcome(
                        accepted = false,
                        httpStatus = res.code,
                        auditSeq = null,
                        openAlerts = null,
                        idempotentReplay = false,
                        message = "HTTP ${res.code}: ${ClinicalJson.extractJsonString(body, "error") ?: "rejected"}",
                    )
                }
            }
        } catch (e: IOException) {
            SyncOutcome(
                accepted = false,
                httpStatus = 0,
                auditSeq = null,
                openAlerts = null,
                idempotentReplay = false,
                message = "Offline: ${e.message ?: "network error"}",
            )
        }
    }
}
