package com.flapguard.v3

import androidx.camera.core.ImageCapture
import com.flapguard.v3.camera.RawCapturePolicy
import com.flapguard.v3.safety.FlapGuardBridge
import com.flapguard.v3.theme.FlapGuardPalette
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.pow
import kotlin.math.sin
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RustUniFfiNativeBridgeTest {

    @Test
    fun rustUniFfiSuppressesDetachedNirsProbeAndEnforcesDischargeGuard() {
        val detached = FlapGuardBridge.evaluateVitals(
            flapTempC = 36.0,
            controlTempC = 36.5,
            tissueSpo2Pct = 9.0,
            dopplerFlowCms = 18.0,
        )
        assertEquals("artifact", detached.status)
        assertEquals("probable_nirs_detachment", detached.artifactCode)

        val blocked = FlapGuardBridge.checkDischarge(openAlerts = 2)
        assertFalse(blocked.allowed)
        assertEquals(2u, blocked.openAlerts)

        val allowed = FlapGuardBridge.checkDischarge(openAlerts = 0)
        assertTrue(allowed.allowed)
        assertEquals(0u, allowed.openAlerts)
    }

    @Test
    fun rustUniFfiComputesMondrianAmbiguityAndNextBestCheck() {
        val conf = FlapGuardBridge.evaluateMondrian(
            probs = listOf(0.10, 0.48, 0.42),
            quantiles = listOf(0.85, 0.80, 0.80),
            availableModalityBits = 0b0000_0011,
        )
        assertFalse(conf.abstainedOod)
        assertTrue(conf.ambiguous)
        assertEquals(listOf("VenousCompromise", "ArterialCompromise"), conf.conformalSet)
        assertEquals("capture_video_rppg", conf.nextBestCheck)
    }

    @Test
    fun rustUniFfiAetherRppgExtracts75BpmAndCancelsGlobalFlicker() {
        val fps = 30.0
        val frames = 300
        val patchCount = 16
        var seed = 42L
        fun nextNoise(): Double {
            seed = (seed * 6364136223846793005L + 1442695040888963407L)
            val u = ((seed ushr 33).toDouble()) / 2147483647.0
            return (u - 0.5) * 2.0
        }

        fun makeFlatGrid(withPulse: Boolean, noiseAmp: Double): List<Double> {
            val out = ArrayList<Double>(patchCount * frames * 3)
            for (p in 0 until patchCount) {
                for (t in 0 until frames) {
                    val sec = t / fps
                    val pulse = if (withPulse) sin(2.0 * PI * 1.25 * sec + p * 0.02) else 0.0
                    out.add(180.0 + 0.5 * pulse + noiseAmp * nextNoise())
                    out.add(130.0 + 2.2 * pulse + noiseAmp * nextNoise())
                    out.add(110.0 + 0.3 * pulse + noiseAmp * nextNoise())
                }
            }
            return out
        }

        val perfused = FlapGuardBridge.analyzeRppgFlat(
            flapRgbFlat = makeFlatGrid(withPulse = true, noiseAmp = 0.25),
            flapPatchCount = patchCount,
            refRgbFlat = makeFlatGrid(withPulse = false, noiseAmp = 1.5),
            refPatchCount = patchCount,
            frameCount = frames,
            fps = fps,
        )
        assertTrue("Expected ~75 BPM, got ${perfused.dominantBpm}", abs(perfused.dominantBpm - 75.0) <= 3.5)
        assertTrue(
            "Expected high ref-corrected coherence, got ${perfused.referenceCorrectedCoherence}",
            perfused.referenceCorrectedCoherence >= 0.60,
        )
        assertFalse(perfused.artifactWarning)

        val flicker = makeFlatGrid(withPulse = true, noiseAmp = 0.15)
        val canceled = FlapGuardBridge.analyzeRppgFlat(
            flapRgbFlat = flicker,
            flapPatchCount = patchCount,
            refRgbFlat = flicker,
            refPatchCount = patchCount,
            frameCount = frames,
            fps = fps,
        )
        assertTrue(canceled.artifactWarning)
        assertTrue(canceled.referenceCorrectedCoherence <= 0.10)
    }

    @Test
    fun rustUniFfiDopplerDistinguishesArterialPulsatilityFromVenousHum() {
        val sr = 16000
        val arterial = List(sr) { i ->
            val t = i.toDouble() / sr
            val env = if ((t * 1.25) % 1.0 < 0.25) 0.85 else 0.04
            (env * sin(2.0 * PI * 1200.0 * t)).toFloat()
        }
        val venous = List(sr) { i ->
            (0.45 * sin(2.0 * PI * 260.0 * i / sr)).toFloat()
        }

        val artRep = FlapGuardBridge.analyzeDoppler(arterial, sr)
        val venRep = FlapGuardBridge.analyzeDoppler(venous, sr)
        assertEquals(64u, artRep.nMels)
        assertTrue(artRep.pulsatilityIndex > venRep.pulsatilityIndex * 3.0)
        assertTrue(artRep.spectralCentroidHz > venRep.spectralCentroidHz * 2.0)
        assertEquals(1.0f, artRep.audioFeatures[7], 1e-6f)
    }

    @Test
    fun cameraXRawCapturePolicyPrefersAdobeDngWhenSupported() {
        assertEquals(
            ImageCapture.OUTPUT_FORMAT_RAW,
            RawCapturePolicy.selectPreferredOutputFormat(
                setOf(ImageCapture.OUTPUT_FORMAT_JPEG, ImageCapture.OUTPUT_FORMAT_RAW),
            ),
        )
        assertEquals(
            ImageCapture.OUTPUT_FORMAT_JPEG,
            RawCapturePolicy.selectPreferredOutputFormat(setOf(ImageCapture.OUTPUT_FORMAT_JPEG)),
        )
    }

    @Test
    fun material3LightAndOledDarkTokensMeetWcag22ContrastRatios() {
        fun relLum(argb: Long): Double {
            val r = ((argb shr 16) and 0xFF) / 255.0
            val g = ((argb shr 8) and 0xFF) / 255.0
            val b = (argb and 0xFF) / 255.0
            fun lin(c: Double) = if (c <= 0.03928) c / 12.92 else ((c + 0.055) / 1.055).pow(2.4)
            return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
        }
        fun ratio(fg: Long, bg: Long): Double {
            val l1 = relLum(fg)
            val l2 = relLum(bg)
            return (maxOf(l1, l2) + 0.05) / (minOf(l1, l2) + 0.05)
        }

        val pairs = listOf(
            Triple("Light text", FlapGuardPalette.LIGHT_TEXT_PRIMARY, FlapGuardPalette.LIGHT_BG_SURFACE),
            Triple("Light secondary", FlapGuardPalette.LIGHT_TEXT_SECONDARY, FlapGuardPalette.LIGHT_BG_SURFACE),
            Triple("Light primary button", FlapGuardPalette.LIGHT_ACCENT_TEXT, FlapGuardPalette.LIGHT_ACCENT_BG),
            Triple("OLED text", FlapGuardPalette.OLED_TEXT_PRIMARY, FlapGuardPalette.OLED_BG_PAGE),
            Triple("OLED secondary", FlapGuardPalette.OLED_TEXT_SECONDARY, FlapGuardPalette.OLED_BG_SURFACE),
            Triple("OLED primary button", FlapGuardPalette.OLED_ACCENT_TEXT, FlapGuardPalette.OLED_ACCENT_BG),
            Triple("OLED ok badge", FlapGuardPalette.OLED_OK_TEXT, FlapGuardPalette.OLED_OK_BG),
            Triple("OLED danger badge", FlapGuardPalette.OLED_DANGER_TEXT, FlapGuardPalette.OLED_DANGER_BG),
        )
        for ((name, fg, bg) in pairs) {
            val cr = ratio(fg, bg)
            assertTrue("$name contrast $cr < 4.5:1", cr >= 4.5)
        }
    }
}
