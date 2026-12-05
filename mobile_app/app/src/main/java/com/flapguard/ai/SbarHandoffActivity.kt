package com.flapguard.ai

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.content.res.ColorStateList
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.LayoutInflater
import android.view.View
import android.view.WindowManager
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import org.json.JSONArray
import java.util.Locale
import java.util.concurrent.Executors

class SbarHandoffActivity : AppCompatActivity() {

    private val executor = Executors.newSingleThreadExecutor()
    private var wasBackgroundedForLock = false
    private var suppressChildLock = false
    private val mainHandler = Handler(Looper.getMainLooper())

    private lateinit var tvMeta: TextView
    private lateinit var tvKpiTotal: TextView
    private lateinit var tvKpiCrit: TextView
    private lateinit var tvKpiOverdue: TextView
    private lateinit var tvKpiAlerts: TextView
    private lateinit var tvEmpty: TextView
    private lateinit var llCards: LinearLayout
    private lateinit var btnRefresh: ImageButton
    private lateinit var progressBar: ProgressBar

    private var serverUrl: String = ""
    private var authToken: String = ""
    private var latestSbarText: String = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        SecurePrefs.applySavedTheme(this)
        super.onCreate(savedInstanceState)
        if (intent.getBooleanExtra("flag_secure", false)) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
        setContentView(R.layout.activity_sbar_handoff)

        serverUrl = intent.getStringExtra("server_url").orEmpty()
        authToken = intent.getStringExtra("auth_token").orEmpty()

        tvMeta = findViewById(R.id.tv_sbar_meta)
        tvKpiTotal = findViewById(R.id.tv_sbar_kpi_total)
        tvKpiCrit = findViewById(R.id.tv_sbar_kpi_crit)
        tvKpiOverdue = findViewById(R.id.tv_sbar_kpi_overdue)
        tvKpiAlerts = findViewById(R.id.tv_sbar_kpi_alerts)
        tvEmpty = findViewById(R.id.tv_sbar_empty)
        llCards = findViewById(R.id.ll_sbar_cards)
        btnRefresh = findViewById(R.id.btn_sbar_refresh)
        progressBar = findViewById(R.id.progress_sbar)

        findViewById<ImageButton>(R.id.btn_sbar_back).setOnClickListener { finish() }
        btnRefresh.setOnClickListener { fetchHandoff() }

        findViewById<MaterialButton>(R.id.btn_sbar_copy).setOnClickListener {
            if (latestSbarText.isBlank()) {
                Toast.makeText(this, "Handoff report still loading.", Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            val cm = getSystemService(CLIPBOARD_SERVICE) as ClipboardManager
            cm.setPrimaryClip(ClipData.newPlainText("FlapGuard SBAR Handoff", latestSbarText))
            Toast.makeText(this, "SBAR handoff copied to clipboard.", Toast.LENGTH_SHORT).show()
        }

        findViewById<MaterialButton>(R.id.btn_sbar_share).setOnClickListener {
            if (latestSbarText.isBlank()) {
                Toast.makeText(this, "Handoff report still loading.", Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            val share = Intent(Intent.ACTION_SEND).apply {
                type = "text/plain"
                putExtra(Intent.EXTRA_SUBJECT, "FlapGuard — Shift Handoff Report (SBAR)")
                putExtra(Intent.EXTRA_TEXT, latestSbarText)
            }
            suppressChildLock = true
            startActivity(Intent.createChooser(share, "Share Shift Handoff"))
        }

        fetchHandoff()
    }

    private fun fetchHandoff() {
        btnRefresh.visibility = View.INVISIBLE
        progressBar.visibility = View.VISIBLE
        executor.execute {
            val res = ApiClient.request(serverUrl, "/mobile/handoff", "GET", null, authToken)
            mainHandler.post {
                btnRefresh.visibility = View.VISIBLE
                progressBar.visibility = View.GONE
                if (!res.ok) {
                    tvMeta.text = "Unable to sync handoff"
                    tvEmpty.visibility = View.VISIBLE
                    tvEmpty.text = res.errorMessage
                    return@post
                }
                val h = res.json.optJSONObject("handoff") ?: res.json
                latestSbarText = h.optString("sbar_text", "")
                val genLocal = h.optString("generated_at_local", "")
                    .ifBlank { h.optString("generated_at_utc", "").substringBefore(" (") }
                val rawGenBy = h.optString("generated_by", "").trim()
                val genBy = if (rawGenBy.isNotEmpty() && rawGenBy == rawGenBy.uppercase(Locale.US) && rawGenBy.any { it.isLetter() }) {
                    rawGenBy.lowercase(Locale.US).split(Regex("\\s+")).joinToString(" ") { w ->
                        w.replaceFirstChar { c -> c.titlecase(Locale.US) }
                    }
                } else {
                    rawGenBy
                }
                val savedPhone = getSharedPreferences(ApiClient.PREFS_NAME, MODE_PRIVATE).getString("user_phone", "").orEmpty().trim()
                val baseMeta = if (genBy.isNotBlank()) "$genLocal  ·  $genBy" else genLocal
                if (savedPhone.isNotBlank()) {
                    tvMeta.text = "$baseMeta  ·  Call $savedPhone"
                    tvMeta.setOnClickListener {
                        suppressChildLock = true
                        startActivity(Intent(Intent.ACTION_DIAL, Uri.parse("tel:$savedPhone")))
                    }
                } else {
                    tvMeta.text = baseMeta
                    tvMeta.setOnClickListener(null)
                }

                tvKpiTotal.text = h.optInt("total_patients", 0).toString()
                tvKpiCrit.text = h.optInt("critical_high_count", 0).toString()
                tvKpiOverdue.text = h.optInt("overdue_count", 0).toString()
                tvKpiAlerts.text = h.optInt("active_alerts_count", 0).toString()

                val patients = h.optJSONArray("patients") ?: JSONArray()
                renderCards(patients)
            }
        }
    }

    private fun renderCards(patients: JSONArray) {
        llCards.removeAllViews()
        if (patients.length() == 0) {
            tvEmpty.visibility = View.VISIBLE
            tvEmpty.text = "No active postoperative flap patients enrolled."
            return
        }
        tvEmpty.visibility = View.GONE
        val inflater = LayoutInflater.from(this)
        val colNormal = ContextCompat.getColor(this, R.color.fg_text_primary)
        val colDanger = ContextCompat.getColor(this, R.color.fg_danger)
        val colWarning = ContextCompat.getColor(this, R.color.fg_warning)

        for (i in 0 until patients.length()) {
            val p = patients.getJSONObject(i)
            val cardView = inflater.inflate(R.layout.item_sbar_card, llCards, false)
            val card = cardView.findViewById<MaterialCardView>(R.id.card_sbar_patient)
            val tier = p.optString("tier", "Unassessed")
            val schedObj = p.optJSONObject("schedule")
            val schedLbl = formatScheduleLabel(schedObj?.optString("status_label").orEmpty())
            val overdue = schedObj?.optBoolean("overdue", false) ?: false
            val oodFlag = p.optBoolean("ood_flag", false)
            val pid = p.optInt("patient_id", -1)

            cardView.findViewById<TextView>(R.id.tv_sbar_rank).text = String.format(Locale.US, "%02d", i + 1)
            cardView.findViewById<TextView>(R.id.tv_sbar_name).text = p.optString("patient_name")
            cardView.findViewById<TextView>(R.id.tv_sbar_mrn).text = p.optString("mrn")

            val tvTier = cardView.findViewById<TextView>(R.id.tv_sbar_tier)
            tvTier.text = if (tier == "Low") "Healthy" else tier
            val (tBg, tFg) = when (tier) {
                "Critical" -> colDanger to ContextCompat.getColor(this, R.color.white)
                "High" -> colWarning to ContextCompat.getColor(this, R.color.white)
                "Moderate" -> ContextCompat.getColor(this, R.color.fg_info_bg) to ContextCompat.getColor(this, R.color.fg_info)
                "Low" -> ContextCompat.getColor(this, R.color.fg_success_bg) to ContextCompat.getColor(this, R.color.fg_success)
                else -> ContextCompat.getColor(this, R.color.fg_surface_soft) to ContextCompat.getColor(this, R.color.fg_text_muted)
            }
            tvTier.backgroundTintList = ColorStateList.valueOf(tBg)
            tvTier.setTextColor(tFg)

            val tvSched = cardView.findViewById<TextView>(R.id.tv_sbar_sched)
            if (schedLbl.isNotBlank()) {
                tvSched.visibility = View.VISIBLE
                tvSched.text = schedLbl
                tvSched.setTextColor(
                    ContextCompat.getColor(this, if (overdue) R.color.fg_danger else R.color.fg_success)
                )
            } else {
                tvSched.visibility = View.GONE
            }

            cardView.findViewById<TextView>(R.id.tv_sbar_ood).visibility = if (oodFlag) View.VISIBLE else View.GONE

            // Never display contradictory "Stable" on an OOD probe-artifact reading
            var situationTxt = p.optString("situation")
            if (oodFlag) {
                situationTxt = situationTxt
                    .replace(" · Stable · Verify Probe (OOD)", " · Unverified (Probe Check)")
                    .replace(" · Stable", " · Unverified (Probe Check)")
            }
            cardView.findViewById<TextView>(R.id.tv_sbar_s).text = situationTxt
            cardView.findViewById<TextView>(R.id.tv_sbar_b).text = p.optString("background")

            val vitals = p.optJSONObject("vitals")
            val llGrid = cardView.findViewById<LinearLayout>(R.id.ll_sbar_vitals_grid)
            val tvRel = cardView.findViewById<TextView>(R.id.tv_sbar_reliability)
            val tvA = cardView.findViewById<TextView>(R.id.tv_sbar_a)

            if (vitals != null) {
                llGrid.visibility = View.VISIBLE
                val dt = vitals.optDouble("temp_delta_c", 0.0)
                val sp = vitals.optDouble("spo2_pct", 0.0)
                val dp = vitals.optDouble("doppler_flow_cm_s", 0.0)
                val vis = vitals.optDouble("visual_perfusion_score", 0.0)

                val tvDt = cardView.findViewById<TextView>(R.id.tv_sbar_v_delta)
                tvDt.text = String.format(Locale.US, "%.1f°C", dt)
                tvDt.setTextColor(if (dt >= 1.8) colDanger else colNormal)

                val tvSp = cardView.findViewById<TextView>(R.id.tv_sbar_v_spo2)
                tvSp.text = String.format(Locale.US, "%.1f%%", sp)
                tvSp.setTextColor(if (sp < 90.0) colDanger else colNormal)

                val tvDp = cardView.findViewById<TextView>(R.id.tv_sbar_v_doppler)
                tvDp.text = String.format(Locale.US, "%.1f cm/s", dp)
                tvDp.setTextColor(if (dp < 12.0) colDanger else colNormal)

                val tvVis = cardView.findViewById<TextView>(R.id.tv_sbar_v_visual)
                tvVis.text = String.format(Locale.US, "%.0f/100", vis)
                tvVis.setTextColor(
                    when {
                        vis < 50.0 -> colDanger
                        vis < 70.0 -> colWarning
                        else -> colNormal
                    }
                )

                val conf = p.optString("confidence_label", "")
                if (conf.isNotBlank()) {
                    tvRel.visibility = View.VISIBLE
                    tvRel.text = "Reliability: $conf"
                    tvRel.setTextColor(
                        ContextCompat.getColor(this, if (oodFlag) R.color.fg_warning else R.color.fg_text_muted)
                    )
                } else {
                    tvRel.visibility = View.GONE
                }

                val exam = p.optString("bedside_exam", "")
                if (exam.isNotBlank()) {
                    tvA.visibility = View.VISIBLE
                    tvA.text = "Bedside Exam: $exam"
                } else {
                    tvA.visibility = View.GONE
                }
            } else {
                llGrid.visibility = View.GONE
                tvRel.visibility = View.GONE
                tvA.visibility = View.VISIBLE
                tvA.text = p.optString("assessment")
            }

            cardView.findViewById<TextView>(R.id.tv_sbar_r).text = p.optString("recommendation")

            val boxR = cardView.findViewById<LinearLayout>(R.id.box_sbar_r)
            val badgeR = cardView.findViewById<TextView>(R.id.tv_sbar_r_badge)
            val (rBg, rFg) = when {
                tier == "Critical" -> ContextCompat.getColor(this, R.color.fg_danger_bg) to colDanger
                tier == "High" || overdue || oodFlag -> ContextCompat.getColor(this, R.color.fg_warning_bg) to colWarning
                else -> ContextCompat.getColor(this, R.color.fg_success_bg) to ContextCompat.getColor(this, R.color.fg_success)
            }
            boxR.backgroundTintList = ColorStateList.valueOf(rBg)
            badgeR.setTextColor(rFg)

            card.setOnClickListener {
                if (pid > 0) {
                    setResult(RESULT_OK, Intent().putExtra("open_patient_id", pid))
                    finish()
                }
            }
            llCards.addView(cardView)
        }
    }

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
