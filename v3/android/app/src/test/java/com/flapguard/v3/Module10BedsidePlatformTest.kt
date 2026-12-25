package com.flapguard.v3

import androidx.datastore.core.CorruptionException
import com.flapguard.v3.audio.DopplerAudioCapture
import com.flapguard.v3.camera.DualRoiFrameSample
import com.flapguard.v3.camera.RppgFrameExtractor
import com.flapguard.v3.network.FlapGuardSyncClient
import com.flapguard.v3.safety.FlapGuardBridge
import com.flapguard.v3.storage.EncryptedClinicalOutbox
import com.sun.net.httpserver.HttpServer
import java.io.File
import java.net.InetSocketAddress
import java.nio.file.Files
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class Module10BedsidePlatformTest {

    private fun rgbToYuvBt601(r: Double, g: Double, b: Double): Triple<Byte, Byte, Byte> {
        val y = (0.299 * r + 0.587 * g + 0.114 * b).roundToInt().coerceIn(0, 255).toByte()
        val u = (128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b).roundToInt().coerceIn(0, 255).toByte()
        val v = (128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b).roundToInt().coerceIn(0, 255).toByte()
        return Triple(y, u, v)
    }

    @Test
    fun tinkEncryptedDataStoreOutboxPersistsSealsAndFailsClosedOnTamper() = runBlocking {
        val tmpDir = Files.createTempDirectory("fg_tink_outbox").toFile()
        try {
            val storeFile = File(tmpDir, "outbox.enc")
            val aead = EncryptedClinicalOutbox.createInMemoryTestAead()
            val outbox = EncryptedClinicalOutbox.openWithAead(storeFile, aead)

            val q1 = outbox.enqueue(
                patientId = "BED-ENC-1",
                actorId = "dr-alden",
                hoursPostOp = 14.0,
                flapTempC = 34.0,
                controlTempC = 36.5,
                tissueSpo2Pct = 76.0,
                dopplerFlowCms = 9.0,
            )
            val q2 = outbox.enqueue(
                patientId = "BED-ENC-2",
                actorId = "dr-alden",
                hoursPostOp = 18.0,
                flapTempC = 36.2,
                controlTempC = 36.5,
                tissueSpo2Pct = 95.0,
                dopplerFlowCms = 19.0,
            )

            // Verify RFC 9562 UUIDv7 format & monotonicity
            val uuid7Re = Regex("^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
            assertTrue(uuid7Re.matches(q1.idempotencyKey))
            assertTrue(uuid7Re.matches(q2.idempotencyKey))
            assertTrue(q2.idempotencyKey > q1.idempotencyKey)

            // Verify raw disk bytes are AES-256-GCM ciphertext (zero plaintext PHI on disk)
            val rawDisk = storeFile.readBytes()
            val diskAscii = String(rawDisk, Charsets.ISO_8859_1)
            assertFalse("Plaintext PHI leaked to encrypted DataStore file", diskAscii.contains("BED-ENC-1"))

            // Reopen fresh DataStore instance on same file -> clean decrypt round-trip
            val reopened = EncryptedClinicalOutbox.openWithAead(storeFile, aead)
            val loaded = reopened.list()
            assertEquals(2, loaded.size)
            assertEquals("BED-ENC-1", loaded[0].patientId)
            assertEquals("BED-ENC-2", loaded[1].patientId)

            // Flip 1 byte in encrypted file -> MUST fail closed with CorruptionException
            val tamperedFile = File(tmpDir, "outbox_tampered.enc")
            val tamperedBytes = rawDisk.copyOf()
            tamperedBytes[tamperedBytes.lastIndex] = (tamperedBytes[tamperedBytes.lastIndex].toInt() xor 0xFF).toByte()
            tamperedFile.writeBytes(tamperedBytes)
            val tamperedOutbox = EncryptedClinicalOutbox.openWithAead(tamperedFile, aead)
            try {
                tamperedOutbox.list()
                fail("Expected Tink AES-256-GCM CorruptionException on tampered outbox file")
            } catch (_: CorruptionException) {
                // Expected fail-closed behavior
            }
        } finally {
            tmpDir.deleteRecursively()
        }
    }

    @Test
    fun yuv420FrameExtractorFeedsRealRustUniFfiAetherRppgAndPcmFeedsDoppler() {
        val width = 64
        val height = 64
        val fps = 30.0
        val frames = 150
        val samples = ArrayList<DualRoiFrameSample>(frames)

        for (t in 0 until frames) {
            val sec = t / fps
            val pulse = sin(2.0 * PI * 1.25 * sec) // 1.25 Hz = 75 BPM
            // Physiological oxyhemoglobin absorption: Green channel modulates most strongly
            val (flapY, flapU, flapV) = rgbToYuvBt601(
                r = 180.0 + 1.0 * pulse,
                g = 130.0 + 8.0 * pulse,
                b = 110.0 + 0.5 * pulse,
            )
            val refJitter = ((t * 17) % 11) * 0.2
            val (refY, refU, refV) = rgbToYuvBt601(
                r = 200.0 + refJitter,
                g = 195.0 - refJitter,
                b = 190.0 + refJitter,
            )

            val yPlane = ByteArray(width * height)
            val uPlane = ByteArray((width / 2) * (height / 2))
            val vPlane = ByteArray((width / 2) * (height / 2))

            for (py in 0 until height) {
                for (px in 0 until width) {
                    val inFlap = px in (width * 3 / 10)..(width * 7 / 10) &&
                        py in (height * 3 / 10)..(height * 7 / 10)
                    yPlane[py * width + px] = if (inFlap) flapY else refY
                    if ((px and 1) == 0 && (py and 1) == 0) {
                        val uvIdx = (py / 2) * (width / 2) + (px / 2)
                        uPlane[uvIdx] = if (inFlap) flapU else refU
                        vPlane[uvIdx] = if (inFlap) flapV else refV
                    }
                }
            }

            samples.add(
                RppgFrameExtractor.extractFromYuvPlanes(
                    width = width,
                    height = height,
                    yBytes = yPlane,
                    yRowStride = width,
                    uBytes = uPlane,
                    vBytes = vPlane,
                    uvRowStride = width / 2,
                    uvPixelStride = 1,
                ),
            )
        }

        val (flapFlat, refFlat) = RppgFrameExtractor.packToUniFfiFlat(samples)
        val rppg = FlapGuardBridge.analyzeRppgFlat(
            flapRgbFlat = flapFlat,
            flapPatchCount = RppgFrameExtractor.PATCH_COUNT,
            refRgbFlat = refFlat,
            refPatchCount = RppgFrameExtractor.PATCH_COUNT,
            frameCount = frames,
            fps = fps,
        )
        assertTrue(
            "Expected ~75 BPM from chrominance-encoded YUV420 frames, got ${rppg.dominantBpm}",
            abs(rppg.dominantBpm - 75.0) <= 5.0,
        )

        // Verify PCM16 -> normalized float -> Rust UniFFI 64-Mel Doppler pipeline
        val sr = DopplerAudioCapture.SAMPLE_RATE_HZ
        val pcm16 = ShortArray(sr) { i ->
            val sec = i.toDouble() / sr
            val env = if ((sec * 1.25) % 1.0 < 0.25) 0.8 else 0.05
            (env * 28000.0 * sin(2.0 * PI * 1100.0 * sec)).toInt().toShort()
        }
        val norm = DopplerAudioCapture.normalizePcm16(pcm16)
        val dopp = FlapGuardBridge.analyzeDoppler(norm, sr)
        assertEquals(64u, dopp.nMels)
        assertTrue(dopp.pulsatilityIndex > 1.5)
    }

    @Test
    fun okHttpSyncClientEnforcesHttpsOnLanAndFlushesEncryptedOutboxOverLoopbackTcp() = runBlocking {
        val client = FlapGuardSyncClient()

        // Non-loopback cleartext HTTP MUST fail closed
        try {
            client.validateEndpointUrl("http://10.24.0.15:8080")
            fail("Expected SecurityException for cleartext hospital LAN URL")
        } catch (_: SecurityException) {
            // Expected
        }
        assertEquals("https://flapguard.hospital.lan", client.validateEndpointUrl("https://flapguard.hospital.lan/"))

        // Real loopback HTTP server verifying Authorization Bearer + Idempotency-Key + X-Idempotent-Replay
        var seenAuth: String? = null
        var seenIdemp: String? = null
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/v3/assessments/evaluate") { ex ->
            seenAuth = ex.requestHeaders.getFirst("Authorization")
            seenIdemp = ex.requestHeaders.getFirst("Idempotency-Key")
            val resp = """{"outcome":"evaluated","open_alerts_for_patient":1,"audit_seq":42}""".toByteArray()
            ex.responseHeaders.add("Content-Type", "application/json")
            ex.responseHeaders.add("X-Idempotent-Replay", "true")
            ex.sendResponseHeaders(200, resp.size.toLong())
            ex.responseBody.use { it.write(resp) }
        }
        server.start()

        val tmpDir = Files.createTempDirectory("fg_sync_outbox").toFile()
        try {
            val outbox = EncryptedClinicalOutbox.openWithAead(
                File(tmpDir, "sync.enc"),
                EncryptedClinicalOutbox.createInMemoryTestAead(),
            )
            val queued = outbox.enqueue(
                patientId = "BED-SYNC-1",
                actorId = "dr-alden",
                hoursPostOp = 24.0,
                flapTempC = 34.0,
                controlTempC = 36.5,
                tissueSpo2Pct = 76.0,
                dopplerFlowCms = 9.0,
            )

            val baseUrl = "http://127.0.0.1:${server.address.port}"
            val (synced, remaining) = outbox.flush { item ->
                val outcome = client.submitAssessment(baseUrl, item, bearerToken = "smart-eddsa-jwt-demo")
                assertTrue(outcome.accepted)
                assertTrue(outcome.idempotentReplay)
                assertEquals(42L, outcome.auditSeq)
                assertEquals(1, outcome.openAlerts)
                true
            }
            assertEquals(1, synced)
            assertEquals(0, remaining)
            assertEquals("Bearer smart-eddsa-jwt-demo", seenAuth)
            assertEquals(queued.idempotencyKey, seenIdemp)
        } finally {
            server.stop(0)
            tmpDir.deleteRecursively()
        }
    }


    @Test
    fun certificatePinnerValidatesSpkiSha256PinsAndRejectsMalformedInput() {
        val pinned = FlapGuardSyncClient.withCertificatePins(
            hostPattern = "flapguard.hospital.lan",
            spkiSha256Pins = listOf(
                "sha256/afwiKY3RxoMmLkuRW1l7QsPZTJPwDS2pdDROQjXw8ig=",
                "sha256/klO23nT2ehFDXCfx3eHTDRESMz3asj1muO+4aIdjiuY=",
            ),
        )
        assertEquals("https://flapguard.hospital.lan", pinned.validateEndpointUrl("https://flapguard.hospital.lan/"))

        try {
            FlapGuardSyncClient.withCertificatePins("https://flapguard.hospital.lan", listOf("sha256/afwiKY3RxoMmLkuRW1l7QsPZTJPwDS2pdDROQjXw8ig="))
            fail("Expected IllegalArgumentException when passing full URL as pin hostPattern")
        } catch (_: IllegalArgumentException) {
            // Expected
        }

        try {
            FlapGuardSyncClient.withCertificatePins("flapguard.hospital.lan", listOf("md5/invalid"))
            fail("Expected IllegalArgumentException for non-sha256 pin")
        } catch (_: IllegalArgumentException) {
            // Expected
        }
    }
}
