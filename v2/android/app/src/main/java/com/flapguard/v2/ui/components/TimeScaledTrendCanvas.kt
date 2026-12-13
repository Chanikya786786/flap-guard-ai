@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)

package com.flapguard.v2.ui.components

import com.flapguard.v2.ui.theme.clinicalRed
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.flapguard.v2.data.remote.dto.AssessmentDto
import com.flapguard.v2.domain.ChartMetric
import com.flapguard.v2.domain.ClinicalMath
import com.flapguard.v2.ui.theme.ClinicalAmber
import com.flapguard.v2.ui.theme.ClinicalBlue
import com.flapguard.v2.ui.theme.ClinicalGreen
import com.flapguard.v2.ui.theme.ClinicalRed
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToInt

private val shortFmt = DateTimeFormatter.ofPattern("dd MMM HH:mm", Locale.US)

private fun fmtTs(ms: Long): String = try {
    shortFmt.format(Instant.ofEpochMilli(ms).atZone(ZoneId.systemDefault()))
} catch (_: Exception) {
    ""
}

@Composable
fun TimeScaledTrendCanvas(
    assessments: List<AssessmentDto>,
    modifier: Modifier = Modifier,
) {
    val alertRed = clinicalRed()
    var metric by remember { mutableStateOf(ChartMetric.SPO2) }
    var showExcluded by remember { mutableStateOf(false) }
    var selectedIdx by remember { mutableStateOf<Int?>(null) }

    val lineColor = when (metric) {
        ChartMetric.SPO2 -> ClinicalBlue
        ChartMetric.DELTA_T -> ClinicalAmber
        ChartMetric.DOPPLER -> ClinicalGreen
        ChartMetric.RISK -> ClinicalRed
    }

    val previewProj = remember(assessments, metric) {
        ClinicalMath.buildTimeScaledProjection(assessments, metric, 0f, 0f, 1000f, 200f)
    }
    val activePoint = selectedIdx?.let { previewProj.points.getOrNull(it) } ?: previewProj.points.lastOrNull()

    Card(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(18.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
    ) {
        Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                    Text("Patient Vitals & Risk Trend", fontWeight = FontWeight.Bold, fontSize = 16.sp)
                    Text(
                        "Plotted by real elapsed time \u00b7 Drag to inspect",
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        fontSize = 12.sp,
                    )
                }
                Text(metric.alertLabel, color = alertRed, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(12.dp))
                    .padding(3.dp),
                horizontalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                ChartMetric.entries.forEach { m ->
                    val active = m == metric
                    TextButton(
                        onClick = {
                            metric = m
                            selectedIdx = null
                        },
                        modifier = Modifier
                            .weight(1f)
                            .background(
                                if (active) MaterialTheme.colorScheme.surface else Color.Transparent,
                                RoundedCornerShape(9.dp),
                            ),
                        contentPadding = PaddingValues(vertical = 6.dp),
                    ) {
                        Text(
                            m.label,
                            fontSize = 12.sp,
                            fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
                            color = if (active) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }

            if (activePoint != null) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.Bottom,
                ) {
                    Column {
                        Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(
                                metric.format(activePoint.value),
                                color = lineColor,
                                fontSize = 22.sp,
                                fontWeight = FontWeight.Bold,
                            )
                            if (metric == ChartMetric.RISK && activePoint.lowValue != null && activePoint.highValue != null) {
                                Text(
                                    "90% range ${activePoint.lowValue.roundToInt()}-${activePoint.highValue.roundToInt()}%",
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    fontSize = 12.sp,
                                )
                            }
                        }
                        Text(
                            "${fmtTs(activePoint.tsMs)} \u00b7 ${activePoint.assessment.classification}",
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            fontSize = 12.sp,
                        )
                    }

                    if (previewProj.excluded.isNotEmpty()) {
                        FilterChip(
                            selected = showExcluded,
                            onClick = { showExcluded = !showExcluded },
                            label = { Text("Excluded (${previewProj.excluded.size})", fontSize = 11.sp) },
                        )
                    }
                }

                val outlineColor = MaterialTheme.colorScheme.outline
                val surfaceColor = MaterialTheme.colorScheme.surface
                var lastWidth by remember { mutableStateOf(1f) }

                Canvas(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(190.dp)
                        .pointerInput(assessments, metric) {
                            detectTapGestures { offset ->
                                val p = ClinicalMath.buildTimeScaledProjection(assessments, metric, 24f, 16f, (lastWidth - 48f).coerceAtLeast(1f), 156f)
                                if (p.points.isNotEmpty()) {
                                    selectedIdx = p.points.indices.minByOrNull { abs(p.points[it].x - offset.x) }
                                }
                            }
                        }
                        .pointerInput(assessments, metric) {
                            detectHorizontalDragGestures { change, _ ->
                                val p = ClinicalMath.buildTimeScaledProjection(assessments, metric, 24f, 16f, (lastWidth - 48f).coerceAtLeast(1f), 156f)
                                if (p.points.isNotEmpty()) {
                                    selectedIdx = p.points.indices.minByOrNull { abs(p.points[it].x - change.position.x) }
                                }
                            }
                        }
                ) {
                    lastWidth = size.width
                    val plotLeft = 24f
                    val plotTop = 16f
                    val plotW = (size.width - 48f).coerceAtLeast(1f)
                    val plotH = (size.height - 32f).coerceAtLeast(1f)

                    val proj = ClinicalMath.buildTimeScaledProjection(assessments, metric, plotLeft, plotTop, plotW, plotH)

                    val bandTop = if (metric.alertAbove) plotTop else proj.thresholdY
                    val bandH = if (metric.alertAbove) (proj.thresholdY - plotTop).coerceAtLeast(0f) else (plotTop + plotH - proj.thresholdY).coerceAtLeast(0f)
                    drawRect(
                        color = alertRed.copy(alpha = 0.06f),
                        topLeft = Offset(plotLeft, bandTop),
                        size = Size(plotW, bandH),
                    )

                    for (i in 0..2) {
                        val y = plotTop + (i / 2f) * plotH
                        drawLine(outlineColor, Offset(plotLeft, y), Offset(plotLeft + plotW, y), strokeWidth = 1f)
                    }

                    drawLine(
                        color = alertRed.copy(alpha = 0.7f),
                        start = Offset(plotLeft, proj.thresholdY),
                        end = Offset(plotLeft + plotW, proj.thresholdY),
                        strokeWidth = 2.5f,
                        pathEffect = PathEffect.dashPathEffect(floatArrayOf(10f, 10f)),
                    )

                    if (metric == ChartMetric.RISK && proj.points.size >= 2) {
                        val ribbonPts = proj.points.filter { it.yLow != null && it.yHigh != null }
                        if (ribbonPts.size >= 2) {
                            val ribbon = Path().apply {
                                moveTo(ribbonPts.first().x, ribbonPts.first().yHigh!!)
                                for (pt in ribbonPts.drop(1)) lineTo(pt.x, pt.yHigh!!)
                                for (pt in ribbonPts.reversed()) lineTo(pt.x, pt.yLow!!)
                                close()
                            }
                            drawPath(ribbon, color = lineColor.copy(alpha = 0.16f))
                        }
                    }

                    if (proj.points.size >= 2) {
                        val curve = Path().apply {
                            moveTo(proj.points.first().x, proj.points.first().y)
                            for (pt in proj.points.drop(1)) lineTo(pt.x, pt.y)
                        }
                        drawPath(curve, color = lineColor, style = Stroke(width = 5f, cap = StrokeCap.Round))
                    }

                    if (showExcluded) {
                        for (ex in proj.excluded) {
                            drawCircle(
                                color = if (ex.isVoided) Color.Gray else ClinicalAmber,
                                radius = 7f,
                                center = Offset(ex.x, plotTop + plotH - 8f),
                                style = Stroke(width = 3f),
                            )
                        }
                    }

                    val activeId = activePoint.assessment.id
                    proj.points.forEachIndexed { idx, pt ->
                        val isSel = pt.assessment.id == activeId
                        if (proj.points.size <= 10 || idx == proj.points.lastIndex || isSel) {
                            if (isSel) {
                                drawLine(
                                    color = lineColor.copy(alpha = 0.4f),
                                    start = Offset(pt.x, plotTop),
                                    end = Offset(pt.x, plotTop + plotH),
                                    strokeWidth = 2f,
                                )
                            }
                            drawCircle(color = if (isSel) lineColor else surfaceColor, radius = if (isSel) 9f else 6f, center = Offset(pt.x, pt.y))
                            drawCircle(color = if (isSel) surfaceColor else lineColor, radius = if (isSel) 9f else 6f, center = Offset(pt.x, pt.y), style = Stroke(width = 3.5f))
                        }
                    }
                }

                Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(fmtTs(previewProj.minTs), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    if (previewProj.maxTs > previewProj.minTs) {
                        Text(fmtTs(previewProj.maxTs), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            } else {
                Text(
                    "No valid readings yet for ${metric.label}.",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 13.sp,
                )
            }
        }
    }
}
