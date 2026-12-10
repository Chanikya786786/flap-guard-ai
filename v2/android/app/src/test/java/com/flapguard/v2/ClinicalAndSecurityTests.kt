package com.flapguard.v2

import com.flapguard.v2.security.SessionVault

import com.flapguard.v2.data.remote.dto.PatientDto
import com.flapguard.v2.data.remote.dto.UpdateProfileRequest

import com.flapguard.v2.data.remote.TokenRefreshAuthenticator
import com.flapguard.v2.data.remote.TokenStore
import com.flapguard.v2.data.remote.dto.AssessmentDto
import com.flapguard.v2.data.remote.dto.CreateAssessmentRequest
import com.flapguard.v2.data.remote.dto.VisionAnalyzeRequest
import com.google.gson.Gson
import com.flapguard.v2.domain.ChartMetric
import com.flapguard.v2.domain.ClinicalMath
import com.flapguard.v2.security.AppLockStateMachine
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.*
import org.junit.Test
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

class ClinicalAndSecurityTests {

    private fun makeAssessment(
        id: String,
        recordedAt: String,
        spo2: Double? = 95.0,
        isArtifact: Boolean = false,
        enteredInError: Boolean = false,
    ) = AssessmentDto(
        id = id,
        patientId = "p1",
        recordedById = "u1",
        recordedAt = recordedAt,
        tissueSpo2Pct = spo2,
        isArtifact = isArtifact,
        enteredInError = enteredInError,
        riskScore = if (isArtifact) null else 0.12,
        riskIntervalLow = if (isArtifact) null else 0.04,
        riskIntervalHigh = if (isArtifact) null else 0.28,
    )

    @Test
    fun timeScaledProjection_scalesByRealElapsedTimeAndIsolatesArtifacts() {
        val data = listOf(
            makeAssessment("t0", "2026-12-01T00:00:00Z", spo2 = 96.0),
            makeAssessment("t1", "2026-12-01T00:02:00Z", spo2 = 95.5),
            makeAssessment("art", "2026-12-02T00:00:00Z", spo2 = 12.0, isArtifact = true),
            makeAssessment("t2", "2026-12-03T00:00:00Z", spo2 = 81.0),
        )

        val proj = ClinicalMath.buildTimeScaledProjection(data, ChartMetric.SPO2, 0f, 0f, 1000f, 200f)

        assertEquals(3, proj.points.size)
        assertEquals(1, proj.excluded.size)
        assertTrue("Expected clustered 2m point < 2px, got ${proj.points[1].x}", proj.points[1].x < 2f)
        assertEquals(500f, proj.excluded[0].x, 1f)
        assertEquals(60f, proj.yMin, 0.01f)
    }

    @Test
    fun clinicalGuards_computeLiveDeltaT_detectArtifacts_andFormatNames() {
        assertEquals(2.0, ClinicalMath.computeLiveDeltaT("34.5", "36.5")!!, 0.001)
        assertNotNull(ClinicalMath.previewProbeArtifactWarning(null, null, null, spo2 = 22.0, doppler = 20.0))
        assertNull(ClinicalMath.previewProbeArtifactWarning(36.0, 36.6, 0.6, spo2 = 95.0, doppler = 20.0))
        assertEquals("Mysur Chanikya", ClinicalMath.formatClinicianName("MYSUR CHANIKYA"))
    }

    @Test
    fun appLockStateMachine_locksOnBackgroundAndBlocksDuplicatePrompts() {
        val lock = AppLockStateMachine()
        assertFalse(lock.isLocked.value)

        lock.onProcessBackgrounded(appLockEnabled = true, hasActiveSession = true)
        assertTrue(lock.isLocked.value)

        assertTrue(lock.tryBeginUnlockPrompt())
        assertFalse(lock.tryBeginUnlockPrompt())

        lock.onUnlockCancelledOrFailed()
        assertTrue(lock.isLocked.value)
        assertTrue(lock.tryBeginUnlockPrompt())

        lock.onUnlockSucceeded()
        assertFalse(lock.isLocked.value)
        assertFalse(lock.tryBeginUnlockPrompt())
    }

    @Test
    fun singleFlightAuthenticator_rotatesOnceUnderConcurrent401s() {
        val refreshCalls = AtomicInteger(0)
        val server = MockWebServer()
        val refreshJson = "{" +
            "\"access_token\":\"fresh-jwt-2\"," +
            "\"refresh_token\":\"fresh-rt-2\"," +
            "\"expires_in\":900," +
            "\"user\":{\"id\":\"u1\",\"ward_id\":\"w1\",\"ward_name\":\"ICU\"," +
            "\"is_sandbox\":false,\"full_name\":\"Dr. A\",\"email\":\"a@h.org\",\"role\":\"Surgeon\"}" +
            "}"
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                return when (request.path) {
                    "/api/v2/auth/refresh" -> {
                        refreshCalls.incrementAndGet()
                        Thread.sleep(60)
                        MockResponse().setResponseCode(200).setBody(refreshJson)
                    }
                    "/api/v2/patients" -> {
                        if (request.getHeader("Authorization") == "Bearer fresh-jwt-2") {
                            MockResponse().setResponseCode(200).setBody("[]")
                        } else {
                            MockResponse().setResponseCode(401).setBody("{\"detail\":\"Expired\"}")
                        }
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val memStore = object : TokenStore {
                @Volatile var at: String? = "expired-jwt-1"
                @Volatile var rt: String? = "rt-1"
                override fun getAccessToken() = at
                override fun getRefreshToken() = rt
                override fun saveTokens(accessToken: String, refreshToken: String) {
                    at = accessToken; rt = refreshToken
                }
                override fun clearTokens() { at = null; rt = null }
            }

            val baseUrl = server.url("/").toString().trimEnd('/')
            val client = OkHttpClient.Builder()
                .addInterceptor { chain ->
                    val req = chain.request().newBuilder()
                        .header("Authorization", "Bearer ${memStore.getAccessToken()}")
                        .build()
                    chain.proceed(req)
                }
                .authenticator(TokenRefreshAuthenticator(memStore, { baseUrl }))
                .build()

            val pool = Executors.newFixedThreadPool(4)
            val futures = (1..4).map {
                pool.submit(Callable {
                    val req = Request.Builder().url("$baseUrl/api/v2/patients").build()
                    client.newCall(req).execute().use { it.code }
                })
            }
            val codes = futures.map { it.get() }
            pool.shutdown()

            assertEquals(listOf(200, 200, 200, 200), codes)
            assertEquals("Expected single-flight refresh to execute exactly once", 1, refreshCalls.get())
            assertEquals("fresh-rt-2", memStore.getRefreshToken())
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun visionDtoContract_preservesDefaultRoiAndVisualDeltaKeys() {
        val gson = Gson()
        val vJson = gson.toJson(VisionAnalyzeRequest(flapImageB64 = "data:image/jpeg;base64,abc"))
        assertTrue(vJson.contains("\"flap_image_b64\""))
        assertTrue(vJson.contains("\"w\":0.35"))

        val aJson = gson.toJson(CreateAssessmentRequest(tissueSpo2Pct = 82.0, dopplerFlowCms = 10.0, visualDeltaA = 6.2, visualDeltaL = -4.1))
        assertTrue(aJson.contains("\"visual_delta_a\":6.2"))
        assertTrue(aJson.contains("\"visual_delta_l\":-4.1"))
    }

    @Test
    fun isoOffsetParsing_andClinicalFormValidators_enforced() {
        val msOffset = ClinicalMath.parseIsoMillis("2026-12-09T09:15:00+00:00")
        val msZulu = ClinicalMath.parseIsoMillis("2026-12-09T09:15:00Z")
        assertNotNull("Must parse +00:00 ISO timestamps from FastAPI", msOffset)
        assertEquals(msZulu, msOffset)

        val badNum = ClinicalMath.validateAssessmentInputs("36..5", "36.5", "95", "20", false)
        assertFalse(badNum.valid)
        val tooFew = ClinicalMath.validateAssessmentInputs("", "", "95", "", false)
        assertFalse(tooFew.valid)
        val withVisionOnly = ClinicalMath.validateAssessmentInputs("", "", "95", "", true)
        assertFalse(withVisionOnly.valid)
        val twoNumWithVision = ClinicalMath.validateAssessmentInputs("", "", "95", "18", true)
        assertTrue(twoNumWithVision.valid)
        val okPair = ClinicalMath.validateAssessmentInputs("35.8", "36.5", "94", "", false)
        assertTrue(okPair.valid)

        assertNotNull(ClinicalMath.validateEnrollInputs("M1", "Patient A", "999", "0", "ALT", "Cheek"))
        assertNull(ClinicalMath.validateEnrollInputs("M1", "Patient A", "52", "4.5", "ALT", "Cheek"))

        val reqJson = Gson().toJson(CreateAssessmentRequest(tissueSpo2Pct = 94.0, dopplerFlowCms = 18.0, recordedAt = "2026-12-09T09:15:00Z"))
        assertTrue(reqJson.contains("\"recorded_at\":\"2026-12-09T09:15:00Z\""))
    }

    @Test
    fun milestone10_initialsStatusAndParityDtos_verified() {
        assertEquals("MC", ClinicalMath.getInitials("Mysur Chanikya"))
        assertEquals("MN", ClinicalMath.getInitials("Dr. Meera Nair"))

        val awaiting = PatientDto(
            id = "p1", wardId = "w1", mrn = "SBX-1", fullName = "Case A",
            age = 50, flapType = "ALT", reconstructionSite = "Jaw",
            surgeryCompletedAt = "2026-12-09T00:00:00Z", checkIntervalHours = 1,
            isDischarged = false, latestAssessmentAt = null,
        )
        assertEquals("Awaiting Baseline", ClinicalMath.derivePatientStatus(awaiting).label)

        val overdue = awaiting.copy(latestAssessmentAt = "2026-12-09T01:00:00Z", isOverdue = true)
        assertEquals("Check Overdue", ClinicalMath.derivePatientStatus(overdue).label)

        val discharged = awaiting.copy(isDischarged = true)
        assertEquals("Discharged", ClinicalMath.derivePatientStatus(discharged).label)

        val updJson = Gson().toJson(UpdateProfileRequest(fullName = "Mysur Chanikya", clearAvatar = true))
        assertTrue(updJson.contains("\"clear_avatar\":true"))
    }

    @Test
    fun milestone12_defaultCloudUrl_isHttpsProduction() {
        assertEquals("https://flapguard.onrender.com", SessionVault.DEFAULT_CLOUD_URL)
        assertTrue(SessionVault.DEFAULT_CLOUD_URL.startsWith("https://"))
    }
}
