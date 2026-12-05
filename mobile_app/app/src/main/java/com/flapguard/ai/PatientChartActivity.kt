package com.flapguard.ai

import android.content.Intent
import android.content.res.ColorStateList
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.PopupMenu
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import org.json.JSONArray
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.concurrent.Executors

class PatientChartActivity : AppCompatActivity() {

    private val executor = Executors.newSingleThreadExecutor()
    private var wasBackgroundedForLock = false
    private var suppressChildLock = false
    private val mainHandler = Handler(Looper.getMainLooper())

    private lateinit var chartView: TrendChartView
    private lateinit var tvThresholdHint: TextView
    private lateinit var tabSpo2: TextView
    private lateinit var tabDelta: TextView
    private lateinit var tabDoppler: TextView
    private lateinit var tabRisk: TextView
    private lateinit var llRecentReadings: LinearLayout
    private lateinit var tvRecentEmpty: TextView
    private lateinit var tvTrendBadge: TextView
    private lateinit var tvConfBadge: TextView
    private lateinit var tvOodWarning: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        SecurePrefs.applySavedTheme(this)
        super.onCreate(savedInstanceState)
        if (intent.getBooleanExtra("flag_secure", false)) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
        setContentView(R.layout.activity_patient_chart)

        val patientId = intent.getIntExtra("patient_id", -1)
        val mrn = intent.getStringExtra("mrn").orEmpty()
        val fullName = intent.getStringExtra("full_name").orEmpty()
        val age = intent.getIntExtra("age", 0)
        val flapType = intent.getStringExtra("flap_type").orEmpty()
        val surgerySite = intent.getStringExtra("surgery_site").orEmpty()
        val hoursPostOp = intent.getDoubleExtra("hours_post_op", 0.0)
        val riskTier = intent.getStringExtra("risk_tier").orEmpty()
        val alertMessage = intent.getStringExtra("alert_message").orEmpty()
        val trendStatus = intent.getStringExtra("trend_status").orEmpty().ifBlank { "Baseline Established" }
        val confidenceLabel = intent.getStringExtra("confidence_label").orEmpty().ifBlank { "High" }
        val oodFlag = intent.getBooleanExtra("ood_flag", false)
        val schedLabel = intent.getStringExtra("check_schedule_label").orEmpty()
        val schedOverdue = intent.getBooleanExtra("check_overdue", false)
        val bedsideExam = intent.getStringExtra("bedside_exam_summary").orEmpty()
        val serverUrl = intent.getStringExtra("server_url").orEmpty()
        val authToken = intent.getStringExtra("auth_token").orEmpty()

        findViewById<ImageButton>(R.id.btn_chart_back).setOnClickListener { finish() }

        // Safe overflow menu for Archive (never beside Assess thumb CTA)
        findViewById<ImageButton>(R.id.btn_chart_more).setOnClickListener { anchor ->
            val popup = PopupMenu(this, anchor)
            popup.menu.add(0, 1, 0, "Archive Patient")
            popup.setOnMenuItemClickListener { item ->
                if (item.itemId == 1) {
                    returnAction("archive", patientId)
                    true
                } else false
            }
            popup.show()
        }

        findViewById<TextView>(R.id.tv_sheet_patient_name).text = fullName
        findViewById<TextView>(R.id.tv_sheet_patient_meta).text = String.format(
            Locale.US, "%s · %dy · %.1fh post-op", mrn, age, hoursPostOp
        )
        findViewById<TextView>(R.id.tv_sheet_flap_info).text = "$flapType — $surgerySite"

        val tvBadge = findViewById<TextView>(R.id.tv_sheet_risk_badge)
        tvBadge.text = if (riskTier == "Low") "Healthy" else riskTier.ifBlank { "New" }
        val (badgeBg, badgeFg) = tierColors(riskTier)
        tvBadge.backgroundTintList = ColorStateList.valueOf(badgeBg)
        tvBadge.setTextColor(badgeFg)

        val tvSched = findViewById<TextView>(R.id.tv_detail_schedule)
        if (schedLabel.isNotBlank()) {
            tvSched.visibility = View.VISIBLE
            tvSched.text = formatScheduleLabel(schedLabel)
            tvSched.setTextColor(
                ContextCompat.getColor(this, if (schedOverdue) R.color.fg_danger else R.color.fg_accent)
            )
        }

        tvTrendBadge = findViewById(R.id.tv_detail_trend_badge)
        tvConfBadge = findViewById(R.id.tv_detail_conf_badge)
        tvOodWarning = findViewById(R.id.tv_detail_ood_warning)
        findViewById<TextView>(R.id.tv_detail_schedule).setOnClickListener {
            showProtocolReferenceDialog()
        }
        applyTrendAndConfidence(trendStatus, confidenceLabel, oodFlag)

        val colNormal = ContextCompat.getColor(this, R.color.fg_text_primary)
        val colDanger = ContextCompat.getColor(this, R.color.fg_danger)
        val colWarning = ContextCompat.getColor(this, R.color.fg_warning)

        val tvDelta = findViewById<TextView>(R.id.tv_detail_delta)
        if (intent.getBooleanExtra("has_delta", false)) {
            val v = intent.getDoubleExtra("temp_delta_c", 0.0)
            tvDelta.text = String.format(Locale.US, "%.1f°C", v)
            tvDelta.setTextColor(if (v >= 1.8) colDanger else colNormal)
        }

        val tvSpo2 = findViewById<TextView>(R.id.tv_detail_spo2)
        if (intent.getBooleanExtra("has_spo2", false)) {
            val v = intent.getDoubleExtra("spo2_pct", 0.0)
            tvSpo2.text = String.format(Locale.US, "%.1f%%", v)
            tvSpo2.setTextColor(if (v < 90.0) colDanger else colNormal)
        }

        val tvDoppler = findViewById<TextView>(R.id.tv_detail_doppler)
        if (intent.getBooleanExtra("has_doppler", false)) {
            val v = intent.getDoubleExtra("doppler_cm_s", 0.0)
            tvDoppler.text = String.format(Locale.US, "%.1f cm/s", v)
            tvDoppler.setTextColor(if (v < 12.0) colDanger else colNormal)
        }

        val tvVisual = findViewById<TextView>(R.id.tv_detail_visual)
        if (intent.getBooleanExtra("has_visual", false)) {
            val v = intent.getDoubleExtra("visual_score", 0.0)
            tvVisual.text = String.format(Locale.US, "%.0f/100", v)
            tvVisual.setTextColor(
                when {
                    v < 50.0 -> colDanger
                    v < 70.0 -> colWarning
                    else -> colNormal
                }
            )
        }

        val cleanGuidance = alertMessage
            .replace(Regex("""^(URGENT|WARNING|WATCH|MONITOR)\s*\[[^\]]+\]:\s*""", RegexOption.IGNORE_CASE), "")
            .trim()
            .ifBlank { "No sensor assessments logged yet for this patient." }
        val tvSummary = findViewById<TextView>(R.id.tv_detail_summary)
        tvSummary.text = cleanGuidance
        if (riskTier == "Critical") {
            tvSummary.backgroundTintList = ColorStateList.valueOf(ContextCompat.getColor(this, R.color.fg_danger_bg))
        } else if (riskTier == "High") {
            tvSummary.backgroundTintList = ColorStateList.valueOf(ContextCompat.getColor(this, R.color.fg_warning_bg))
        }
        // Borderless calm hierarchy — no pink wireframe box on Critical card

        if (bedsideExam.isNotBlank()) {
            findViewById<MaterialCardView>(R.id.card_chart_exam).visibility = View.VISIBLE
            val llExam = findViewById<LinearLayout>(R.id.ll_chart_exam_rows)
            val parts = bedsideExam.split(" · ").filter { it.isNotBlank() }
            for (part in parts) {
                val kv = part.split(":", limit = 2)
                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    setPadding(0, dp(3), 0, dp(3))
                }
                val tvKey = TextView(this).apply {
                    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.40f)
                    text = kv.getOrNull(0)?.trim().orEmpty()
                    textSize = 12f
                    setTextColor(ContextCompat.getColor(this@PatientChartActivity, R.color.fg_text_muted))
                }
                val valStr = kv.getOrNull(1)?.trim().orEmpty()
                val abnormal = valStr.contains("Venous", true) || valStr.contains("Arterial", true) ||
                    valStr.contains("Absent", true) || valStr.contains("Tense", true) ||
                    valStr.contains("Weak", true) || valStr.contains("Flaccid", true)
                val tvVal = TextView(this).apply {
                    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.60f)
                    text = valStr
                    textSize = 12f
                    setTextColor(
                        ContextCompat.getColor(
                            this@PatientChartActivity,
                            if (abnormal) R.color.fg_danger else R.color.fg_text_primary
                        )
                    )
                }
                row.addView(tvKey)
                row.addView(tvVal)
                llExam.addView(row)
            }
        }

        chartView = findViewById(R.id.view_trend_chart)
        tvThresholdHint = findViewById(R.id.tv_chart_threshold_hint)
        tabSpo2 = findViewById(R.id.tab_metric_spo2)
        tabDelta = findViewById(R.id.tab_metric_delta)
        tabDoppler = findViewById(R.id.tab_metric_doppler)
        tabRisk = findViewById(R.id.tab_metric_risk)
        llRecentReadings = findViewById(R.id.ll_recent_readings)
        tvRecentEmpty = findViewById(R.id.tv_recent_empty)

        tabSpo2.setOnClickListener { selectMetricTab(TrendChartView.MetricMode.SPO2) }
        tabDelta.setOnClickListener { selectMetricTab(TrendChartView.MetricMode.TEMP_DELTA) }
        tabDoppler.setOnClickListener { selectMetricTab(TrendChartView.MetricMode.DOPPLER) }
        tabRisk.setOnClickListener { selectMetricTab(TrendChartView.MetricMode.RISK) }
        selectMetricTab(TrendChartView.MetricMode.SPO2)

        findViewById<MaterialButton>(R.id.btn_sheet_assess).setOnClickListener {
            returnAction("assess", patientId)
        }
        findViewById<MaterialButton>(R.id.btn_chart_outcome).setOnClickListener {
            returnAction("outcome", patientId)
        }

        if (patientId > 0 && serverUrl.isNotBlank()) {
            loadReadings(serverUrl, authToken, patientId)
        } else {
            tvRecentEmpty.text = "No trend history available."
        }
    }

    private fun applyTrendAndConfidence(trend: String, conf: String, ood: Boolean) {
        tvTrendBadge.text = "Trend: $trend"
        val isWorsening = trend.contains("Deteriorat", true) || trend.contains("Compromise", true)
        val isImproving = trend.contains("Improv", true)
        val tFg = when {
            isWorsening -> R.color.fg_danger
            isImproving -> R.color.fg_success
            else -> R.color.fg_primary_text
        }
        tvTrendBadge.setTextColor(ContextCompat.getColor(this, tFg))
        tvConfBadge.text = "· Reliability: ${conf.substringBefore(" —")}"
        tvOodWarning.visibility = if (ood) View.VISIBLE else View.GONE
    }

    private fun selectMetricTab(mode: TrendChartView.MetricMode) {
        chartView.setMetricMode(mode)
        tvThresholdHint.text = when (mode) {
            TrendChartView.MetricMode.SPO2 -> "Alert < 90%"
            TrendChartView.MetricMode.TEMP_DELTA -> "Alert ≥ 1.8°C"
            TrendChartView.MetricMode.DOPPLER -> "Alert < 12 cm/s"
            TrendChartView.MetricMode.RISK -> "Critical ≥ 70%"
        }
        val activeFg = ContextCompat.getColor(this, R.color.fg_text_primary)
        val idleFg = ContextCompat.getColor(this, R.color.fg_text_muted)
        val elev = resources.displayMetrics.density * 1.5f

        val tabs = listOf(
            tabSpo2 to TrendChartView.MetricMode.SPO2,
            tabDelta to TrendChartView.MetricMode.TEMP_DELTA,
            tabDoppler to TrendChartView.MetricMode.DOPPLER,
            tabRisk to TrendChartView.MetricMode.RISK
        )
        for ((tv, m) in tabs) {
            val active = (m == mode)
            if (active) {
                tv.setBackgroundResource(R.drawable.bg_segment_active)
                tv.elevation = 0f
                tv.setTextColor(activeFg)
            } else {
                tv.background = null
                tv.elevation = 0f
                tv.setTextColor(idleFg)
            }
        }
    }

    private fun loadReadings(serverUrl: String, authToken: String, patientId: Int) {
        executor.execute {
            val res = ApiClient.request(serverUrl, "/mobile/patients/$patientId/readings", "GET", null, authToken)
            val rawDates = mutableListOf<Date?>()
            val rawObjs = mutableListOf<org.json.JSONObject>()
            if (res.ok) {
                val arr = res.json.optJSONArray("readings") ?: JSONArray()
                for (i in arr.length() - 1 downTo 0) {
                    val obj = arr.getJSONObject(i)
                    rawObjs.add(obj)
                    rawDates.add(parseUtcIso(obj.optString("created_at", "")))
                }
            }

            // Show date prefix whenever readings span multiple calendar days so X-axis never looks reversed
            val dayFmt = SimpleDateFormat("yyyyMMdd", Locale.US)
            val uniqueDays = rawDates.filterNotNull().map { dayFmt.format(it) }.toSet()
            val multiDay = uniqueDays.size > 1
            val chartFmt = SimpleDateFormat(if (multiDay) "dd MMM HH:mm" else "HH:mm", Locale.getDefault())
            val logFmt = SimpleDateFormat("dd MMM · HH:mm", Locale.getDefault())

            val pts = mutableListOf<ReadingPoint>()
            for (i in rawObjs.indices) {
                val r = rawObjs[i]
                val d = rawDates[i]
                val hrs = r.optDouble("hours_post_op", 0.0)
                val chartLbl = d?.let { chartFmt.format(it) } ?: String.format(Locale.US, "%.0fh", hrs)
                val logLbl = d?.let { logFmt.format(it) } ?: chartLbl
                pts.add(
                    ReadingPoint(
                        label = chartLbl,
                        tempDeltaC = r.optDouble("temp_delta_c", 0.0),
                        spo2Pct = r.optDouble("spo2_pct", 0.0),
                        dopplerCmS = r.optDouble("doppler_flow_cm_s", 0.0),
                        riskScorePct = r.optDouble("risk_score_pct", 0.0),
                        riskTier = r.optString("risk_tier", ""),
                        predictedClass = r.optString("predicted_class", ""),
                        bedsideExam = r.optString("bedside_exam_summary", ""),
                        oodFlag = r.optBoolean("ood_flag", false),
                        createdAtIso = logLbl
                    )
                )
            }

            val latestObj = rawObjs.lastOrNull()
            mainHandler.post {
                if (latestObj != null) {
                    val ood = latestObj.optBoolean("ood_flag", false)
                    val rawTrend = latestObj.optString("trend_status", "Baseline Established")
                    val resolvedTrend = resolveEffectiveTrend(rawTrend, pts, ood)
                    applyTrendAndConfidence(
                        resolvedTrend,
                        latestObj.optString("confidence_label", "High"),
                        ood
                    )
                }
                val latestPt = pts.lastOrNull()
                if (latestPt != null) {
                    val drivers = buildRiskDrivers(latestPt)
                    if (drivers.isNotBlank()) {
                        val tvSum = findViewById<TextView>(R.id.tv_detail_summary)
                        val existing = tvSum.text.toString()
                        if (!existing.contains("Key drivers:")) {
                            tvSum.text = "$existing\nKey drivers: $drivers"
                        }
                    }
                }
                chartView.setReadings(pts)
                renderRecentLog(pts.asReversed().take(8))
            }
        }
    }

    private fun renderRecentLog(recent: List<ReadingPoint>) {
        llRecentReadings.removeAllViews()
        if (recent.isEmpty()) {
            tvRecentEmpty.visibility = View.VISIBLE
            tvRecentEmpty.text = "No assessments recorded yet."
            return
        }
        tvRecentEmpty.visibility = View.GONE
        for ((idx, pt) in recent.withIndex()) {
            if (idx > 0) {
                val div = View(this).apply {
                    layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1))
                    setBackgroundColor(ContextCompat.getColor(this@PatientChartActivity, R.color.fg_divider))
                }
                llRecentReadings.addView(div)
            }
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(4), dp(11), dp(4), dp(11))
                isClickable = true
                isFocusable = true
                val outVal = android.util.TypedValue()
                if (theme.resolveAttribute(android.R.attr.selectableItemBackground, outVal, true)) {
                    setBackgroundResource(outVal.resourceId)
                }
                setOnClickListener { showReadingDetailDialog(pt) }
            }
            val top = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val dotColor = when (pt.riskTier) {
                "Critical" -> ContextCompat.getColor(this@PatientChartActivity, R.color.fg_danger)
                "High" -> ContextCompat.getColor(this@PatientChartActivity, R.color.fg_warning)
                "Moderate" -> ContextCompat.getColor(this@PatientChartActivity, R.color.fg_info)
                else -> ContextCompat.getColor(this@PatientChartActivity, R.color.fg_success)
            }
            val dot = View(this).apply {
                layoutParams = LinearLayout.LayoutParams(dp(8), dp(8)).apply { marginEnd = dp(9) }
                background = ContextCompat.getDrawable(this@PatientChartActivity, R.drawable.bg_dot)
                backgroundTintList = ColorStateList.valueOf(dotColor)
            }
            val shortCls = pt.predictedClass
                .replace(" Compromise", "")
                .ifBlank { pt.riskTier }
            val tvLabel = TextView(this).apply {
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
                text = "$shortCls · ${String.format(Locale.US, "%.1f%%", pt.riskScorePct)}"
                textSize = 13.5f
                maxLines = 1
                fontFeatureSettings = "tnum"
                typeface = androidx.core.content.res.ResourcesCompat.getFont(this@PatientChartActivity, R.font.inter_semibold)
                setTextColor(ContextCompat.getColor(this@PatientChartActivity, R.color.fg_text_primary))
            }
            val stamp = pt.createdAtIso.ifBlank { pt.label }
            val tvStamp = TextView(this).apply {
                text = stamp
                textSize = 11.5f
                fontFeatureSettings = "tnum"
                setTextColor(ContextCompat.getColor(this@PatientChartActivity, R.color.fg_text_muted))
            }
            top.addView(dot)
            top.addView(tvLabel)
            top.addView(tvStamp)
            row.addView(top)

            val oodTag = if (pt.oodFlag) "  ·  Verify Probe" else ""
            val tvMetrics = TextView(this).apply {
                text = String.format(
                    Locale.US, "ΔT %.1f°C  ·  SpO₂ %.1f%%  ·  Doppler %.1f cm/s%s",
                    pt.tempDeltaC, pt.spo2Pct, pt.dopplerCmS, oodTag
                )
                textSize = 12f
                fontFeatureSettings = "tnum"
                setPadding(dp(17), dp(3), 0, 0)
                setTextColor(ContextCompat.getColor(this@PatientChartActivity, R.color.fg_text_muted))
            }
            row.addView(tvMetrics)

            if (pt.bedsideExam.isNotBlank()) {
                val tvExam = TextView(this).apply {
                    text = pt.bedsideExam
                    textSize = 11f
                    setPadding(0, dp(2), 0, 0)
                    setTextColor(ContextCompat.getColor(this@PatientChartActivity, R.color.fg_text_secondary))
                }
                row.addView(tvExam)
            }
            llRecentReadings.addView(row)
        }
    }

    private fun resolveEffectiveTrend(rawTrend: String, pts: List<ReadingPoint>, ood: Boolean): String {
        if (ood) return "Unverified (Probe Check)"
        if (pts.size < 2) return rawTrend.ifBlank { "Baseline Established" }
        if (rawTrend.isNotBlank() && !rawTrend.equals("Baseline Established", ignoreCase = true)) {
            return rawTrend
        }
        val base = pts.first()
        val curr = pts.last()
        val spo2Diff = curr.spo2Pct - base.spo2Pct
        val dtDiff = curr.tempDeltaC - base.tempDeltaC
        val doppPct = ((curr.dopplerCmS - base.dopplerCmS) / kotlin.math.max(base.dopplerCmS, 1.0)) * 100.0
        val criticallyImpaired = curr.spo2Pct < 88.0 || curr.tempDeltaC >= 2.0 || curr.dopplerCmS < 10.0
        return when {
            spo2Diff <= -15.0 || dtDiff >= 1.8 || doppPct <= -55.0 -> "Rapid Deterioration"
            spo2Diff <= -8.0 || dtDiff >= 1.0 || doppPct <= -35.0 -> "Deteriorating"
            spo2Diff >= 5.0 && dtDiff <= -0.5 -> "Improving"
            criticallyImpaired -> "Persistent Compromise"
            else -> "Stable"
        }
    }

    private fun buildRiskDrivers(pt: ReadingPoint): String {
        val items = mutableListOf<String>()
        if (pt.tempDeltaC >= 1.8) items.add(String.format(Locale.US, "ΔT %.1f°C (≥1.8)", pt.tempDeltaC))
        if (pt.spo2Pct < 90.0) items.add(String.format(Locale.US, "SpO₂ %.1f%% (<90%%)", pt.spo2Pct))
        if (pt.dopplerCmS < 12.0) items.add(String.format(Locale.US, "Doppler %.1f cm/s (<12)", pt.dopplerCmS))
        if (pt.oodFlag) items.add("Probe artifact / OOD")
        return items.joinToString(" · ")
    }

    private fun showReadingDetailDialog(pt: ReadingPoint) {
        val status = if (pt.riskTier == "Low") "Healthy" else pt.riskTier
        val drivers = buildRiskDrivers(pt).ifBlank { "All primary vitals within safe thresholds" }
        val examLine = if (pt.bedsideExam.isNotBlank()) "\n\nBedside Exam:\n${pt.bedsideExam}" else ""
        val probeLine = if (pt.oodFlag) "\n\nProbe Warning: Out-of-distribution reading — verify sensor placement." else ""
        val msg = String.format(
            Locale.US,
            "Recorded: %s\nClassification: %s (%s · %.1f%% risk)\n\nTemp Drop (ΔT): %.1f°C  (Alert ≥ 1.8°C)\nTissue SpO₂: %.1f%%  (Alert < 90%%)\nDoppler Flow: %.1f cm/s  (Alert < 12)\n\nDrivers: %s%s%s",
            pt.createdAtIso.ifBlank { pt.label },
            pt.predictedClass.ifBlank { status },
            status,
            pt.riskScorePct,
            pt.tempDeltaC,
            pt.spo2Pct,
            pt.dopplerCmS,
            drivers,
            examLine,
            probeLine
        )
        com.google.android.material.dialog.MaterialAlertDialogBuilder(this)
            .setTitle("Assessment Details")
            .setMessage(msg)
            .setPositiveButton("Close", null)
            .show()
    }

    private fun showProtocolReferenceDialog() {
        val msg = "Postoperative Free-Flap Surveillance Schedule:\n" +
            "• 0–24h post-op: Q1h (every 60 min)\n" +
            "• 24–72h post-op: Q2h (every 2 hours — peak salvage window)\n" +
            "• > 72h post-op: Q4h (every 4 hours)\n\n" +
            "Primary Bedside Alert Thresholds:\n" +
            "• Temp Drop (ΔT): Alert ≥ 1.8°C (Normal < 1.5°C)\n" +
            "• Tissue SpO₂: Alert < 90% (Normal > 92%)\n" +
            "• Doppler Flow: Alert < 12 cm/s (Normal > 15 cm/s)\n" +
            "• Flap Color Score: Watch < 70 · Critical < 50\n\n" +
            "Institutional surgical orders always take precedence."
        com.google.android.material.dialog.MaterialAlertDialogBuilder(this)
            .setTitle("Surveillance Protocol & Thresholds")
            .setMessage(msg)
            .setPositiveButton("Got It", null)
            .show()
    }

    private fun parseUtcIso(iso: String): Date? {
        if (iso.isBlank()) return null
        return try {
            val clean = iso.substringBefore(".").substringBefore("+").substringBefore("Z")
            SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss", Locale.US).apply {
                timeZone = TimeZone.getTimeZone("UTC")
            }.parse(clean)
        } catch (_: Exception) {
            null
        }
    }

    private fun tierColors(tier: String): Pair<Int, Int> {
        return when (tier) {
            "Critical" -> ContextCompat.getColor(this, R.color.fg_danger) to ContextCompat.getColor(this, R.color.white)
            "High" -> ContextCompat.getColor(this, R.color.fg_warning) to ContextCompat.getColor(this, R.color.white)
            "Moderate" -> ContextCompat.getColor(this, R.color.fg_info_bg) to ContextCompat.getColor(this, R.color.fg_info)
            "Low" -> ContextCompat.getColor(this, R.color.fg_success_bg) to ContextCompat.getColor(this, R.color.fg_success)
            else -> ContextCompat.getColor(this, R.color.fg_surface_soft) to ContextCompat.getColor(this, R.color.fg_text_muted)
        }
    }

    private fun returnAction(action: String, patientId: Int) {
        setResult(
            RESULT_OK,
            Intent().putExtra("action", action).putExtra("patient_id", patientId)
        )
        finish()
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations && !isFinishing && !suppressChildLock && SecurePrefs.isAppLockEnabled(this)) {
            wasBackgroundedForLock = true
        }
    }

    override fun onResume() {
        super.onResume()
        suppressChildLock = false
        if (wasBackgroundedForLock && SecurePrefs.isAppLockEnabled(this)) {
            wasBackgroundedForLock = false
            SecurePrefs.markChildLockRequired()
            finish()
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        executor.shutdownNow()
    }
}
