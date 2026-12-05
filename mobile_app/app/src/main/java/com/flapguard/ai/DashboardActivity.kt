package com.flapguard.ai

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.graphics.Typeface
import android.graphics.Paint
import android.graphics.Canvas
import android.graphics.Bitmap
import android.content.IntentFilter
import android.content.BroadcastReceiver
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.EditText
import android.text.TextWatcher
import android.text.Editable
import android.os.Handler
import android.os.Looper
import android.app.KeyguardManager
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.CancellationSignal
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.ArrayAdapter
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.Spinner
import android.widget.TextView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.bottomnavigation.BottomNavigationView
import com.google.android.material.bottomsheet.BottomSheetBehavior
import com.google.android.material.bottomsheet.BottomSheetDialog
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.chip.Chip
import com.google.android.material.chip.ChipGroup
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.floatingactionbutton.ExtendedFloatingActionButton
import com.google.android.material.materialswitch.MaterialSwitch
import com.google.android.material.snackbar.Snackbar
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

class DashboardActivity : AppCompatActivity() {

    private val executor = Executors.newFixedThreadPool(4)
    private val mainHandler = Handler(Looper.getMainLooper())
    private val alertPollInFlight = AtomicBoolean(false)
    private val syncCounter = AtomicInteger(0)

    private lateinit var authToken: String
    private var userName: String = "Clinician"
    private var userRole: String = "Surgeon"
    private var userEmail: String = ""
    private var userPhotoDataUri: String = ""

    private val patientsList = mutableListOf<PatientItem>()
    private val currentAlerts = mutableListOf<AlertItem>()
    private var selectedPatientIndex: Int = 0
    private var unackCount: Int = 0
    private val notifiedAlertIds = mutableSetOf<Int>()
    private var lastAlertsSignature = ""
    private var pendingFlapCameraUri: Uri? = null
    private var pendingProfileCameraUri: Uri? = null

    private lateinit var offlineQueueDb: OfflineQueueDb
    private var controlSkinBase64: String? = null
    private lateinit var cardOfflineQueue: MaterialCardView
    private lateinit var tvOfflineQueueText: TextView
    private lateinit var tvControlSkinStatus: TextView
    private lateinit var btnPickControlSkin: MaterialButton
    private lateinit var switchBgMonitor: MaterialSwitch
    private lateinit var switchScreenPrivacy: MaterialSwitch
    private lateinit var switchAppLock: MaterialSwitch
    private var appLockOverlay: LinearLayout? = null
    private var isAppLocked = false
    private var needsReauthOnReturn = false
    private var suppressNextAppLock = false
    private var pendingEnableAppLock = false
    private var ignoreAppLockSwitchChange = false
    private var isUnlockPromptInFlight = false
    private var unlockCancelSignal: CancellationSignal? = null
    private var lastSubmitClickMs = 0L
    private var userPhone = ""
    private lateinit var tvOnCallPhoneSub: TextView

    private val deviceCredentialLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        suppressNextAppLock = false
        isUnlockPromptInFlight = false
        if (result.resultCode == RESULT_OK) {
            onAppUnlocked()
        } else {
            onAppUnlockFailedOrCancelled(null)
        }
    }

    private var scannedRedness = 0.14
    private var scannedCyanosis = 0.03
    private var scannedPallor = 0.42

    private lateinit var rootView: View
    private lateinit var tvToolbarTitle: TextView
    private lateinit var btnAckAll: MaterialButton
    private lateinit var btnWardHandoff: MaterialButton
    private lateinit var btnWardAdd: ImageButton
    private lateinit var layoutExamFields: LinearLayout
    private lateinit var tvToggleExamLabel: TextView
    private lateinit var tvExamBadge: TextView
    private lateinit var ivExamChevron: ImageView
    private lateinit var segCapRefill: LinearLayout
    private lateinit var segTurgor: LinearLayout
    private lateinit var segPinprick: LinearLayout
    private lateinit var segDopplerQual: LinearLayout
    private val examSelection = mutableMapOf<String, String>()
    private val examSegmentRenderers = mutableListOf<() -> Unit>()
    private lateinit var layoutRefreshContainer: FrameLayout
    private lateinit var btnRefreshAll: ImageButton
    private lateinit var progressSync: ProgressBar
    private lateinit var bottomNav: BottomNavigationView

    // Tab containers
    private lateinit var sectionWard: FrameLayout
    private lateinit var sectionAssess: LinearLayout
    private lateinit var scrollAssess: ScrollView
    private lateinit var sectionAlerts: LinearLayout
    private lateinit var sectionProfile: ScrollView

    // Ward views
    private lateinit var cardWardAlertPill: MaterialCardView
    private lateinit var tvWardAlertText: TextView
    private lateinit var cardEmptyWard: MaterialCardView
    private lateinit var rvPatients: RecyclerView
    private lateinit var patientAdapter: PatientAdapter
    private lateinit var etWardSearch: EditText
    private lateinit var btnClearWardSearch: ImageButton
    private lateinit var tvWardFilterEmpty: TextView
    private lateinit var chipFilterAll: TextView
    private lateinit var chipFilterCritical: TextView
    private lateinit var chipFilterOverdue: TextView
    private lateinit var chipFilterHealthy: TextView
    private var wardSearchQuery: String = ""
    private var wardFilterMode: String = "ALL"
    private var activeTabId: Int = R.id.nav_ward

    private val patientChartLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode == RESULT_OK && result.data != null) {
            val action = result.data!!.getStringExtra("action").orEmpty()
            val pid = result.data!!.getIntExtra("patient_id", -1)
            val match = patientsList.firstOrNull { it.id == pid } ?: return@registerForActivityResult
            when (action) {
                "assess" -> openAssessForPatient(match)
                "archive" -> confirmDeletePatient(match)
                "outcome" -> {
                    val idx = patientsList.indexOfFirst { it.id == match.id }
                    if (idx >= 0) {
                        selectedPatientIndex = idx
                        refreshSelectedPatientLabel()
                    }
                    showLogOutcomeSheet()
                }
            }
        }
    }

    private val sbarHandoffLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode == RESULT_OK && result.data != null) {
            val pid = result.data!!.getIntExtra("open_patient_id", -1)
            val match = patientsList.firstOrNull { it.id == pid }
            if (match != null) {
                showPatientDetailSheet(match)
            }
        }
    }

    // Assess views
    private lateinit var cardSelectPatient: MaterialCardView
    private lateinit var tvSelectedAvatar: TextView
    private lateinit var tvSelectedPatient: TextView
    private lateinit var layoutPreviewFrame: FrameLayout
    private lateinit var ivFlapPreview: ImageView
    private lateinit var tvVisionResult: TextView
    private lateinit var tvSelectedPatientSub: TextView
    private lateinit var tileIrTemp: LinearLayout
    private lateinit var tileCtrlTemp: LinearLayout
    private lateinit var tileSpo2: LinearLayout
    private lateinit var tileDoppler: LinearLayout
    private lateinit var tvHintIrTemp: TextView
    private lateinit var tvHintCtrlTemp: TextView
    private lateinit var tvHintSpo2: TextView
    private lateinit var tvHintDoppler: TextView
    private lateinit var etIrTemp: EditText
    private lateinit var etCtrlTemp: EditText
    private lateinit var etSpo2: EditText
    private lateinit var etDoppler: EditText
    private lateinit var etHours: EditText
    private lateinit var tvLiveDeltaPreview: TextView
    private lateinit var tabAlertsActive: TextView
    private lateinit var tabAlertsHistory: TextView
    private lateinit var tvEmptyAlertsText: TextView
    private lateinit var btnEmptyViewHistory: MaterialButton
    private lateinit var tvActiveThemeLabel: TextView
    private var alertTabMode: String = "ACTIVE"
    private lateinit var cardPredictionResult: MaterialCardView
    private lateinit var tvPredictionTitle: TextView
    private lateinit var tvPredictionResult: TextView

    // Alerts views
    private lateinit var tvAlertsSummary: TextView
    private lateinit var cardEmptyAlerts: MaterialCardView
    private lateinit var rvAlerts: RecyclerView
    private lateinit var alertAdapter: AlertAdapter

    // Profile views
    private lateinit var tvProfileInitials: TextView
    private lateinit var ivProfilePhoto: ImageView
    private lateinit var tvProfileName: TextView
    private lateinit var tvProfileEmail: TextView
    private lateinit var tvProfileRole: TextView
    private lateinit var tvActiveServerLabel: TextView
    private lateinit var tvProfileModelBasis: TextView

    private var receiverRegistered = false
    private val alertsUpdatedReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            lastAlertsSignature = ""
            fetchAlerts(silent = false)
            fetchPatients()
        }
    }

    private val pollRunnable = object : Runnable {
        override fun run() {
            fetchAlerts(silent = true)
            mainHandler.postDelayed(this, 15_000L)
        }
    }

    private val flapCameraLauncher = registerForActivityResult(
        ActivityResultContracts.TakePicture()
    ) { success: Boolean ->
        val uri = pendingFlapCameraUri
        if (success && uri != null) analyzeFlapImageUri(uri)
    }

    private val flapGalleryLauncher = registerForActivityResult(
        ActivityResultContracts.GetContent()
    ) { uri: Uri? ->
        if (uri != null) analyzeFlapImageUri(uri)
    }

    private val profileCameraLauncher = registerForActivityResult(
        ActivityResultContracts.TakePicture()
    ) { success: Boolean ->
        val uri = pendingProfileCameraUri
        if (success && uri != null) uploadProfilePhotoUri(uri)
    }

    private val controlSkinGalleryLauncher = registerForActivityResult(
        ActivityResultContracts.GetContent()
    ) { uri: Uri? ->
        if (uri != null) loadControlSkinReference(uri)
    }

    private val profileGalleryLauncher = registerForActivityResult(
        ActivityResultContracts.GetContent()
    ) { uri: Uri? ->
        if (uri != null) uploadProfilePhotoUri(uri)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        SecurePrefs.applySavedTheme(this)
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_dashboard)

        val prefs = getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE)
        authToken = SecurePrefs.getAuthToken(this)
        userName = prefs.getString("user_name", "Clinician") ?: "Clinician"
        userRole = prefs.getString("user_role", "Surgeon") ?: "Surgeon"
        userEmail = prefs.getString("user_email", "") ?: ""
        userPhotoDataUri = prefs.getString("user_photo", "") ?: ""

        if (authToken.isBlank()) {
            logoutToLogin()
            return
        }

        offlineQueueDb = OfflineQueueDb(this)
        applyScreenPrivacyFlag()
        // App lock triggers once window is attached below
        NotificationHelper.ensureChannels(this)
        AlertJobService.schedule(this)
        if (AlertMonitorService.isEnabled(this)) AlertMonitorService.start(this)
        requestNotificationPermissionIfNeeded()
        bindViews()
        setupAdapters()
        setupNavigation()
        setupActions()
        populateProfileHeader()
        updateServerModeLabel()
        userPhone = prefs.getString("user_phone", "").orEmpty()
        tvOnCallPhoneSub.text = userPhone.ifBlank { "Add callback number for SBAR handoff" }
        if (SecurePrefs.isAppLockEnabled(this)) {
            showAppLockOverlay()
        }

        ContextCompat.registerReceiver(
            this,
            alertsUpdatedReceiver,
            IntentFilter(AlertActionReceiver.ACTION_ALERTS_UPDATED),
            ContextCompat.RECEIVER_NOT_EXPORTED
        )
        receiverRegistered = true

        syncActiveTabUi(bottomNav.selectedItemId, triggerFetch = false)
        bottomNav.post { syncActiveTabUi(bottomNav.selectedItemId, triggerFetch = false) }
        syncAll()
        handleNotificationIntent(intent)
    }

    override fun onRestoreInstanceState(savedInstanceState: Bundle) {
        super.onRestoreInstanceState(savedInstanceState)
        bottomNav.post { syncActiveTabUi(bottomNav.selectedItemId, triggerFetch = false) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleNotificationIntent(intent)
    }

    private fun handleNotificationIntent(intent: Intent?) {
        if (intent?.getStringExtra("open_tab") == "alerts") {
            intent.removeExtra("open_tab")
            bottomNav.selectedItemId = R.id.nav_alerts
            lastAlertsSignature = ""
            fetchAlerts(silent = false)
        }
    }

    override fun onResume() {
        super.onResume()
        mainHandler.postDelayed(pollRunnable, 15_000L)
    }

    override fun onPause() {
        super.onPause()
        mainHandler.removeCallbacks(pollRunnable)
    }

    override fun onStart() {
        super.onStart()
        if (SecurePrefs.consumeChildLockRequired()) {
            suppressNextAppLock = false
            needsReauthOnReturn = true
        }
        if (suppressNextAppLock) {
            suppressNextAppLock = false
            return
        }
        if (SecurePrefs.isAppLockEnabled(this) && (needsReauthOnReturn || isAppLocked)) {
            showAppLockOverlay()
            if (!isUnlockPromptInFlight) {
                window.decorView.post {
                    if ((needsReauthOnReturn || isAppLocked) && !isUnlockPromptInFlight && !isFinishing) {
                        promptDeviceUnlock()
                    }
                }
            }
        }
    }

    override fun onStop() {
        super.onStop()
        try {
            unlockCancelSignal?.cancel()
        } catch (_: Exception) {
        }
        unlockCancelSignal = null
        isUnlockPromptInFlight = false
        if (SecurePrefs.isAppLockEnabled(this) && !suppressNextAppLock) {
            needsReauthOnReturn = true
            showAppLockOverlay()
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        mainHandler.removeCallbacks(pollRunnable)
        if (receiverRegistered) {
            try {
                unregisterReceiver(alertsUpdatedReceiver)
            } catch (_: Exception) {
            }
            receiverRegistered = false
        }
        executor.shutdownNow()
    }

    private fun serverUrl(): String = ApiClient.getServerUrl(this)

    private fun beginSync() {
        if (syncCounter.incrementAndGet() > 0) {
            mainHandler.post {
                btnRefreshAll.visibility = View.GONE
                progressSync.visibility = View.VISIBLE
            }
        }
    }

    private fun endSync() {
        if (syncCounter.decrementAndGet() <= 0) {
            syncCounter.set(0)
            mainHandler.post {
                progressSync.visibility = View.GONE
                btnRefreshAll.visibility = View.VISIBLE
            }
        }
    }

    private fun bindViews() {
        rootView = findViewById(R.id.dashboard_root)
        tvToolbarTitle = findViewById(R.id.tv_toolbar_title)
        btnAckAll = findViewById(R.id.btn_ack_all)
        btnWardHandoff = findViewById(R.id.btn_ward_handoff)
        btnWardAdd = findViewById(R.id.btn_ward_add)
        layoutExamFields = findViewById(R.id.layout_exam_fields)
        tvToggleExamLabel = findViewById(R.id.tv_toggle_exam_label)
        tvExamBadge = findViewById(R.id.tv_exam_badge)
        ivExamChevron = findViewById(R.id.iv_exam_chevron)
        segCapRefill = findViewById(R.id.seg_cap_refill)
        segTurgor = findViewById(R.id.seg_turgor)
        segPinprick = findViewById(R.id.seg_pinprick)
        segDopplerQual = findViewById(R.id.seg_doppler_qual)
        layoutRefreshContainer = findViewById(R.id.layout_refresh_container)
        btnRefreshAll = findViewById(R.id.btn_refresh_all)
        progressSync = findViewById(R.id.progress_sync)
        bottomNav = findViewById(R.id.bottom_nav)

        sectionWard = findViewById(R.id.section_ward)
        sectionAssess = findViewById(R.id.section_assess)
        scrollAssess = findViewById(R.id.scroll_assess)
        sectionAlerts = findViewById(R.id.section_alerts)
        sectionProfile = findViewById(R.id.section_profile)

        cardOfflineQueue = findViewById(R.id.card_offline_queue)
        tvOfflineQueueText = findViewById(R.id.tv_offline_queue_text)
        tvControlSkinStatus = findViewById(R.id.tv_control_skin_status)
        btnPickControlSkin = findViewById(R.id.btn_pick_control_skin)
        switchBgMonitor = findViewById(R.id.switch_bg_monitor)
        switchScreenPrivacy = findViewById(R.id.switch_screen_privacy)
        switchAppLock = findViewById(R.id.switch_app_lock)
        cardWardAlertPill = findViewById(R.id.card_ward_alert_pill)
        tvWardAlertText = findViewById(R.id.tv_ward_alert_text)
        cardEmptyWard = findViewById(R.id.card_empty_ward)
        rvPatients = findViewById(R.id.rv_patients)
        etWardSearch = findViewById(R.id.et_ward_search)
        btnClearWardSearch = findViewById(R.id.btn_clear_ward_search)
        tvWardFilterEmpty = findViewById(R.id.tv_ward_filter_empty)
        chipFilterAll = findViewById(R.id.chip_filter_all)
        chipFilterCritical = findViewById(R.id.chip_filter_critical)
        chipFilterOverdue = findViewById(R.id.chip_filter_overdue)
        chipFilterHealthy = findViewById(R.id.chip_filter_healthy)

        cardSelectPatient = findViewById(R.id.card_select_patient)
        tvSelectedAvatar = findViewById(R.id.tv_selected_avatar)
        tvSelectedPatient = findViewById(R.id.tv_selected_patient)
        layoutPreviewFrame = findViewById(R.id.layout_preview_frame)
        ivFlapPreview = findViewById(R.id.iv_flap_preview)
        tvVisionResult = findViewById(R.id.tv_vision_result)
        tvSelectedPatientSub = findViewById(R.id.tv_selected_patient_sub)
        tileIrTemp = findViewById(R.id.tile_ir_temp)
        tileCtrlTemp = findViewById(R.id.tile_ctrl_temp)
        tileSpo2 = findViewById(R.id.tile_spo2)
        tileDoppler = findViewById(R.id.tile_doppler)
        tvHintIrTemp = findViewById(R.id.tv_hint_ir_temp)
        tvHintCtrlTemp = findViewById(R.id.tv_hint_ctrl_temp)
        tvHintSpo2 = findViewById(R.id.tv_hint_spo2)
        tvHintDoppler = findViewById(R.id.tv_hint_doppler)
        tvLiveDeltaPreview = findViewById(R.id.tv_live_delta_preview)
        tabAlertsActive = findViewById(R.id.tab_alerts_active)
        tabAlertsHistory = findViewById(R.id.tab_alerts_history)
        tvEmptyAlertsText = findViewById(R.id.tv_empty_alerts_text)
        btnEmptyViewHistory = findViewById(R.id.btn_empty_view_history)
        tvActiveThemeLabel = findViewById(R.id.tv_active_theme_label)
        etIrTemp = findViewById(R.id.et_ir_temp)
        etCtrlTemp = findViewById(R.id.et_ctrl_temp)
        etSpo2 = findViewById(R.id.et_spo2)
        etDoppler = findViewById(R.id.et_doppler)
        etHours = findViewById(R.id.et_hours)
        cardPredictionResult = findViewById(R.id.card_prediction_result)
        tvPredictionTitle = findViewById(R.id.tv_prediction_title)
        tvPredictionResult = findViewById(R.id.tv_prediction_result)

        tvAlertsSummary = findViewById(R.id.tv_alerts_summary)
        cardEmptyAlerts = findViewById(R.id.card_empty_alerts)
        rvAlerts = findViewById(R.id.rv_alerts)

        tvProfileInitials = findViewById(R.id.tv_profile_initials)
        ivProfilePhoto = findViewById(R.id.iv_profile_photo)
        tvProfileName = findViewById(R.id.tv_profile_name)
        tvProfileEmail = findViewById(R.id.tv_profile_email)
        tvProfileRole = findViewById(R.id.tv_profile_role)
        tvActiveServerLabel = findViewById(R.id.tv_active_server_label)
        tvProfileModelBasis = findViewById(R.id.tv_profile_model_basis)
        tvOnCallPhoneSub = findViewById(R.id.tv_oncall_phone_sub)
    }

    private fun setupAdapters() {
        patientAdapter = PatientAdapter(
            onCardClick = { patient -> showPatientDetailSheet(patient) },
            onAssessClick = { patient -> openAssessForPatient(patient) }
        )
        rvPatients.layoutManager = LinearLayoutManager(this)
        rvPatients.adapter = patientAdapter

        alertAdapter = AlertAdapter(
            onAcknowledge = { alert -> acknowledgeAlert(alert.id) },
            onCardClick = { alert -> openPatientFromAlert(alert) }
        )
        rvAlerts.layoutManager = LinearLayoutManager(this)
        rvAlerts.adapter = alertAdapter
    }

    private fun updateAckAllVisibility(tabId: Int = activeTabId) {
        val onWard = tabId == R.id.nav_ward
        val onAlerts = tabId == R.id.nav_alerts
        btnAckAll.visibility = if (onAlerts && unackCount > 0) View.VISIBLE else View.GONE
        btnWardHandoff.visibility = if (onWard) View.VISIBLE else View.GONE
        btnWardAdd.visibility = if (onWard) View.VISIBLE else View.GONE
        layoutRefreshContainer.visibility = if (onWard || onAlerts) View.VISIBLE else View.GONE
    }

    private fun syncActiveTabUi(tabId: Int, triggerFetch: Boolean) {
        val activeTab = if (tabId in setOf(R.id.nav_ward, R.id.nav_assess, R.id.nav_alerts, R.id.nav_profile)) {
            tabId
        } else {
            R.id.nav_ward
        }
        activeTabId = activeTab
        sectionWard.visibility = if (activeTab == R.id.nav_ward) View.VISIBLE else View.GONE
        sectionAssess.visibility = if (activeTab == R.id.nav_assess) View.VISIBLE else View.GONE
        sectionAlerts.visibility = if (activeTab == R.id.nav_alerts) View.VISIBLE else View.GONE
        sectionProfile.visibility = if (activeTab == R.id.nav_profile) View.VISIBLE else View.GONE

        when (activeTab) {
            R.id.nav_ward -> {
                tvToolbarTitle.text = "Ward"
                if (triggerFetch) fetchPatients()
            }
            R.id.nav_assess -> {
                tvToolbarTitle.text = "Assess"
                scrollAssess.post { scrollAssess.scrollTo(0, 0) }
            }
            R.id.nav_alerts -> {
                tvToolbarTitle.text = "Alerts"
                if (triggerFetch) fetchAlerts(silent = false)
            }
            R.id.nav_profile -> {
                tvToolbarTitle.text = "Profile"
                sectionProfile.post { sectionProfile.scrollTo(0, 0) }
                if (triggerFetch) fetchProfileStats()
            }
        }
        updateAckAllVisibility(activeTab)
    }

    private fun setupNavigation() {
        bottomNav.setOnItemSelectedListener { item ->
            syncActiveTabUi(item.itemId, triggerFetch = true)
            true
        }
    }

    private fun setupActions() {
        btnRefreshAll.setOnClickListener { syncAll() }
        btnAckAll.setOnClickListener { acknowledgeAllAlerts() }

        cardWardAlertPill.setOnClickListener {
            bottomNav.selectedItemId = R.id.nav_alerts
        }

        btnWardAdd.setOnClickListener {
            showAddPatientSheet()
        }

        cardSelectPatient.setOnClickListener { showPatientPickerDialog() }
        tileIrTemp.setOnClickListener { etIrTemp.requestFocus() }
        tileCtrlTemp.setOnClickListener { etCtrlTemp.requestFocus() }
        tileSpo2.setOnClickListener { etSpo2.requestFocus() }
        tileDoppler.setOnClickListener { etDoppler.requestFocus() }
        scrollAssess.setOnScrollChangeListener { _, _, scrollY, _, oldScrollY ->
            if (kotlin.math.abs(scrollY - oldScrollY) > 12) {
                currentFocus?.clearFocus()
            }
        }

        findViewById<MaterialButton>(R.id.btn_open_camera).setOnClickListener { launchFlapCamera() }
        findViewById<MaterialButton>(R.id.btn_pick_gallery).setOnClickListener { suppressNextAppLock = true; flapGalleryLauncher.launch("image/*") }
        cardOfflineQueue.setOnClickListener { flushOfflineQueue(showFeedback = true) }
        btnPickControlSkin.setOnClickListener {
            if (controlSkinBase64 != null) {
                controlSkinBase64 = null
                tvControlSkinStatus.text = "Patient's healthy cheek/neck skin — cancels room light & skin-tone bias"
                btnPickControlSkin.text = "+ Add Skin"
                showNotice("Control skin reference cleared.")
            } else {
                suppressNextAppLock = true; controlSkinGalleryLauncher.launch("image/*")
            }
        }
        switchBgMonitor.isChecked = AlertMonitorService.isEnabled(this)
        switchBgMonitor.setOnCheckedChangeListener { _, isChecked ->
            AlertMonitorService.setEnabled(this, isChecked)
            showNotice(if (isChecked) "Alerts will keep checking while phone is locked." else "Lock-screen alert checks paused.")
        }
        switchScreenPrivacy.isChecked = SecurePrefs.isScreenPrivacyEnabled(this)
        switchScreenPrivacy.setOnCheckedChangeListener { _, isChecked ->
            SecurePrefs.setScreenPrivacyEnabled(this, isChecked)
            applyScreenPrivacyFlag()
            showNotice(if (isChecked) "Screenshots and app previews blocked." else "Screen privacy lock turned off.")
        }
        switchAppLock.isChecked = SecurePrefs.isAppLockEnabled(this)
        switchAppLock.setOnCheckedChangeListener { _, isChecked ->
            if (ignoreAppLockSwitchChange) return@setOnCheckedChangeListener
            if (isChecked) {
                if (!isDeviceLockAvailable()) {
                    ignoreAppLockSwitchChange = true
                    switchAppLock.isChecked = false
                    ignoreAppLockSwitchChange = false
                    showNotice("Set up a phone PIN, pattern, or fingerprint in Android Settings first.")
                    return@setOnCheckedChangeListener
                }
                pendingEnableAppLock = true
                promptDeviceUnlock()
            } else {
                pendingEnableAppLock = false
                SecurePrefs.setAppLockEnabled(this, false)
                hideAppLockOverlay()
                showNotice("App unlock lock turned off.")
            }
        }
        findViewById<LinearLayout>(R.id.row_sign_out_all).setOnClickListener {
            confirmSignOutOtherDevices()
        }
        btnWardHandoff.setOnClickListener { showSbarHandoffSheet() }
        setupWardTriageControls()
        setupPhase2Controls()
        findViewById<LinearLayout>(R.id.row_toggle_exam).setOnClickListener {
            val expand = layoutExamFields.visibility != View.VISIBLE
            layoutExamFields.visibility = if (expand) View.VISIBLE else View.GONE
            updateExamToggleBadge()
        }
        findViewById<LinearLayout>(R.id.row_delete_account).setOnClickListener {
            showDeleteAccountSheet()
        }
        findViewById<MaterialButton>(R.id.btn_submit_reading).setOnClickListener {
            val nowMs = android.os.SystemClock.elapsedRealtime()
            if (nowMs - lastSubmitClickMs < 2500L) return@setOnClickListener
            lastSubmitClickMs = nowMs
            submitSensorReading()
        }
        findViewById<LinearLayout>(R.id.row_oncall_phone).setOnClickListener {
            showOnCallPhoneDialog()
        }
        tvProfileModelBasis.setOnClickListener {
            showPoliciesDialog()
        }

        findViewById<LinearLayout>(R.id.row_open_simulator).setOnClickListener {
            showSimulatorSheet()
        }

        findViewById<FrameLayout>(R.id.btn_edit_profile_photo).setOnClickListener {
            showProfilePhotoOptions()
        }
        findViewById<LinearLayout>(R.id.row_demo_data).setOnClickListener {
            showWardDataSheet()
        }
        findViewById<LinearLayout>(R.id.btn_change_password).setOnClickListener {
            showChangePasswordSheet()
        }
        findViewById<LinearLayout>(R.id.row_connection_mode).setOnClickListener {
            showConnectionModeSheet()
        }
        findViewById<MaterialCardView>(R.id.btn_logout).setOnClickListener {
            logoutToLogin()
        }
    }

    private fun initialsOf(name: String): String {
        val parts = name.trim().split(Regex("\\s+")).filter { it.isNotBlank() }
        return when {
            parts.size >= 2 -> "${parts[0].first()}${parts[1].first()}"
            parts.size == 1 -> parts[0].take(2)
            else -> "FG"
        }.uppercase(Locale.US)
    }

    private fun populateProfileHeader() {
        tvProfileName.text = formatDisplayName(userName)
        if (::tvOnCallPhoneSub.isInitialized) {
            tvOnCallPhoneSub.text = userPhone.ifBlank { "Add callback number for SBAR handoff" }
        }
        tvProfileRole.text = userRole
        tvProfileEmail.text = userEmail.ifBlank { "Signed-in clinician" }
        tvProfileInitials.text = initialsOf(userName)

        val bmp = ImageUtils.decodeDataUriBitmap(userPhotoDataUri)
        if (bmp != null) {
            ivProfilePhoto.setImageBitmap(bmp)
            ivProfilePhoto.visibility = View.VISIBLE
            tvProfileInitials.visibility = View.GONE
        } else {
            ivProfilePhoto.setImageDrawable(null)
            ivProfilePhoto.visibility = View.GONE
            tvProfileInitials.visibility = View.VISIBLE
        }
    }

    private fun updateServerModeLabel() {
        tvActiveServerLabel.text = if (ApiClient.isLocalUsbMode(this)) {
            "Local USB Viva Mode"
        } else {
            "Live Cloud"
        }
    }

    private fun showNotice(msg: String) {
        Snackbar.make(rootView, msg, Snackbar.LENGTH_SHORT)
            .setAnchorView(bottomNav)
            .show()
    }

    private fun syncAll() {
        updateOfflineQueueBadge()
        flushOfflineQueue(showFeedback = false)
        fetchPatients()
        fetchAlerts(silent = false)
        fetchProfileStats()
    }

    private fun updateOfflineQueueBadge() {
        val pending = if (::offlineQueueDb.isInitialized) offlineQueueDb.count() else 0
        mainHandler.post {
            if (pending > 0) {
                cardOfflineQueue.visibility = View.VISIBLE
                tvOfflineQueueText.text = "$pending offline reading(s) queued — tap to sync now"
            } else {
                cardOfflineQueue.visibility = View.GONE
            }
        }
    }

    private fun flushOfflineQueue(showFeedback: Boolean) {
        if (!::offlineQueueDb.isInitialized || offlineQueueDb.count() == 0) return
        executor.execute {
            val (synced, remaining) = offlineQueueDb.flushAll(serverUrl(), authToken)
            updateOfflineQueueBadge()
            if (synced > 0) {
                mainHandler.post {
                    showNotice("Auto-synced $synced queued offline reading(s).")
                    fetchPatients()
                    fetchAlerts(silent = false)
                }
            } else if (showFeedback && remaining > 0) {
                mainHandler.post { showNotice("Still offline — $remaining reading(s) safely queued.") }
            }
        }
    }

    private fun loadControlSkinReference(uri: Uri) {
        executor.execute {
            val bmp = ImageUtils.decodeScaledRotatedBitmap(this, uri, 480)
            if (bmp == null) {
                mainHandler.post { showNotice("Could not load control skin photo.") }
                return@execute
            }
            controlSkinBase64 = ImageUtils.toBase64Jpeg(bmp, 85)
            mainHandler.post {
                tvControlSkinStatus.text = "Normal skin reference attached · Lighting balanced"
                btnPickControlSkin.text = "Remove"
                showNotice("Control skin reference ready for paired scan.")
            }
        }
    }

    private fun handleUnauthorized(statusCode: Int): Boolean {
        if (statusCode == 401) {
            logoutToLogin()
            return true
        }
        return false
    }

    private fun logoutToLogin() {
        val tokenToRevoke = if (::authToken.isInitialized) authToken else SecurePrefs.getAuthToken(this)
        val urlToNotify = serverUrl()
        if (tokenToRevoke.isNotBlank()) {
            Thread {
                try {
                    ApiClient.request(urlToNotify, "/mobile/logout", "POST", JSONObject(), tokenToRevoke)
                } catch (_: Exception) {
                }
            }.start()
        }
        AlertMonitorService.setEnabled(this, false)
        AlertJobService.cancel(this)
        NotificationHelper.clearNotifiedHistory(this)
        SecurePrefs.clearAuthToken(this)
        getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE).edit()
            .remove("user_photo")
            .apply()
        startActivity(Intent(this, MainActivity::class.java))
        finish()
    }

    private fun fetchPatients() {
        beginSync()
        executor.execute {
            val res = ApiClient.request(serverUrl(), "/mobile/patients", "GET", null, authToken)
            endSync()
            mainHandler.post {
                if (!res.ok) {
                    if (!handleUnauthorized(res.statusCode)) {
                        showNotice("Ward sync: ${res.errorMessage}")
                    }
                    return@post
                }
                val arr = res.json.optJSONArray("patients") ?: JSONArray()
                parseAndRenderPatients(arr)
            }
        }
    }

    private fun parseAndRenderPatients(arr: JSONArray) {
        val prevId = selectedPatient()?.id
        patientsList.clear()
        var critical = 0
        var highMod = 0

        for (i in 0 until arr.length()) {
            val p = arr.getJSONObject(i)
            val latest = p.optJSONObject("latest_reading")
            val tier = latest?.optString("risk_tier") ?: "Unassessed"
            if (tier == "Critical") critical++
            if (tier == "High" || tier == "Moderate") highMod++

            patientsList.add(
                PatientItem(
                    id = p.getInt("id"),
                    mrn = p.optString("mrn"),
                    fullName = p.optString("full_name"),
                    age = p.optInt("age", 0),
                    flapType = p.optString("flap_type"),
                    surgerySite = p.optString("surgery_site"),
                    hoursPostOp = p.optDouble("hours_post_op", 0.0),
                    riskTier = tier,
                    predictedClass = latest?.optString("predicted_class") ?: "Unassessed",
                    riskScorePct = latest?.optDouble("risk_score_pct", 0.0) ?: 0.0,
                    tempDeltaC = if (latest != null) latest.optDouble("temp_delta_c") else null,
                    spo2Pct = if (latest != null) latest.optDouble("spo2_pct") else null,
                    dopplerCmS = if (latest != null) latest.optDouble("doppler_flow_cm_s") else null,
                    visualScore = if (latest != null) latest.optDouble("visual_perfusion_score") else null,
                    alertMessage = latest?.optString("alert_message").orEmpty(),
                    trendStatus = latest?.optString("trend_status", "Baseline Established") ?: "Baseline Established",
                    confidenceLabel = latest?.optString("confidence_label", "High") ?: "High",
                    oodFlag = latest?.optBoolean("ood_flag", false) ?: false,
                    checkScheduleLabel = p.optJSONObject("check_schedule")?.optString("status_label").orEmpty(),
                    checkOverdue = p.optJSONObject("check_schedule")?.optBoolean("overdue", false) ?: false,
                    bedsideExamSummary = latest?.optString("bedside_exam_summary").orEmpty()
                )
            )
        }

        val critHighCount = patientsList.count { it.riskTier == "Critical" || it.riskTier == "High" }
        val overdueCount = patientsList.count { it.checkOverdue }
        val healthyCount = patientsList.count { it.riskTier == "Low" }
        chipFilterAll.text = "All ${patientsList.size}"
        chipFilterCritical.text = "Critical $critHighCount"
        chipFilterOverdue.text = "Overdue $overdueCount"
        chipFilterHealthy.text = "Healthy $healthyCount"

        applyWardFilter()

        val restoredIdx = if (prevId != null) patientsList.indexOfFirst { it.id == prevId } else -1
        selectedPatientIndex = if (restoredIdx >= 0) restoredIdx else 0
        refreshSelectedPatientLabel()
    }

    private fun setupWardTriageControls() {
        etWardSearch.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                wardSearchQuery = s?.toString()?.trim().orEmpty()
                btnClearWardSearch.visibility = if (wardSearchQuery.isNotEmpty()) View.VISIBLE else View.GONE
                applyWardFilter()
            }
        })
        btnClearWardSearch.setOnClickListener {
            etWardSearch.setText("")
        }
        chipFilterAll.setOnClickListener { setWardFilter("ALL") }
        chipFilterCritical.setOnClickListener { setWardFilter("CRITICAL") }
        chipFilterOverdue.setOnClickListener { setWardFilter("OVERDUE") }
        chipFilterHealthy.setOnClickListener { setWardFilter("HEALTHY") }
        updateWardFilterChipStyles()
    }

    private fun setWardFilter(mode: String) {
        wardFilterMode = if (wardFilterMode == mode && mode != "ALL") "ALL" else mode
        updateWardFilterChipStyles()
        applyWardFilter()
    }

    private fun updateWardFilterChipStyles() {
        val activeBg = ContextCompat.getColor(this, R.color.fg_ink_active)
        val activeFg = ContextCompat.getColor(this, R.color.fg_ink_on_active)
        val idleBg = ContextCompat.getColor(this, R.color.fg_surface)
        val idleFg = ContextCompat.getColor(this, R.color.fg_text_secondary)
        val pairs = listOf(
            chipFilterAll to "ALL",
            chipFilterCritical to "CRITICAL",
            chipFilterOverdue to "OVERDUE",
            chipFilterHealthy to "HEALTHY"
        )
        for ((tv, mode) in pairs) {
            val active = (wardFilterMode == mode)
            tv.backgroundTintList = ColorStateList.valueOf(if (active) activeBg else idleBg)
            tv.setTextColor(if (active) activeFg else idleFg)
        }
    }

    private fun applyWardFilter() {
        if (patientsList.isEmpty()) {
            cardEmptyWard.visibility = View.VISIBLE
            rvPatients.visibility = View.GONE
            tvWardFilterEmpty.visibility = View.GONE
            patientAdapter.submitList(emptyList())
            return
        }
        cardEmptyWard.visibility = View.GONE
        val q = wardSearchQuery.lowercase(Locale.US)
        val filtered = patientsList.filter { p ->
            val matchFilter = when (wardFilterMode) {
                "CRITICAL" -> p.riskTier == "Critical" || p.riskTier == "High"
                "OVERDUE" -> p.checkOverdue
                "HEALTHY" -> p.riskTier == "Low"
                else -> true
            }
            val matchQuery = q.isEmpty() ||
                p.fullName.lowercase(Locale.US).contains(q) ||
                p.mrn.lowercase(Locale.US).contains(q) ||
                p.flapType.lowercase(Locale.US).contains(q)
            matchFilter && matchQuery
        }
        tvWardFilterEmpty.visibility = if (filtered.isEmpty()) View.VISIBLE else View.GONE
        rvPatients.visibility = if (filtered.isEmpty()) View.GONE else View.VISIBLE
        patientAdapter.submitList(filtered)
    }

    private fun setupPhase2Controls() {
        tabAlertsActive.setOnClickListener {
            alertTabMode = "ACTIVE"
            renderFilteredAlerts()
        }
        tabAlertsHistory.setOnClickListener {
            alertTabMode = "HISTORY"
            renderFilteredAlerts()
        }
        btnEmptyViewHistory.setOnClickListener {
            alertTabMode = "HISTORY"
            renderFilteredAlerts()
        }
        renderFilteredAlerts()

        findViewById<LinearLayout>(R.id.row_theme_mode).setOnClickListener {
            showThemeModeDialog()
        }
        refreshThemeModeLabel()

        setupSegmentedExamControls()
        setupAssessLiveVitals()
        updateExamToggleBadge()
    }

    private data class ExamOption(val label: String, val backendValue: String, val abnormal: Boolean)

    private fun setupSegmentedExamControls() {
        examSegmentRenderers.clear()
        buildExamRow(
            segCapRefill, "capillary_refill",
            listOf(
                ExamOption("1–3s", "Normal (1-3s)", false),
                ExamOption("<1s Brisk", "Brisk <1s (Venous)", true),
                ExamOption(">3s Slow", "Sluggish >3s (Arterial)", true),
                ExamOption("Absent", "Absent", true)
            )
        )
        buildExamRow(
            segTurgor, "flap_turgor",
            listOf(
                ExamOption("Soft", "Soft / Normal", false),
                ExamOption("Tense", "Tense / Congested", true),
                ExamOption("Flaccid", "Pale / Flaccid", true)
            )
        )
        buildExamRow(
            segPinprick, "pinprick_bleeding",
            listOf(
                ExamOption("Bright Red", "Bright Red (Normal)", false),
                ExamOption("Dark Rapid", "Dark Rapid (Venous)", true),
                ExamOption("Minimal", "None / Minimal (Arterial)", true)
            )
        )
        buildExamRow(
            segDopplerQual, "doppler_quality",
            listOf(
                ExamOption("Tri", "Triphasic", false),
                ExamOption("Bi", "Biphasic", false),
                ExamOption("Weak", "Weak / Monophasic", true),
                ExamOption("Ven Only", "Venous Hum", true),
                ExamOption("Absent", "Absent", true)
            )
        )
    }

    private fun buildExamRow(container: LinearLayout, key: String, options: List<ExamOption>) {
        container.removeAllViews()
        val views = mutableListOf<Pair<TextView, ExamOption>>()
        val dividers = mutableListOf<View>()
        val density = resources.displayMetrics.density
        fun renderRow() {
            val chosen = examSelection[key]
            val colDanger = ContextCompat.getColor(this, R.color.fg_danger)
            val colDangerBg = ContextCompat.getColor(this, R.color.fg_danger_bg)
            val colActiveText = ContextCompat.getColor(this, R.color.fg_text_primary)
            val colIdleText = ContextCompat.getColor(this, R.color.fg_text_secondary)
            val activeIdx = views.indexOfFirst { it.second.backendValue == chosen }
            for ((idx, pair) in views.withIndex()) {
                val (tv, opt) = pair
                val active = (idx == activeIdx)
                if (active) {
                    if (opt.abnormal) {
                        tv.setBackgroundResource(R.drawable.bg_segment_pill)
                        tv.backgroundTintList = ColorStateList.valueOf(colDangerBg)
                        tv.setTextColor(colDanger)
                    } else {
                        tv.setBackgroundResource(R.drawable.bg_segment_active)
                        tv.backgroundTintList = null
                        tv.setTextColor(colActiveText)
                    }
                    tv.setTypeface(null, Typeface.BOLD)
                } else {
                    tv.background = null
                    tv.backgroundTintList = null
                    tv.setTextColor(colIdleText)
                    tv.setTypeface(null, Typeface.NORMAL)
                }
            }
            for ((i, div) in dividers.withIndex()) {
                val hide = (activeIdx == i || activeIdx == i + 1)
                div.visibility = if (hide) View.INVISIBLE else View.VISIBLE
            }
        }
        for ((idx, opt) in options.withIndex()) {
            if (idx > 0) {
                val div = View(this).apply {
                    layoutParams = LinearLayout.LayoutParams(
                        (1f * density).toInt().coerceAtLeast(1),
                        (16f * density).toInt()
                    ).apply { gravity = Gravity.CENTER_VERTICAL }
                    setBackgroundColor(ContextCompat.getColor(this@DashboardActivity, R.color.fg_border_strong))
                }
                dividers.add(div)
                container.addView(div)
            }
            val tv = TextView(this).apply {
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
                text = opt.label
                textSize = 11.5f
                gravity = Gravity.CENTER
                maxLines = 1
                setOnClickListener {
                    if (examSelection[key] == opt.backendValue) {
                        examSelection.remove(key)
                    } else {
                        examSelection[key] = opt.backendValue
                    }
                    renderRow()
                    updateExamToggleBadge()
                }
            }
            views.add(tv to opt)
            container.addView(tv)
        }
        examSegmentRenderers.add(::renderRow)
        renderRow()
    }

    private fun clearExamSelections() {
        examSelection.clear()
        examSegmentRenderers.forEach { it() }
        updateExamToggleBadge()
    }

    private fun setupAssessLiveVitals() {
        val watcher = object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                updateLiveVitalsFeedback()
            }
        }
        etIrTemp.addTextChangedListener(watcher)
        etCtrlTemp.addTextChangedListener(watcher)
        etSpo2.addTextChangedListener(watcher)
        etDoppler.addTextChangedListener(watcher)
    }

    private fun updateLiveVitalsFeedback() {
        val colNormal = ContextCompat.getColor(this, R.color.fg_text_primary)
        val colDanger = ContextCompat.getColor(this, R.color.fg_danger)

        val ir = etIrTemp.text?.toString()?.trim()?.toDoubleOrNull()
        val ctrl = etCtrlTemp.text?.toString()?.trim()?.toDoubleOrNull()
        val sp = etSpo2.text?.toString()?.trim()?.toDoubleOrNull()
        val dp = etDoppler.text?.toString()?.trim()?.toDoubleOrNull()

        etSpo2.setTextColor(if (sp != null && sp < 90.0) colDanger else colNormal)
        etDoppler.setTextColor(if (dp != null && dp < 12.0) colDanger else colNormal)

        if (ir != null && ctrl != null) {
            val dt = ctrl - ir
            tvLiveDeltaPreview.text = String.format(Locale.US, "ΔT %.1f°C", dt)
            val (bgRes, fgRes) = when {
                dt >= 1.8 -> R.color.fg_danger_bg to R.color.fg_danger
                dt >= 1.4 -> R.color.fg_warning_bg to R.color.fg_warning
                else -> R.color.fg_success_bg to R.color.fg_success
            }
            tvLiveDeltaPreview.backgroundTintList = ColorStateList.valueOf(ContextCompat.getColor(this, bgRes))
            tvLiveDeltaPreview.setTextColor(ContextCompat.getColor(this, fgRes))
            etIrTemp.setTextColor(if (dt >= 1.8) colDanger else colNormal)
        } else {
            tvLiveDeltaPreview.text = "Min. 2 readings"
            tvLiveDeltaPreview.backgroundTintList = ColorStateList.valueOf(ContextCompat.getColor(this, R.color.fg_surface))
            tvLiveDeltaPreview.setTextColor(ContextCompat.getColor(this, R.color.fg_text_muted))
            etIrTemp.setTextColor(colNormal)
        }
    }

    private fun updateExamToggleBadge() {
        val count = examSelection.size
        val expanded = layoutExamFields.visibility == View.VISIBLE
        tvToggleExamLabel.text = "Bedside Physical Exam"
        tvExamBadge.text = if (count > 0) "$count selected" else "Optional"
        tvExamBadge.setTextColor(
            ContextCompat.getColor(this, if (count > 0) R.color.fg_primary_text else R.color.fg_text_muted)
        )
        ivExamChevron.animate().rotation(if (expanded) 90f else 0f).setDuration(150L).start()
    }

    private fun resetVitalTileHints() {
        val muted = ContextCompat.getColor(this, R.color.fg_text_muted)
        val p = selectedPatient()
        listOf(tileIrTemp, tileCtrlTemp, tileSpo2, tileDoppler).forEach {
            it.setBackgroundResource(R.drawable.bg_vital_row)
        }
        tvHintIrTemp.text = "Ref 35.5–37.5°C"
        tvHintCtrlTemp.text = "Normal ΔT < 1.5°C"
        tvHintSpo2.text = p?.spo2Pct?.let { String.format(Locale.US, "Prev %.1f%% · Alert < 90%%", it) } ?: "Alert < 90%"
        tvHintDoppler.text = p?.dopplerCmS?.let { String.format(Locale.US, "Prev %.1f · Alert < 12", it) } ?: "Alert < 12 cm/s"
        listOf(tvHintIrTemp, tvHintCtrlTemp, tvHintSpo2, tvHintDoppler).forEach { it.setTextColor(muted) }
    }

    private fun setVitalTileError(tile: LinearLayout, hintView: TextView, errText: String) {
        tile.setBackgroundResource(R.drawable.bg_vital_row_error)
        hintView.text = errText
        hintView.setTextColor(ContextCompat.getColor(this, R.color.fg_danger))
    }

    private fun renderFilteredAlerts() {
        val activeList = currentAlerts.filter { !it.acknowledged }
        val reviewedRaw = currentAlerts.filter { it.acknowledged }

        val groupedHistory = mutableListOf<AlertItem>()
        val seenKeys = LinkedHashMap<String, MutableList<AlertItem>>()
        for (a in reviewedRaw) {
            val normMsg = a.message.replace(Regex("""^(URGENT|WARNING|WATCH|MONITOR)\s*\[[^\]]+\]:\s*""", RegexOption.IGNORE_CASE), "").trim()
            val key = "${a.patientName}|${a.riskTier}|$normMsg"
            seenKeys.getOrPut(key) { mutableListOf() }.add(a)
        }
        for ((_, group) in seenKeys) {
            val head = group.first()
            groupedHistory.add(head.copy(groupedCount = group.size))
        }

        tabAlertsActive.text = if (activeList.isNotEmpty()) "Needs Action (${activeList.size})" else "Needs Action"
        tabAlertsHistory.text = if (reviewedRaw.isNotEmpty()) "History (${reviewedRaw.size})" else "History"

        val activeFg = ContextCompat.getColor(this, R.color.fg_text_primary)
        val idleFg = ContextCompat.getColor(this, R.color.fg_text_muted)
        val elev = resources.displayMetrics.density * 1.5f
        val showingActive = (alertTabMode == "ACTIVE")

        if (showingActive) {
            tabAlertsActive.setBackgroundResource(R.drawable.bg_segment_active)
            tabAlertsActive.elevation = 0f
            tabAlertsActive.setTextColor(activeFg)
            tabAlertsHistory.background = null
            tabAlertsHistory.elevation = 0f
            tabAlertsHistory.setTextColor(idleFg)
        } else {
            tabAlertsHistory.setBackgroundResource(R.drawable.bg_segment_active)
            tabAlertsHistory.elevation = 0f
            tabAlertsHistory.setTextColor(activeFg)
            tabAlertsActive.background = null
            tabAlertsActive.elevation = 0f
            tabAlertsActive.setTextColor(idleFg)
        }

        val displayList = if (showingActive) activeList else groupedHistory
        tvAlertsSummary.text = if (showingActive) {
            if (activeList.isEmpty()) "All alerts reviewed"
            else "${activeList.size} pending clinical review"
        } else {
            if (reviewedRaw.isEmpty()) "No reviewed history yet"
            else "${reviewedRaw.size} reviewed (${groupedHistory.size} grouped)"
        }

        if (displayList.isEmpty()) {
            cardEmptyAlerts.visibility = View.VISIBLE
            rvAlerts.visibility = View.GONE
            if (showingActive) {
                tvEmptyAlertsText.text = "No active flap compromise alerts."
                if (reviewedRaw.isNotEmpty()) {
                    btnEmptyViewHistory.visibility = View.VISIBLE
                    btnEmptyViewHistory.text = "View History (${reviewedRaw.size})"
                } else {
                    btnEmptyViewHistory.visibility = View.GONE
                }
            } else {
                tvEmptyAlertsText.text = "No reviewed alert history recorded yet."
                btnEmptyViewHistory.visibility = View.GONE
            }
        } else {
            cardEmptyAlerts.visibility = View.GONE
            btnEmptyViewHistory.visibility = View.GONE
            rvAlerts.visibility = View.VISIBLE
        }
        alertAdapter.submitList(displayList)
    }

    private fun refreshThemeModeLabel() {
        tvActiveThemeLabel.text = when (SecurePrefs.getThemeMode(this)) {
            "light" -> "Daylight (Clinical Light)"
            "dark" -> "ICU Night (Low-Glare Dark)"
            else -> "Follow System"
        }
    }

    private fun showThemeModeDialog() {
        val labels = arrayOf("Follow System", "Daylight (Clinical Light)", "ICU Night (Low-Glare Dark)")
        val values = arrayOf("system", "light", "dark")
        val current = SecurePrefs.getThemeMode(this)
        val idx = values.indexOf(current).coerceAtLeast(0)
        MaterialAlertDialogBuilder(this)
            .setTitle("Display Appearance")
            .setSingleChoiceItems(labels, idx) { dialog, which ->
                SecurePrefs.setThemeMode(this, values[which])
                refreshThemeModeLabel()
                dialog.dismiss()
            }
            .show()
    }

    private fun selectedPatient(): PatientItem? {
        return if (selectedPatientIndex in patientsList.indices) patientsList[selectedPatientIndex] else null
    }

    private fun refreshSelectedPatientLabel() {
        val p = selectedPatient()
        if (p != null) {
            tvSelectedAvatar.text = initialsOf(p.fullName)
            tvSelectedPatient.text = p.fullName
            tvSelectedPatientSub.text = String.format(
                Locale.US, "%s  •  %s  •  %.1fh post-op", p.mrn, p.flapType, p.hoursPostOp
            )
            etHours.hint = String.format(Locale.US, "%.1fh live", p.hoursPostOp)
            resetVitalTileHints()
        } else {
            tvSelectedAvatar.text = "--"
            tvSelectedPatient.text = "No patients yet"
            tvSelectedPatientSub.text = "Tap + in Ward to enroll a patient"
            etHours.hint = "Auto"
            resetVitalTileHints()
        }
    }

    private fun showPatientPickerDialog() {
        if (patientsList.isEmpty()) {
            showNotice("Enroll a patient in the Ward tab first.")
            return
        }
        val labels = patientsList.map { "${it.fullName} (${it.mrn}) — ${it.riskTier}" }.toTypedArray()
        MaterialAlertDialogBuilder(this)
            .setTitle("Select Patient")
            .setSingleChoiceItems(labels, selectedPatientIndex) { dialog, which ->
                selectedPatientIndex = which
                refreshSelectedPatientLabel()
                dialog.dismiss()
            }
            .show()
    }

    private fun openAssessForPatient(patient: PatientItem) {
        val idx = patientsList.indexOfFirst { it.id == patient.id }
        if (idx >= 0) {
            selectedPatientIndex = idx
            refreshSelectedPatientLabel()
        }
        bottomNav.selectedItemId = R.id.nav_assess
    }

    private fun showPatientDetailSheet(patient: PatientItem) {
        suppressNextAppLock = true
        val isSecure = (window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE) != 0
        val intent = Intent(this, PatientChartActivity::class.java).apply {
            putExtra("patient_id", patient.id)
            putExtra("mrn", patient.mrn)
            putExtra("full_name", patient.fullName)
            putExtra("age", patient.age)
            putExtra("flap_type", patient.flapType)
            putExtra("surgery_site", patient.surgerySite)
            putExtra("hours_post_op", patient.hoursPostOp)
            putExtra("risk_tier", patient.riskTier)
            putExtra("predicted_class", patient.predictedClass)
            putExtra("risk_score_pct", patient.riskScorePct)
            putExtra("has_delta", patient.tempDeltaC != null)
            putExtra("temp_delta_c", patient.tempDeltaC ?: 0.0)
            putExtra("has_spo2", patient.spo2Pct != null)
            putExtra("spo2_pct", patient.spo2Pct ?: 0.0)
            putExtra("has_doppler", patient.dopplerCmS != null)
            putExtra("doppler_cm_s", patient.dopplerCmS ?: 0.0)
            putExtra("has_visual", patient.visualScore != null)
            putExtra("visual_score", patient.visualScore ?: 0.0)
            putExtra("alert_message", patient.alertMessage)
            putExtra("trend_status", patient.trendStatus)
            putExtra("confidence_label", patient.confidenceLabel)
            putExtra("ood_flag", patient.oodFlag)
            putExtra("check_schedule_label", patient.checkScheduleLabel)
            putExtra("check_overdue", patient.checkOverdue)
            putExtra("bedside_exam_summary", patient.bedsideExamSummary)
            putExtra("server_url", serverUrl())
            putExtra("auth_token", authToken)
            putExtra("flag_secure", isSecure)
        }
        patientChartLauncher.launch(intent)
    }

    private fun showAddPatientSheet() {
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_add_patient, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        val tilMrn = view.findViewById<TextInputLayout>(R.id.til_add_mrn)
        val tilName = view.findViewById<TextInputLayout>(R.id.til_add_name)
        val tilAge = view.findViewById<TextInputLayout>(R.id.til_add_age)
        val tilHours = view.findViewById<TextInputLayout>(R.id.til_add_hours)
        val tilSite = view.findViewById<TextInputLayout>(R.id.til_add_site)

        val etMrn = view.findViewById<TextInputEditText>(R.id.et_add_mrn)
        val etName = view.findViewById<TextInputEditText>(R.id.et_add_name)
        val etAge = view.findViewById<TextInputEditText>(R.id.et_add_age)
        val etHours = view.findViewById<TextInputEditText>(R.id.et_add_hours)
        val etSite = view.findViewById<TextInputEditText>(R.id.et_add_site)
        val chipGroup = view.findViewById<ChipGroup>(R.id.chip_group_flap_type)
        val tilCustomFlap = view.findViewById<TextInputLayout>(R.id.til_add_custom_flap)
        val etCustomFlap = view.findViewById<TextInputEditText>(R.id.et_add_custom_flap)
        val btnSave = view.findViewById<MaterialButton>(R.id.btn_confirm_add_patient)
        chipGroup.setOnCheckedStateChangeListener { _, checkedIds ->
            val isOther = checkedIds.contains(R.id.chip_flap_other)
            tilCustomFlap.visibility = if (isOther) View.VISIBLE else View.GONE
            if (!isOther) tilCustomFlap.error = null
        }

        btnSave.setOnClickListener {
            listOf(tilMrn, tilName, tilAge, tilHours, tilSite).forEach { it.error = null }

            val mrn = etMrn.text?.toString()?.trim()?.uppercase(Locale.US).orEmpty()
            val name = etName.text?.toString()?.trim().orEmpty()
            val age = etAge.text?.toString()?.trim()?.toIntOrNull()
            val hours = etHours.text?.toString()?.trim()?.toDoubleOrNull()
            val site = etSite.text?.toString()?.trim().orEmpty()
            val flapType = if (chipGroup.checkedChipId == R.id.chip_flap_other) {
                val custom = etCustomFlap.text?.toString()?.trim().orEmpty()
                if (custom.length < 2) {
                    tilCustomFlap.error = "Enter custom flap type"
                    return@setOnClickListener
                }
                tilCustomFlap.error = null
                custom
            } else {
                view.findViewById<Chip>(chipGroup.checkedChipId)?.text?.toString() ?: "Radial Forearm Free Flap"
            }
                ?: "Radial Forearm Free Flap"

            var valid = true
            if (mrn.isBlank()) {
                tilMrn.error = "Required"
                valid = false
            }
            if (name.length < 2) {
                tilName.error = "Enter full name"
                valid = false
            }
            if (age == null || age !in 1..120) {
                tilAge.error = "1–120"
                valid = false
            }
            if (hours == null || hours < 0.0 || hours > 720.0) {
                tilHours.error = "0–720"
                valid = false
            }
            if (site.length < 2) {
                tilSite.error = "Required"
                valid = false
            }
            if (!valid) return@setOnClickListener

            btnSave.isEnabled = false
            val payload = JSONObject().apply {
                put("mrn", mrn)
                put("full_name", name)
                put("age", age!!)
                put("flap_type", flapType)
                put("surgery_site", site)
                put("hours_post_op", hours!!)
            }

            beginSync()
            executor.execute {
                val res = ApiClient.request(serverUrl(), "/mobile/patients", "POST", payload, authToken)
                endSync()
                mainHandler.post {
                    btnSave.isEnabled = true
                    if (res.ok) {
                        sheet.dismiss()
                        showNotice("Enrolled $name.")
                        fetchPatients()
                    } else {
                        tilMrn.error = res.errorMessage
                    }
                }
            }
        }
        sheet.show()
    }

    private fun showSimulatorSheet() {
        if (selectedPatient() == null) {
            showNotice("Enroll a patient in the Ward tab first.")
            return
        }
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_simulator, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        view.findViewById<MaterialButton>(R.id.btn_sim_venous).setOnClickListener {
            sheet.dismiss()
            triggerSimulation("venous_deteriorating", 7)
        }
        view.findViewById<MaterialButton>(R.id.btn_sim_arterial).setOnClickListener {
            sheet.dismiss()
            triggerSimulation("arterial_deteriorating", 7)
        }
        sheet.show()
    }

    private fun showWardDataSheet() {
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_ward_data, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        view.findViewById<MaterialButton>(R.id.btn_load_samples).setOnClickListener {
            sheet.dismiss()
            loadSampleCases()
        }
        view.findViewById<MaterialButton>(R.id.btn_clear_ward).setOnClickListener {
            sheet.dismiss()
            confirmClearWard()
        }
        sheet.show()
    }

    private fun confirmDeletePatient(patient: PatientItem) {
        MaterialAlertDialogBuilder(this)
            .setTitle("Remove Patient?")
            .setMessage("Remove ${patient.fullName} (${patient.mrn}) and all associated readings?")
            .setPositiveButton("Remove") { _, _ ->
                beginSync()
                executor.execute {
                    val res = ApiClient.request(
                        serverUrl(),
                        "/mobile/patients/${patient.id}/delete",
                        "POST",
                        JSONObject(),
                        authToken
                    )
                    endSync()
                    mainHandler.post {
                        if (res.ok) {
                            showNotice("Removed ${patient.fullName}.")
                            syncAll()
                        } else {
                            showNotice("Remove failed: ${res.errorMessage}")
                        }
                    }
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun createTempCameraUri(prefix: String): Uri {
        val dir = File(cacheDir, "camera").apply { mkdirs() }
        val file = File(dir, "${prefix}_${System.currentTimeMillis()}.jpg")
        return FileProvider.getUriForFile(this, "${packageName}.fileprovider", file)
    }

    private fun launchFlapCamera() {
        try {
            val uri = createTempCameraUri("flap")
            pendingFlapCameraUri = uri
            suppressNextAppLock = true; flapCameraLauncher.launch(uri)
        } catch (e: Exception) {
            showNotice("Camera unavailable: ${e.message}")
        }
    }

    private fun analyzeFlapImageUri(uri: Uri) {
        tvVisionResult.visibility = View.VISIBLE
        tvVisionResult.text = "Analyzing flap color..."
        beginSync()
        executor.execute {
            try {
                val scaled = ImageUtils.decodeScaledRotatedBitmap(this, uri, 640)
                if (scaled == null) {
                    endSync()
                    mainHandler.post { tvVisionResult.text = "Could not load selected image." }
                    return@execute
                }
                val encoded = ImageUtils.toBase64Jpeg(scaled, 88)
                mainHandler.post {
                    ivFlapPreview.setImageBitmap(scaled)
                    layoutPreviewFrame.visibility = View.VISIBLE
                }

                val body = JSONObject().put("image_base64", encoded)
                controlSkinBase64?.let { body.put("control_image_base64", it) }
                val res = ApiClient.request(serverUrl(), "/mobile/analyze-image", "POST", body, authToken)
                endSync()
                mainHandler.post {
                    if (res.ok) {
                        scannedRedness = res.json.optDouble("visual_redness_index", 0.14)
                        scannedCyanosis = res.json.optDouble("visual_cyanosis_index", 0.03)
                        scannedPallor = res.json.optDouble("visual_pallor_index", 0.42)
                        val score = res.json.optDouble("visual_perfusion_score", 0.0)
                        val triage = res.json.optString("visual_triage_label", "Unknown")
                        val qStatus = res.json.optString("quality_status", "Good")
                        val warnings = res.json.optJSONArray("quality_warnings")
                        val warnText = if (warnings != null && warnings.length() > 0) {
                            "\nNote: ${warnings.optString(0)}"
                        } else {
                            ""
                        }

                        tvVisionResult.text = String.format(
                            Locale.US,
                            "%s  •  Score %.0f/100 (%s)" + (if (res.json.optBoolean("calibrated_with_control", false)) " · Skin-Calibrated" else "") + "%s",
                            triage, score, qStatus, warnText
                        )
                    } else {
                        tvVisionResult.text = "Scan failed: ${res.errorMessage}"
                    }
                }
            } catch (e: Exception) {
                endSync()
                mainHandler.post { tvVisionResult.text = "Image error: ${e.message}" }
            }
        }
    }

    private fun submitSensorReading() {
        val patient = selectedPatient()
        if (patient == null) {
            showNotice("Enroll a patient in the Ward tab first.")
            return
        }

        resetVitalTileHints()

        val irTemp = etIrTemp.text?.toString()?.trim()?.toDoubleOrNull()
        val ctrlTemp = etCtrlTemp.text?.toString()?.trim()?.toDoubleOrNull()
        val spo2 = etSpo2.text?.toString()?.trim()?.toDoubleOrNull()
        val doppler = etDoppler.text?.toString()?.trim()?.toDoubleOrNull()
        val hours = etHours.text?.toString()?.trim()?.toDoubleOrNull() ?: patient.hoursPostOp

        val providedCount = listOf(irTemp, ctrlTemp, spo2, doppler).count { it != null }
        if (providedCount < 2) {
            if (irTemp == null) setVitalTileError(tileIrTemp, tvHintIrTemp, "Enter reading")
            if (spo2 == null) setVitalTileError(tileSpo2, tvHintSpo2, "Enter reading")
            showNotice("Enter at least 2 bedside readings to assess flap risk.")
            return
        }

        var rangeOk = true
        if (irTemp != null && (irTemp < 20.0 || irTemp > 43.0)) { setVitalTileError(tileIrTemp, tvHintIrTemp, "Range 20–43°C"); rangeOk = false }
        if (ctrlTemp != null && (ctrlTemp < 30.0 || ctrlTemp > 43.0)) { setVitalTileError(tileCtrlTemp, tvHintCtrlTemp, "Range 30–43°C"); rangeOk = false }
        if (spo2 != null && (spo2 < 0.0 || spo2 > 100.0)) { setVitalTileError(tileSpo2, tvHintSpo2, "Range 0–100%"); rangeOk = false }
        if (doppler != null && (doppler < 0.0 || doppler > 60.0)) { setVitalTileError(tileDoppler, tvHintDoppler, "Range 0–60 cm/s"); rangeOk = false }
        if (!rangeOk) return

        beginSync()
        executor.execute {
            val payload = JSONObject().apply {
                if (irTemp != null) put("ir_flap_temp_c", irTemp)
                if (ctrlTemp != null) put("control_skin_temp_c", ctrlTemp)
                if (spo2 != null) put("spo2_pct", spo2)
                if (doppler != null) put("doppler_flow_cm_s", doppler)
                put("hours_post_op", hours)
                put("visual_redness_index", scannedRedness)
                put("visual_cyanosis_index", scannedCyanosis)
                put("visual_pallor_index", scannedPallor)
                examSelection["capillary_refill"]?.let { put("capillary_refill", it) }
                examSelection["flap_turgor"]?.let { put("flap_turgor", it) }
                examSelection["pinprick_bleeding"]?.let { put("pinprick_bleeding", it) }
                examSelection["doppler_quality"]?.let { put("doppler_quality", it) }
            }
            val res = ApiClient.request(
                serverUrl(),
                "/mobile/patients/${patient.id}/reading",
                "POST",
                payload,
                authToken
            )
            endSync()
            mainHandler.post {
                if (res.ok) {
                    clearExamSelections()
                    showPredictionCard(res.json.getJSONObject("reading"))
                    scrollAssess.post { scrollAssess.fullScroll(View.FOCUS_DOWN) }
                    fetchPatients()
                    fetchAlerts(silent = false)
                } else if (res.statusCode == 0) {
                    offlineQueueDb.enqueue(patient.id, patient.fullName, payload)
                    updateOfflineQueueBadge()
                    showNotice("Offline — reading saved locally and will auto-sync.")
                } else {
                    showNotice("Assessment failed: ${res.errorMessage}")
                }
            }
        }
    }

    private fun triggerSimulation(scenario: String, step: Int) {
        val patient = selectedPatient() ?: return
        beginSync()
        executor.execute {
            val payload = JSONObject().put("scenario", scenario).put("step", step)
            val res = ApiClient.request(
                serverUrl(),
                "/mobile/patients/${patient.id}/simulate",
                "POST",
                payload,
                authToken
            )
            endSync()
            mainHandler.post {
                if (res.ok) {
                    if (bottomNav.selectedItemId != R.id.nav_assess) {
                        bottomNav.selectedItemId = R.id.nav_assess
                    }
                    showPredictionCard(res.json.getJSONObject("reading"))
                    scrollAssess.post { scrollAssess.fullScroll(View.FOCUS_DOWN) }
                    fetchPatients()
                    fetchAlerts(silent = false)
                } else {
                    showNotice("Simulation failed: ${res.errorMessage}")
                }
            }
        }
    }

    private fun showPredictionCard(r: JSONObject) {
        val predClass = r.optString("predicted_class")
        val tier = r.optString("risk_tier")
        val riskPct = r.optDouble("risk_score_pct", 0.0)
        val msg = r.optString("alert_message")

        cardPredictionResult.visibility = View.VISIBLE
        val (bgRes, titleRes) = when (tier) {
            "Critical" -> R.color.fg_danger_bg to R.color.fg_danger
            "High" -> R.color.fg_warning_bg to R.color.fg_warning
            "Moderate" -> R.color.fg_info_bg to R.color.fg_info
            else -> R.color.fg_success_bg to R.color.fg_success
        }
        cardPredictionResult.setCardBackgroundColor(ContextCompat.getColor(this, bgRes))
        tvPredictionTitle.setTextColor(ContextCompat.getColor(this, titleRes))
        val cleanMsg = msg
            .replace(Regex("""^(URGENT|WARNING|WATCH|MONITOR)\s*\[[^\]]+\]:\s*""", RegexOption.IGNORE_CASE), "")
            .trim()
        val trend = r.optString("trend_status", "")
        val conf = r.optString("confidence_label", "")
        val metaLine = buildList {
            if (trend.isNotBlank()) add("Trend: $trend")
            if (conf.isNotBlank()) add("Reliability: $conf")
        }.joinToString(" · ")
        tvPredictionTitle.text = "$predClass  •  $tier Risk (${String.format(Locale.US, "%.1f%%", riskPct)})"
        tvPredictionResult.text = if (metaLine.isNotBlank()) "$cleanMsg\n$metaLine" else cleanMsg
    }

    private fun fetchAlerts(silent: Boolean) {
        if (!alertPollInFlight.compareAndSet(false, true)) return
        if (!silent) beginSync()
        executor.execute {
            val res = ApiClient.request(serverUrl(), "/mobile/alerts", "GET", null, authToken)
            alertPollInFlight.set(false)
            if (!silent) endSync()
            mainHandler.post {
                if (!res.ok) {
                    if (!silent && !handleUnauthorized(res.statusCode)) {
                        showNotice("Alert sync: ${res.errorMessage}")
                    }
                    return@post
                }
                val unack = res.json.optInt("unacknowledged_count", 0)
                val alertsArr = res.json.optJSONArray("alerts") ?: JSONArray()
                unackCount = unack

                // Native red badge on Alerts bottom nav icon
                val badge = bottomNav.getOrCreateBadge(R.id.nav_alerts)
                if (unack > 0) {
                    badge.isVisible = true
                    badge.number = unack
                    badge.backgroundColor = Color.parseColor("#E11D48")
                    badge.badgeTextColor = Color.WHITE
                } else {
                    badge.isVisible = false
                }

                // Soft alert pill ONLY on Ward tab
                if (unack > 0) {
                    cardWardAlertPill.visibility = View.VISIBLE
                    tvWardAlertText.text = if (unack == 1) {
                        "1 active flap alert needs review"
                    } else {
                        "$unack active flap alerts need review"
                    }
                } else {
                    cardWardAlertPill.visibility = View.GONE
                }
                updateAckAllVisibility()

                val sig = "$unack:${alertsArr.toString().hashCode()}"
                if (sig == lastAlertsSignature && silent) return@post
                lastAlertsSignature = sig

                val list = mutableListOf<AlertItem>()
                for (i in 0 until alertsArr.length()) {
                    val a = alertsArr.getJSONObject(i)
                    val id = a.getInt("id")
                    val pName = a.optString("patient_name")
                    val tier = a.optString("risk_tier")
                    val msg = a.optString("alert_message")
                    val acked = a.optBoolean("alert_acknowledged", false)
                    val ackBy = a.optString("acknowledged_by", "Surgeon")

                    val predClass = a.optString("predicted_class", "")
                    val riskPct = a.optDouble("risk_score_pct", -1.0)
                    if (!acked && notifiedAlertIds.add(id) && NotificationHelper.markAndCheckShouldNotify(this, id)) {
                        NotificationHelper.showSurgeonAlert(this, id, pName, tier, predClass, riskPct, msg)
                    }
                    val pId = a.optInt("patient_id", -1)
                    val createdIso = a.optString("created_at", "")
                    list.add(AlertItem(id, pName, tier, msg, acked, ackBy, pId, createdIso))
                }

                currentAlerts.clear()
                currentAlerts.addAll(list)
                renderFilteredAlerts()
            }
        }
    }

    private fun applyScreenPrivacyFlag() {
        if (SecurePrefs.isScreenPrivacyEnabled(this)) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }

    private fun isDeviceLockAvailable(): Boolean {
        val km = getSystemService(Context.KEYGUARD_SERVICE) as? KeyguardManager
        return km?.isDeviceSecure == true
    }

    private fun showAppLockOverlay() {
        isAppLocked = true
        val contentRoot = findViewById<ViewGroup>(android.R.id.content) ?: return
        if (appLockOverlay == null) {
            val dp = resources.displayMetrics.density
            val overlay = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                setBackgroundColor(Color.parseColor("#F4F7FA"))
                isClickable = true
                isFocusable = true
                elevation = 120f
                setPadding((32 * dp).toInt(), (32 * dp).toInt(), (32 * dp).toInt(), (32 * dp).toInt())
                layoutParams = ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT
                )
            }
            val icon = ImageView(this).apply {
                setImageResource(R.drawable.ic_brand_logo)
                layoutParams = LinearLayout.LayoutParams((64 * dp).toInt(), (64 * dp).toInt())
            }
            val title = TextView(this).apply {
                text = "FlapGuard AI Locked"
                textSize = 21f
                setTextColor(Color.parseColor("#0F172A"))
                gravity = Gravity.CENTER
                setPadding(0, (16 * dp).toInt(), 0, (6 * dp).toInt())
            }
            val sub = TextView(this).apply {
                text = "Verify with your fingerprint, face, or phone PIN to view patient data."
                textSize = 13f
                setTextColor(Color.parseColor("#64748B"))
                gravity = Gravity.CENTER
                setPadding(0, 0, 0, (24 * dp).toInt())
            }
            val btn = MaterialButton(this).apply {
                text = "Unlock FlapGuard"
                isAllCaps = false
                cornerRadius = (14 * dp).toInt()
                backgroundTintList = ColorStateList.valueOf(Color.parseColor("#0F4C81"))
                setTextColor(Color.WHITE)
                setOnClickListener { promptDeviceUnlock() }
            }
            overlay.addView(icon)
            overlay.addView(title)
            overlay.addView(sub)
            overlay.addView(btn)
            appLockOverlay = overlay
            contentRoot.addView(overlay)
        }
        appLockOverlay?.visibility = View.VISIBLE
        appLockOverlay?.bringToFront()
    }

    private fun hideAppLockOverlay() {
        isAppLocked = false
        appLockOverlay?.visibility = View.GONE
    }

    private fun onAppUnlocked() {
        needsReauthOnReturn = false
        hideAppLockOverlay()
        if (pendingEnableAppLock) {
            pendingEnableAppLock = false
            SecurePrefs.setAppLockEnabled(this, true)
            showNotice("App lock enabled — phone unlock required whenever you reopen FlapGuard.")
        }
    }

    private fun onAppUnlockFailedOrCancelled(errMsg: String?) {
        if (pendingEnableAppLock) {
            pendingEnableAppLock = false
            ignoreAppLockSwitchChange = true
            switchAppLock.isChecked = false
            ignoreAppLockSwitchChange = false
            SecurePrefs.setAppLockEnabled(this, false)
            hideAppLockOverlay()
            showNotice(errMsg ?: "App lock not enabled — verification cancelled.")
        } else if (SecurePrefs.isAppLockEnabled(this)) {
            showAppLockOverlay()
        }
    }

    @Suppress("DEPRECATION")
    private fun launchKeyguardFallback() {
        val km = getSystemService(Context.KEYGUARD_SERVICE) as? KeyguardManager
        val intent = km?.createConfirmDeviceCredentialIntent(
            "Unlock FlapGuard",
            "Verify your identity to access patient data"
        )
        if (intent != null) {
            suppressNextAppLock = true
            deviceCredentialLauncher.launch(intent)
        } else {
            onAppUnlockFailedOrCancelled("Phone lock screen is unavailable.")
        }
    }

    private fun promptDeviceUnlock() {
        if (isUnlockPromptInFlight) return
        if (!isDeviceLockAvailable()) {
            onAppUnlockFailedOrCancelled("Set up a phone PIN or fingerprint in Android Settings first.")
            return
        }
        isUnlockPromptInFlight = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            try {
                val signal = CancellationSignal()
                unlockCancelSignal = signal
                val prompt = BiometricPrompt.Builder(this)
                    .setTitle("Unlock FlapGuard")
                    .setSubtitle("Verify your identity to access patient data")
                    .setAllowedAuthenticators(
                        BiometricManager.Authenticators.BIOMETRIC_STRONG or
                            BiometricManager.Authenticators.BIOMETRIC_WEAK or
                            BiometricManager.Authenticators.DEVICE_CREDENTIAL
                    )
                    .build()
                prompt.authenticate(
                    signal,
                    mainExecutor,
                    object : BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) {
                            mainHandler.post {
                                isUnlockPromptInFlight = false
                                unlockCancelSignal = null
                                onAppUnlocked()
                            }
                        }

                        override fun onAuthenticationError(errorCode: Int, errString: CharSequence?) {
                            mainHandler.post {
                                isUnlockPromptInFlight = false
                                unlockCancelSignal = null
                                if (!isAppLocked && !pendingEnableAppLock) return@post
                                if (errorCode == BiometricPrompt.BIOMETRIC_ERROR_NO_BIOMETRICS ||
                                    errorCode == BiometricPrompt.BIOMETRIC_ERROR_HW_UNAVAILABLE ||
                                    errorCode == BiometricPrompt.BIOMETRIC_ERROR_HW_NOT_PRESENT
                                ) {
                                    launchKeyguardFallback()
                                } else {
                                    onAppUnlockFailedOrCancelled(errString?.toString())
                                }
                            }
                        }
                    }
                )
            } catch (_: Exception) {
                isUnlockPromptInFlight = false
                unlockCancelSignal = null
                launchKeyguardFallback()
            }
        } else {
            launchKeyguardFallback()
        }
    }

    private fun formatDisplayName(raw: String): String {
        val t = raw.trim()
        if (t.isEmpty()) return t
        return if (t == t.uppercase(Locale.US) && t.any { it.isLetter() }) {
            t.lowercase(Locale.US).split(Regex("\\s+")).joinToString(" ") { w ->
                w.replaceFirstChar { c -> c.titlecase(Locale.US) }
            }
        } else {
            t
        }
    }

    private fun showOnCallPhoneDialog() {
        val dp = { v: Int -> (v * resources.displayMetrics.density).toInt() }
        val wrap = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(22), dp(10), dp(22), dp(4))
        }
        val input = android.widget.EditText(this).apply {
            hint = "+91 98765 43210"
            inputType = android.text.InputType.TYPE_CLASS_PHONE
            setText(userPhone)
            setTextColor(ContextCompat.getColor(this@DashboardActivity, R.color.fg_text_primary))
            setHintTextColor(ContextCompat.getColor(this@DashboardActivity, R.color.fg_text_muted))
            setPadding(dp(12), dp(10), dp(12), dp(10))
            setBackgroundResource(R.drawable.bg_numeric_well)
        }
        wrap.addView(input)

        fun savePhone(rawVal: String) {
            beginSync()
            executor.execute {
                val res = ApiClient.request(
                    serverUrl(),
                    "/mobile/profile/contact",
                    "POST",
                    JSONObject().put("phone_number", rawVal),
                    authToken
                )
                endSync()
                mainHandler.post {
                    if (res.ok) {
                        val saved = res.json.optJSONObject("user")?.optString("phone_number", "").orEmpty()
                        userPhone = if (saved == "null") "" else saved
                        getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE).edit().putString("user_phone", userPhone).apply()
                        tvOnCallPhoneSub.text = userPhone.ifBlank { "Add callback number for SBAR handoff" }
                        showNotice(res.json.optString("message", "On-call contact updated."))
                    } else {
                        showNotice(res.errorMessage)
                    }
                }
            }
        }

        val dlg = MaterialAlertDialogBuilder(this)
            .setTitle("On-Call Phone Number")
            .setMessage("Displayed on SBAR Shift Handoff so incoming ICU teams can call with one tap.")
            .setView(wrap)
            .setPositiveButton("Save") { _, _ -> savePhone(input.text?.toString()?.trim().orEmpty()) }
            .setNegativeButton("Cancel", null)
        if (userPhone.isNotBlank()) {
            dlg.setNeutralButton("Clear") { _, _ -> savePhone("") }
        }
        dlg.show()
    }

    private fun showPoliciesDialog() {
        val msg = "Clinical & Regulatory Notice:\n" +
            "FlapGuard is a research and engineering decision-support prototype trained on a synthetic OMFS benchmark. " +
            "It is NOT CDSCO-, FDA-, or CE-cleared for autonomous diagnosis. Always confirm findings clinically at bedside.\n\n" +
            "Privacy & Security:\n" +
            "• Android Fingerprint / PIN AppLock & Screen Privacy protect bedside screens.\n" +
            "• Account deletion includes a 30-day recovery window before permanent PII anonymization.\n\n" +
            "Software License:\n" +
            "MIT License — Copyright (c) 2026 Chanikya Mysur."
        MaterialAlertDialogBuilder(this)
            .setTitle("FlapGuard Policies & MIT License")
            .setMessage(msg)
            .setPositiveButton("Close", null)
            .show()
    }

    private fun confirmSignOutOtherDevices() {
        MaterialAlertDialogBuilder(this)
            .setTitle("Sign Out Other Devices?")
            .setMessage("This immediately revokes all active FlapGuard sessions on any other phone signed into your account.")
            .setPositiveButton("Revoke Others") { _, _ ->
                beginSync()
                executor.execute {
                    val res = ApiClient.request(
                        serverUrl(),
                        "/mobile/sessions/revoke-all",
                        "POST",
                        JSONObject().put("include_current", false),
                        authToken
                    )
                    endSync()
                    mainHandler.post {
                        if (res.ok) {
                            val rotated = res.json.optString("token", "")
                            if (rotated.isNotBlank()) {
                                authToken = rotated
                                SecurePrefs.saveAuthToken(this, rotated)
                            }
                            showNotice("All other mobile sessions have been signed out.")
                        } else {
                            showNotice("Failed: ${res.errorMessage}")
                        }
                    }
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun showDeleteAccountSheet() {
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_delete_account, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        val deadlineStr = DateTimeFormatter.ofPattern("dd MMM yyyy, HH:mm", Locale.US)
            .format(LocalDateTime.now().plusDays(30))
        view.findViewById<TextView>(R.id.tv_delete_deadline_preview).text =
            "Your personal profile will be permanently deleted on $deadlineStr (30 days from now). " +
            "You can sign back in anytime before that exact time to cancel and restore your account. " +
            "Clinical ward records remain anonymized for audit safety."

        val tilPw = view.findViewById<TextInputLayout>(R.id.til_delete_password)
        val etPw = view.findViewById<TextInputEditText>(R.id.et_delete_password)
        val btnCancel = view.findViewById<MaterialButton>(R.id.btn_cancel_delete_sheet)
        val btnConfirm = view.findViewById<MaterialButton>(R.id.btn_confirm_delete_account)

        btnCancel.setOnClickListener { sheet.dismiss() }
        btnConfirm.setOnClickListener {
            tilPw.error = null
            val pw = etPw.text?.toString().orEmpty()
            if (pw.isBlank()) {
                tilPw.error = "Enter your password"
                return@setOnClickListener
            }
            btnConfirm.isEnabled = false
            executor.execute {
                val res = ApiClient.request(
                    serverUrl(),
                    "/mobile/account/delete",
                    "POST",
                    JSONObject().put("password", pw),
                    authToken
                )
                mainHandler.post {
                    btnConfirm.isEnabled = true
                    if (res.ok) {
                        sheet.dismiss()
                        AlertMonitorService.setEnabled(this, false)
                        AlertJobService.cancel(this)
                        NotificationHelper.clearNotifiedHistory(this)
                        SecurePrefs.clearAuthToken(this)
                        getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE).edit()
                            .remove("user_photo")
                            .apply()
                        startActivity(Intent(this, MainActivity::class.java))
                        finish()
                    } else {
                        tilPw.error = res.errorMessage
                    }
                }
            }
        }
        sheet.show()
    }

    private fun selectedChipText(group: ChipGroup): String? {
        val id = group.checkedChipId
        if (id == View.NO_ID) return null
        return group.findViewById<Chip>(id)?.text?.toString()?.trim()?.takeIf { it.isNotBlank() }
    }

    private fun showSbarHandoffSheet() {
        suppressNextAppLock = true
        val isSecure = (window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE) != 0
        val intent = Intent(this, SbarHandoffActivity::class.java).apply {
            putExtra("server_url", serverUrl())
            putExtra("auth_token", authToken)
            putExtra("flag_secure", isSecure)
        }
        sbarHandoffLauncher.launch(intent)
    }

    private fun openPatientFromAlert(alert: AlertItem) {
        val match = patientsList.firstOrNull { it.id == alert.patientId }
            ?: patientsList.firstOrNull { it.fullName.equals(alert.patientName, ignoreCase = true) }
        if (match != null) {
            showPatientDetailSheet(match)
        } else {
            showNotice("${alert.patientName} is no longer in the active ward.")
        }
    }

    private fun acknowledgeAlert(readingId: Int) {
        beginSync()
        executor.execute {
            val res = ApiClient.request(
                serverUrl(),
                "/mobile/alerts/$readingId/acknowledge",
                "POST",
                JSONObject(),
                authToken
            )
            endSync()
            mainHandler.post {
                if (res.ok) {
                    (getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).cancel(readingId)
                    showNotice("Alert marked reviewed.")
                    lastAlertsSignature = ""
                    fetchAlerts(silent = false)
                } else {
                    showNotice("Failed: ${res.errorMessage}")
                }
            }
        }
    }

    private fun acknowledgeAllAlerts() {
        val pendingIds = currentAlerts.filter { !it.acknowledged }.map { it.id }
        if (pendingIds.isEmpty()) return
        beginSync()
        executor.execute {
            for (id in pendingIds) {
                val ackRes = ApiClient.request(serverUrl(), "/mobile/alerts/$id/acknowledge", "POST", JSONObject(), authToken)
                if (ackRes.ok) {
                    (getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).cancel(id)
                }
            }
            endSync()
            mainHandler.post {
                showNotice("Marked ${pendingIds.size} alert(s) reviewed.")
                lastAlertsSignature = ""
                fetchAlerts(silent = false)
            }
        }
    }

    private fun fetchProfileStats() {
        executor.execute {
            val res = ApiClient.request(serverUrl(), "/mobile/profile", "GET", null, authToken)
            mainHandler.post {
                if (!res.ok) return@post
                val userObj = res.json.optJSONObject("user")
                if (userObj != null) {
                    userName = userObj.optString("full_name", userName)
                    userRole = userObj.optString("role", userRole)
                    userEmail = userObj.optString("email", userEmail)
                    val rawPhoto = userObj.optString("profile_photo", "")
                    userPhotoDataUri = if (rawPhoto == "null") "" else rawPhoto
                    getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE)
                        .edit()
                        .putString("user_photo", userPhotoDataUri)
                        .apply()
                    populateProfileHeader()
                }
                val uObj = res.json.optJSONObject("user")
                val ph = uObj?.optString("phone_number", "").orEmpty()
                if (uObj != null) {
                    userPhone = if (ph == "null") "" else ph
                    getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE).edit().putString("user_phone", userPhone).apply()
                    tvOnCallPhoneSub.text = userPhone.ifBlank { "Add callback number for SBAR handoff" }
                }
                val ver = res.json.optString("model_version", "v2.0")
                tvProfileModelBasis.text = "FlapGuard v102.0  ·  ML Model $ver  ·  MIT License\nTap for Privacy & Clinical Notice"
            }
        }
    }

    private fun showProfilePhotoOptions() {
        val items = if (userPhotoDataUri.isNotBlank()) {
            arrayOf("Choose from Gallery", "Take Photo", "Remove Photo")
        } else {
            arrayOf("Choose from Gallery", "Take Photo")
        }
        MaterialAlertDialogBuilder(this)
            .setTitle("Profile Photo")
            .setItems(items) { _, which ->
                when (which) {
                    0 -> { suppressNextAppLock = true; profileGalleryLauncher.launch("image/*") }
                    1 -> {
                        try {
                            val uri = createTempCameraUri("avatar")
                            pendingProfileCameraUri = uri
                            suppressNextAppLock = true; profileCameraLauncher.launch(uri)
                        } catch (e: Exception) {
                            showNotice("Camera unavailable: ${e.message}")
                        }
                    }
                    2 -> removeProfilePhoto()
                }
            }
            .show()
    }

    private fun uploadProfilePhotoUri(uri: Uri) {
        beginSync()
        executor.execute {
            try {
                val bmp = ImageUtils.decodeScaledRotatedBitmap(this, uri, 320)
                if (bmp == null) {
                    endSync()
                    mainHandler.post { showNotice("Could not load selected photo.") }
                    return@execute
                }
                val b64 = ImageUtils.toBase64Jpeg(bmp, 85)
                val res = ApiClient.request(
                    serverUrl(),
                    "/mobile/profile/photo",
                    "POST",
                    JSONObject().put("image_base64", b64),
                    authToken
                )
                endSync()
                mainHandler.post {
                    if (res.ok) {
                        val photo = res.json.optJSONObject("user")?.optString("profile_photo", "").orEmpty()
                        userPhotoDataUri = if (photo == "null") "" else photo
                        getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE)
                            .edit()
                            .putString("user_photo", userPhotoDataUri)
                            .apply()
                        populateProfileHeader()
                        showNotice("Profile photo updated.")
                    } else {
                        showNotice("Upload failed: ${res.errorMessage}")
                    }
                }
            } catch (e: Exception) {
                endSync()
                mainHandler.post { showNotice("Photo error: ${e.message}") }
            }
        }
    }

    private fun removeProfilePhoto() {
        beginSync()
        executor.execute {
            val res = ApiClient.request(
                serverUrl(),
                "/mobile/profile/photo",
                "POST",
                JSONObject().put("remove", true),
                authToken
            )
            endSync()
            mainHandler.post {
                if (res.ok) {
                    userPhotoDataUri = ""
                    getSharedPreferences(ApiClient.PREFS_NAME, Context.MODE_PRIVATE)
                        .edit()
                        .remove("user_photo")
                        .apply()
                    populateProfileHeader()
                    showNotice("Profile photo removed.")
                } else {
                    showNotice("Failed: ${res.errorMessage}")
                }
            }
        }
    }

    private fun showLogOutcomeSheet() {
        if (patientsList.isEmpty()) {
            showNotice("Enroll a patient in the Ward tab first.")
            return
        }
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_log_outcome, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        val spPatient = view.findViewById<Spinner>(R.id.spinner_outcome_patient_sheet)
        spPatient.adapter = ArrayAdapter(
            this,
            android.R.layout.simple_spinner_dropdown_item,
            patientsList.map { "${it.fullName} (${it.mrn})" }
        )
        if (selectedPatientIndex in patientsList.indices) {
            spPatient.setSelection(selectedPatientIndex)
        }

        val optNormal = view.findViewById<MaterialCardView>(R.id.chip_outcome_normal)
        val optVenous = view.findViewById<MaterialCardView>(R.id.chip_outcome_venous)
        val optArterial = view.findViewById<MaterialCardView>(R.id.chip_outcome_arterial)
        val chkNormal = view.findViewById<TextView>(R.id.tv_check_normal)
        val chkVenous = view.findViewById<TextView>(R.id.tv_check_venous)
        val chkArterial = view.findViewById<TextView>(R.id.tv_check_arterial)
        val density = resources.displayMetrics.density
        val options = listOf(
            Triple(optNormal, chkNormal, Triple("Normal", R.color.fg_success, R.color.fg_success_bg)),
            Triple(optVenous, chkVenous, Triple("Venous Compromise", R.color.fg_warning, R.color.fg_warning_bg)),
            Triple(optArterial, chkArterial, Triple("Arterial Compromise", R.color.fg_danger, R.color.fg_danger_bg))
        )
        var chosenOutcome = "Normal"

        fun updateOutcomeSelection() {
            val idleBg = ContextCompat.getColor(this, R.color.fg_surface)
            val idleStroke = ContextCompat.getColor(this, R.color.fg_border)
            for ((cardOpt, chkView, meta) in options) {
                val (value, strokeRes, bgRes) = meta
                val selected = (value == chosenOutcome)
                cardOpt.setCardBackgroundColor(if (selected) ContextCompat.getColor(this, bgRes) else idleBg)
                cardOpt.strokeColor = if (selected) ContextCompat.getColor(this, strokeRes) else idleStroke
                cardOpt.strokeWidth = ((if (selected) 2f else 1f) * density).toInt()
                chkView.visibility = if (selected) View.VISIBLE else View.INVISIBLE
            }
        }
        for ((cardOpt, _, meta) in options) {
            cardOpt.setOnClickListener {
                chosenOutcome = meta.first
                updateOutcomeSelection()
            }
        }
        updateOutcomeSelection()

        val etNotes = view.findViewById<EditText>(R.id.et_outcome_notes_sheet)
        val btnSave = view.findViewById<MaterialButton>(R.id.btn_save_outcome_sheet)

        btnSave.setOnClickListener {
            val patient = patientsList[spPatient.selectedItemPosition]
            val notes = etNotes.text?.toString()?.trim().orEmpty()

            btnSave.isEnabled = false
            beginSync()
            executor.execute {
                val body = JSONObject().apply {
                    put("patient_id", patient.id)
                    put("verified_outcome", chosenOutcome)
                    put("surgeon_notes", notes)
                }
                val res = ApiClient.request(serverUrl(), "/mobile/outcomes", "POST", body, authToken)
                endSync()
                mainHandler.post {
                    btnSave.isEnabled = true
                    if (res.ok) {
                        sheet.dismiss()
                        showNotice("Confirmed outcome saved for continuous learning.")
                    } else {
                        showNotice("Failed: ${res.errorMessage}")
                    }
                }
            }
        }
        sheet.show()
    }

    private fun showChangePasswordSheet() {
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_change_password, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        val tilCurr = view.findViewById<TextInputLayout>(R.id.til_curr_pw)
        val tilNew = view.findViewById<TextInputLayout>(R.id.til_new_pw)
        val etCurr = view.findViewById<TextInputEditText>(R.id.et_curr_pw)
        val etNew = view.findViewById<TextInputEditText>(R.id.et_new_pw)
        val btnUpdate = view.findViewById<MaterialButton>(R.id.btn_confirm_change_pw)

        btnUpdate.setOnClickListener {
            tilCurr.error = null
            tilNew.error = null
            val curr = etCurr.text?.toString().orEmpty()
            val next = etNew.text?.toString().orEmpty()
            if (curr.isBlank()) { tilCurr.error = "Required"; return@setOnClickListener }
            if (next.length < 8) { tilNew.error = "8+ characters"; return@setOnClickListener }

            btnUpdate.isEnabled = false
            beginSync()
            executor.execute {
                val body = JSONObject().put("current_password", curr).put("new_password", next)
                val res = ApiClient.request(serverUrl(), "/mobile/profile/password", "POST", body, authToken)
                endSync()
                mainHandler.post {
                    btnUpdate.isEnabled = true
                    if (res.ok) {
                        val rotated = res.json.optString("token", "")
                        if (rotated.isNotBlank()) {
                            authToken = rotated
                            SecurePrefs.saveAuthToken(this, rotated)
                        }
                        sheet.dismiss()
                        showNotice("Password updated.")
                    } else {
                        tilCurr.error = res.errorMessage
                    }
                }
            }
        }
        sheet.show()
    }

    private fun showConnectionModeSheet() {
        val sheet = BottomSheetDialog(this)
        val view = layoutInflater.inflate(R.layout.sheet_connection_mode, null)
        sheet.setContentView(view)
        sheet.behavior.state = BottomSheetBehavior.STATE_EXPANDED
        sheet.behavior.skipCollapsed = true

        val cloudCard = view.findViewById<MaterialCardView>(R.id.option_live_cloud)
        val usbCard = view.findViewById<MaterialCardView>(R.id.option_local_usb)

        val usb = ApiClient.isLocalUsbMode(this)
        val activeColor = Color.parseColor("#0B3B66")
        val idleColor = Color.parseColor("#E2E8F0")
        cloudCard.strokeColor = if (!usb) activeColor else idleColor
        usbCard.strokeColor = if (usb) activeColor else idleColor

        cloudCard.setOnClickListener {
            ApiClient.setLocalUsbMode(this, false)
            updateServerModeLabel()
            sheet.dismiss()
            showNotice("Switched to Live Cloud")
            syncAll()
        }
        usbCard.setOnClickListener {
            ApiClient.setLocalUsbMode(this, true)
            updateServerModeLabel()
            sheet.dismiss()
            showNotice("Switched to Local USB Viva Mode")
            syncAll()
        }
        sheet.show()
    }

    private fun loadSampleCases() {
        beginSync()
        executor.execute {
            val res = ApiClient.request(serverUrl(), "/mobile/ward/load-samples", "POST", JSONObject(), authToken)
            endSync()
            mainHandler.post {
                if (res.ok) {
                    val created = res.json.optInt("created_count", 0)
                    showNotice(if (created > 0) "Loaded $created sample cases." else "Sample cases already loaded.")
                    syncAll()
                    bottomNav.selectedItemId = R.id.nav_ward
                } else {
                    showNotice("Failed: ${res.errorMessage}")
                }
            }
        }
    }

    private fun confirmClearWard() {
        MaterialAlertDialogBuilder(this)
            .setTitle("Clear Entire Ward?")
            .setMessage("This removes all patients, readings, and alerts from the active database.")
            .setPositiveButton("Clear Ward") { _, _ ->
                beginSync()
                executor.execute {
                    val res = ApiClient.request(serverUrl(), "/mobile/ward/clear", "POST", JSONObject(), authToken)
                    endSync()
                    mainHandler.post {
                        if (res.ok) {
                            showNotice("Ward cleared.")
                            lastAlertsSignature = ""
                            syncAll()
                            bottomNav.selectedItemId = R.id.nav_ward
                        } else {
                            showNotice("Failed: ${res.errorMessage}")
                        }
                    }
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun createNotificationChannel() {
        val channel = NotificationChannel(
            "flap_alerts_channel",
            "FlapGuard Urgent Surgeon Alerts",
            NotificationManager.IMPORTANCE_HIGH
        ).apply {
            description = "Real-time venous and arterial flap compromise alerts"
            enableVibration(true)
        }
        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        manager.createNotificationChannel(channel)
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED
            ) {
                ActivityCompat.requestPermissions(
                    this,
                    arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                    1001
                )
            }
        }
    }

    private fun buildInitialsBadgeBitmap(name: String, isCritical: Boolean): Bitmap {
        val size = 128
        val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        val cx = size / 2f
        val cy = size / 2f

        val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.parseColor(if (isCritical) "#FFF1F2" else "#FFFBEB")
            style = Paint.Style.FILL
        }
        canvas.drawCircle(cx, cy, cx - 2f, bgPaint)

        val ringPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.parseColor(if (isCritical) "#FECDD3" else "#FDE68A")
            style = Paint.Style.STROKE
            strokeWidth = 4f
        }
        canvas.drawCircle(cx, cy, cx - 4f, ringPaint)

        val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.parseColor(if (isCritical) "#E11D48" else "#D97706")
            textSize = 44f
            typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD)
            textAlign = Paint.Align.CENTER
        }
        val textY = cy - (textPaint.descent() + textPaint.ascent()) / 2f
        canvas.drawText(initialsOf(name), cx, textY, textPaint)
        return bmp
    }

    private fun pushSurgeonNotification(
        id: Int,
        patientName: String,
        riskTier: String,
        predictedClass: String,
        riskScorePct: Double,
        rawMessage: String
    ) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
            != PackageManager.PERMISSION_GRANTED
        ) {
            return
        }

        val isCritical = riskTier.equals("Critical", ignoreCase = true)
        val accentColor = Color.parseColor(if (isCritical) "#E11D48" else "#D97706")

        val cleanTitle = if (predictedClass.isNotBlank()) {
            "$patientName  ·  $predictedClass"
        } else {
            "$patientName  ·  $riskTier Flap Alert"
        }

        val cleanedRaw = rawMessage
            .replace(Regex("^URGENT\\s*\\[[^]]+]:\\s*"), "")
            .trim()
        val adviceLine = if (cleanedRaw.contains("Immediate", ignoreCase = true)) {
            "Immediate bedside flap inspection advised."
        } else {
            cleanedRaw.ifBlank { "Tap to inspect bedside vitals and review." }
        }

        val riskPrefix = if (riskScorePct >= 0.0) {
            String.format(Locale.US, "%.0f%% risk", riskScorePct)
        } else {
            "$riskTier risk"
        }

        val collapsedText = "$riskPrefix — $adviceLine"
        val expandedText = "$riskPrefix ($riskTier)\n$adviceLine"

        // Tap notification -> open FlapGuard AI straight to the Alerts tab
        val openIntent = Intent(this, DashboardActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP
            putExtra("open_tab", "alerts")
            putExtra(AlertActionReceiver.EXTRA_ALERT_ID, id)
        }
        val openPendingIntent = PendingIntent.getActivity(
            this,
            id * 10 + 1,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        // Inline "Mark Reviewed" action directly from notification shade / lock screen
        val reviewIntent = Intent(this, AlertActionReceiver::class.java).apply {
            action = AlertActionReceiver.ACTION_MARK_REVIEWED
            putExtra(AlertActionReceiver.EXTRA_ALERT_ID, id)
        }
        val reviewPendingIntent = PendingIntent.getBroadcast(
            this,
            id * 10 + 2,
            reviewIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val notification = NotificationCompat.Builder(this, "flap_alerts_channel")
            .setSmallIcon(R.drawable.ic_stat_flapguard)
            .setLargeIcon(buildInitialsBadgeBitmap(patientName, isCritical))
            .setColor(accentColor)
            .setSubText(if (isCritical) "Critical Alert" else "$riskTier Priority")
            .setContentTitle(cleanTitle)
            .setContentText(collapsedText)
            .setStyle(
                NotificationCompat.BigTextStyle()
                    .setBigContentTitle(cleanTitle)
                    .bigText(expandedText)
            )
            .setContentIntent(openPendingIntent)
            .addAction(0, "Inspect", openPendingIntent)
            .addAction(0, "Mark Reviewed", reviewPendingIntent)
            .setCategory(NotificationCompat.CATEGORY_ALARM)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setGroup("flapguard_urgent_alerts")
            .setAutoCancel(true)
            .build()

        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        manager.notify(id, notification)
    }
}
