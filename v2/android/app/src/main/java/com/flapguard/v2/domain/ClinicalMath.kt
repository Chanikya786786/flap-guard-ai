package com.flapguard.v2.domain

import com.flapguard.v2.data.remote.dto.AssessmentDto
import java.time.Instant
import java.util.Locale
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

enum class ChartMetric(
    val label: String,
    val minY: Float,
    val maxY: Float,
    val alertThreshold: Float,
    val alertAbove: Boolean,
    val alertLabel: String,
) {
    SPO2("SpO2", 60f, 100f, 90f, false, "Alert < 90%"),
    DELTA_T("Delta-T", -1f, 4.5f, 1.8f, true, "Alert >= 1.8\u00b0C"),
    DOPPLER("Doppler", 0f, 35f, 12f, false, "Alert < 12 cm/s"),
    RISK("Risk", 0f, 100f, 70f, true, "Critical >= 70%");

    fun extract(a: AssessmentDto): Float? = when (this) {
        SPO2 -> a.tissueSpo2Pct?.toFloat()
        DELTA_T -> a.tempDeltaC?.toFloat()
        DOPPLER -> a.dopplerFlowCms?.toFloat()
        RISK -> a.riskScore?.let { (it * 100.0).toFloat() }
    }

    fun format(v: Float): String = when (this) {
        SPO2 -> String.format(Locale.US, "%.1f%%", v)
        DELTA_T -> String.format(Locale.US, "%.1f\u00b0C", v)
        DOPPLER -> String.format(Locale.US, "%.1f cm/s", v)
        RISK -> "${v.roundToInt()}%"
    }
}

data class ProjectedPoint(
    val assessment: AssessmentDto,
    val tsMs: Long,
    val value: Float,
    val lowValue: Float?,
    val highValue: Float?,
    val x: Float,
    val y: Float,
    val yLow: Float?,
    val yHigh: Float?,
)

data class ExcludedMarker(
    val assessment: AssessmentDto,
    val tsMs: Long,
    val x: Float,
    val isVoided: Boolean,
)

data class TimeScaledProjection(
    val points: List<ProjectedPoint>,
    val excluded: List<ExcludedMarker>,
    val minTs: Long,
    val maxTs: Long,
    val yMin: Float,
    val yMax: Float,
    val thresholdY: Float,
)

object ClinicalMath {

    fun parseIsoMillis(iso: String?): Long? {
        if (iso.isNullOrBlank()) return null
        return try {
            Instant.parse(iso).toEpochMilli()
        } catch (_: Exception) {
            null
        }
    }

    fun buildTimeScaledProjection(
        assessments: List<AssessmentDto>,
        metric: ChartMetric,
        plotLeft: Float,
        plotTop: Float,
        plotWidth: Float,
        plotHeight: Float,
    ): TimeScaledProjection {
        val sorted = assessments
            .mapNotNull { a -> parseIsoMillis(a.recordedAt)?.let { ts -> a to ts } }
            .sortedBy { it.second }

        val validRaw = mutableListOf<Triple<AssessmentDto, Long, Float>>()
        val excludedRaw = mutableListOf<Triple<AssessmentDto, Long, Boolean>>()

        for ((a, ts) in sorted) {
            if (a.enteredInError) {
                excludedRaw.add(Triple(a, ts, true))
                continue
            }
            if (a.isArtifact) {
                excludedRaw.add(Triple(a, ts, false))
                continue
            }
            val v = metric.extract(a)
            if (v != null && v.isFinite()) {
                validRaw.add(Triple(a, ts, v))
            }
        }

        val allTs = validRaw.map { it.second } + excludedRaw.map { it.second }
        val minTs = allTs.minOrNull() ?: 0L
        val maxTs = allTs.maxOrNull() ?: 0L
        val spanMs = (maxTs - minTs).toDouble()

        var yMin = metric.minY
        var yMax = metric.maxY
        for ((_, _, v) in validRaw) {
            if (v < yMin) yMin = floor(v - 2f)
            if (v > yMax) yMax = ceil(v + 2f)
        }
        val ySpan = max(0.001f, yMax - yMin)

        fun mapX(ts: Long): Float =
            if (spanMs <= 0.0) plotLeft + plotWidth / 2f
            else plotLeft + (((ts - minTs) / spanMs).toFloat() * plotWidth)

        fun mapY(v: Float): Float {
            val clamped = min(yMax, max(yMin, v))
            return plotTop + (1f - (clamped - yMin) / ySpan) * plotHeight
        }

        val points = validRaw.map { (a, ts, v) ->
            val lowV = if (metric == ChartMetric.RISK) a.riskIntervalLow?.let { (it * 100.0).toFloat() } else null
            val highV = if (metric == ChartMetric.RISK) a.riskIntervalHigh?.let { (it * 100.0).toFloat() } else null
            ProjectedPoint(
                assessment = a,
                tsMs = ts,
                value = v,
                lowValue = lowV,
                highValue = highV,
                x = mapX(ts),
                y = mapY(v),
                yLow = lowV?.let { mapY(it) },
                yHigh = highV?.let { mapY(it) },
            )
        }

        val excluded = excludedRaw.map { (a, ts, isVoided) ->
            ExcludedMarker(assessment = a, tsMs = ts, x = mapX(ts), isVoided = isVoided)
        }

        return TimeScaledProjection(
            points = points,
            excluded = excluded,
            minTs = minTs,
            maxTs = maxTs,
            yMin = yMin,
            yMax = yMax,
            thresholdY = mapY(metric.alertThreshold),
        )
    }

    fun computeLiveDeltaT(flapStr: String, controlStr: String): Double? {
        val f = flapStr.trim().toDoubleOrNull() ?: return null
        val c = controlStr.trim().toDoubleOrNull() ?: return null
        return ((c - f) * 100.0).roundToInt() / 100.0
    }

    fun previewProbeArtifactWarning(
        flapTemp: Double?,
        controlTemp: Double?,
        deltaT: Double?,
        spo2: Double?,
        doppler: Double?,
    ): String? {
        val issues = mutableListOf<String>()
        if (flapTemp != null && (flapTemp < 24.0 || flapTemp > 42.0)) {
            issues.add("Flap temp outside physiological range (24-42\u00b0C)")
        }
        if (controlTemp != null && (controlTemp < 28.0 || controlTemp > 42.0)) {
            issues.add("Control temp outside physiological range (28-42\u00b0C)")
        }
        if (deltaT != null && (deltaT < -4.0 || deltaT > 6.0)) {
            issues.add("Delta-T exceeds contact gradient (-4 to +6\u00b0C)")
        }
        if (spo2 != null && (spo2 < 35.0 || spo2 > 100.0)) {
            issues.add("SpO2 < 35% indicates probable probe detachment")
        }
        if (doppler != null && (doppler < 0.0 || doppler > 60.0)) {
            issues.add("Doppler outside instrument bounds (0-60 cm/s)")
        }
        return if (issues.isEmpty()) null else issues.joinToString(" \u00b7 ")
    }

    fun formatClinicianName(raw: String): String {
        val t = raw.trim()
        if (t.isEmpty()) return t
        val allCaps = t == t.uppercase(Locale.US) && t.any { it.isLetter() }
        if (!allCaps) return t
        return t.lowercase(Locale.US).split(Regex("\\s+")).joinToString(" ") { w ->
            w.replaceFirstChar { it.titlecase(Locale.US) }
        }
    }
}
