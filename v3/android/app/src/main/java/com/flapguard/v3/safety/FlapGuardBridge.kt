package com.flapguard.v3.safety

import com.flapguard.v3.core.MobileConformalDecision
import com.flapguard.v3.core.MobileDischargeDecision
import com.flapguard.v3.core.MobileDopplerReport
import com.flapguard.v3.core.MobileGateDecision
import com.flapguard.v3.core.MobileRawVitals
import com.flapguard.v3.core.MobileRppgReport
import com.flapguard.v3.core.analyzeDopplerMobile
import com.flapguard.v3.core.analyzeRppgFlatMobile
import com.flapguard.v3.core.canDischargeMobile
import com.flapguard.v3.core.evaluateMondrianAndNextCheckMobile
import com.flapguard.v3.core.evaluatePhysiologicalGateMobile
import kotlin.math.exp
import kotlin.math.max

/**
 * Single Kotlin facade backed 100% by the Kani-verified Rust `flapguard-core`
 * and `flapguard-dsp` crates via UniFFI 0.33.0 JNI.
 */
object FlapGuardBridge {
    fun evaluateVitals(
        flapTempC: Double?,
        controlTempC: Double?,
        tissueSpo2Pct: Double?,
        dopplerFlowCms: Double?,
    ): MobileGateDecision = evaluatePhysiologicalGateMobile(
        MobileRawVitals(
            flapTempC = flapTempC,
            controlTempC = controlTempC,
            tissueSpo2Pct = tissueSpo2Pct,
            dopplerFlowCms = dopplerFlowCms,
        ),
    )

    fun checkDischarge(openAlerts: Int): MobileDischargeDecision =
        canDischargeMobile(openAlerts.coerceAtLeast(0).toUInt())

    fun evaluateMondrian(
        probs: List<Double>,
        quantiles: List<Double> = listOf(0.85, 0.85, 0.85),
        availableModalityBits: Int,
    ): MobileConformalDecision = evaluateMondrianAndNextCheckMobile(
        probs = probs,
        quantiles = quantiles,
        availableModalityBits = (availableModalityBits and 0xFF).toUByte(),
    )

    fun analyzeRppgFlat(
        flapRgbFlat: List<Double>,
        flapPatchCount: Int,
        refRgbFlat: List<Double>,
        refPatchCount: Int,
        frameCount: Int,
        fps: Double,
    ): MobileRppgReport = analyzeRppgFlatMobile(
        flapRgbFlat = flapRgbFlat,
        flapPatchCount = flapPatchCount.toUInt(),
        refRgbFlat = refRgbFlat,
        refPatchCount = refPatchCount.toUInt(),
        frameCount = frameCount.toUInt(),
        fps = fps,
    )

    fun analyzeDoppler(
        pcm: List<Float>,
        sampleRateHz: Int,
    ): MobileDopplerReport = analyzeDopplerMobile(
        pcm = pcm,
        sampleRateHz = sampleRateHz.toUInt(),
    )

    fun computeDemoProbabilities(
        tempDeltaC: Double,
        spo2Pct: Double,
        dopplerCms: Double,
    ): List<Double> {
        val venous = max(0.0, tempDeltaC - 1.4) * 1.1 + max(0.0, 88.0 - spo2Pct) * 0.14
        val arterial = max(0.0, 11.0 - dopplerCms) * 0.35 + max(0.0, tempDeltaC - 2.0) * 0.7
        val eNorm = exp((2.2 - venous - arterial).coerceIn(-10.0, 10.0))
        val eVen = exp((venous - 0.3).coerceIn(-10.0, 10.0))
        val eArt = exp((arterial - 0.5).coerceIn(-10.0, 10.0))
        val total = eNorm + eVen + eArt
        return listOf(eNorm / total, eVen / total, eArt / total)
    }
}
