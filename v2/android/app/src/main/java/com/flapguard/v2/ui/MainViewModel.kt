package com.flapguard.v2.ui

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.flapguard.v2.FlapGuardApp
import com.flapguard.v2.data.remote.dto.*
import com.flapguard.v2.worker.AssessmentSyncWorker
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import com.google.gson.Gson
import retrofit2.HttpException
import java.time.Instant
import java.io.IOException

enum class MainTab { WARD, ASSESS, ALERTS, GOVERNANCE }

data class UiState(
    val initialized: Boolean = false,
    val user: UserProfileDto? = null,
    val activeTab: MainTab = MainTab.WARD,
    val serverUrl: String = "",
    val darkTheme: Boolean = false,
    val appLockEnabled: Boolean = false,
    val screenPrivacyEnabled: Boolean = true,
    val busy: Boolean = false,
    val notice: String? = null,
    val error: String? = null,
    val patients: List<PatientDto> = emptyList(),
    val selectedPatientId: String? = null,
    val selectedSeries: List<AssessmentDto> = emptyList(),
    val openAlerts: List<AlertDto> = emptyList(),
    val ackAlerts: List<AlertDto> = emptyList(),
    val handoffs: List<HandoffDto> = emptyList(),
    val modelStatus: ModelStatusDto? = null,
    val auditVerify: AuditVerifyDto? = null,
    val latestInvite: InviteResponseDto? = null,
    val pendingOutboxCount: Int = 0,
    val visionBusy: Boolean = false,
    val visionResult: VisionAnalyzeResponseDto? = null,
    val visionError: String? = null,
) {
    val selectedPatient: PatientDto?
        get() = patients.firstOrNull { it.id == selectedPatientId } ?: patients.firstOrNull()
}

class MainViewModel(application: Application) : AndroidViewModel(application) {
    private val app = application as FlapGuardApp
    private val vault = app.vault
    private val store = app.encryptedStore
    private val gson = Gson()

    private val _state = MutableStateFlow(
        UiState(
            serverUrl = vault.getServerUrl(),
            darkTheme = vault.isDarkTheme(),
            appLockEnabled = vault.isAppLockEnabled(),
            screenPrivacyEnabled = vault.isScreenPrivacyEnabled(),
        )
    )
    val state: StateFlow<UiState> = _state.asStateFlow()

    init {
        app.setSessionInvalidatedListener {
            viewModelScope.launch {
                _state.update { it.copy(user = null, error = "Session expired or revoked. Sign in again.") }
            }
        }
        restoreSession()
    }

    private fun restoreSession() {
        viewModelScope.launch {
            val savedUser = withContext(Dispatchers.IO) { vault.loadUserProfile() }
            val cachedPatients = withContext(Dispatchers.IO) { store.loadPatients() }
            val outbox = withContext(Dispatchers.IO) { store.pendingOutboxCount() }

            if (vault.hasSavedSession() && savedUser != null) {
                app.appLock.lockNowIfEnabled(vault.isAppLockEnabled(), true)
                val firstId = cachedPatients.firstOrNull()?.id
                val cachedSeries = firstId?.let { withContext(Dispatchers.IO) { store.loadSeries(it) } }.orEmpty()
                val cachedOpen = withContext(Dispatchers.IO) { loadCachedList("alerts_open", Array<AlertDto>::class.java) }
                val cachedAck = withContext(Dispatchers.IO) { loadCachedList("alerts_ack", Array<AlertDto>::class.java) }
                val cachedHandoffs = withContext(Dispatchers.IO) { loadCachedList("handoffs", Array<HandoffDto>::class.java) }
                val cachedModel = withContext(Dispatchers.IO) { loadCachedObj("model_status", ModelStatusDto::class.java) }
                val cachedAudit = withContext(Dispatchers.IO) { loadCachedObj("audit_verify", AuditVerifyDto::class.java) }
                _state.update {
                    it.copy(
                        initialized = true,
                        user = savedUser,
                        patients = cachedPatients,
                        selectedPatientId = firstId,
                        selectedSeries = cachedSeries,
                        openAlerts = cachedOpen,
                        ackAlerts = cachedAck,
                        handoffs = cachedHandoffs,
                        modelStatus = cachedModel,
                        auditVerify = cachedAudit,
                        pendingOutboxCount = outbox,
                    )
                }
                refreshSessionAndSync()
            } else {
                _state.update { it.copy(initialized = true) }
            }
        }
    }

    private fun refreshSessionAndSync() {
        viewModelScope.launch {
            try {
                val rt = vault.getRefreshToken() ?: return@launch
                val pair = withContext(Dispatchers.IO) {
                    app.currentApi().refresh(RefreshRequest(refreshToken = rt))
                }
                vault.saveTokens(pair.accessToken, pair.refreshToken)
                vault.saveUserProfile(pair.user)
                _state.update { it.copy(user = pair.user) }
                AssessmentSyncWorker.enqueue(app)
                syncAll()
            } catch (_: IOException) {
                _state.update { it.copy(notice = "Offline mode: showing encrypted local ward cache.") }
            } catch (_: Exception) {
            }
        }
    }

    fun selectTab(tab: MainTab) {
        _state.update { it.copy(activeTab = tab, error = null, notice = null) }
        if (tab == MainTab.ALERTS || tab == MainTab.GOVERNANCE) syncAll()
    }

    fun clearBanner() = _state.update { it.copy(notice = null, error = null) }

    fun setServerUrl(url: String) {
        vault.setServerUrl(url)
        app.rebuildApi()
        _state.update { it.copy(serverUrl = vault.getServerUrl(), notice = "Server switched to ${vault.getServerUrl()}") }
    }

    fun toggleDarkTheme(dark: Boolean) {
        vault.setDarkTheme(dark)
        _state.update { it.copy(darkTheme = dark) }
    }

    fun toggleAppLock(enabled: Boolean) {
        vault.setAppLockEnabled(enabled)
        _state.update { it.copy(appLockEnabled = enabled) }
    }

    fun toggleScreenPrivacy(enabled: Boolean) {
        vault.setScreenPrivacyEnabled(enabled)
        _state.update { it.copy(screenPrivacyEnabled = enabled) }
    }

    fun login(email: String, password: String) = runAuth {
        app.currentApi().login(LoginRequest(email = email.trim(), password = password))
    }

    fun registerWithInvite(inviteToken: String, fullName: String, email: String, password: String) = runAuth {
        app.currentApi().registerWithInvite(
            RegisterInviteRequest(
                inviteToken = inviteToken.trim(),
                fullName = fullName.trim(),
                email = email.trim(),
                password = password,
            )
        )
    }

    fun bootstrapWard(wardName: String, isSandbox: Boolean, fullName: String, email: String, password: String) = runAuth {
        app.currentApi().bootstrapWard(
            BootstrapWardRequest(
                wardName = wardName.trim(),
                isSandbox = isSandbox,
                adminFullName = fullName.trim(),
                adminEmail = email.trim(),
                adminPassword = password,
            )
        )
    }

    private fun runAuth(call: suspend () -> TokenPairDto) {
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null, notice = null) }
            try {
                val pair = withContext(Dispatchers.IO) { call() }
                vault.saveTokens(pair.accessToken, pair.refreshToken)
                vault.saveUserProfile(pair.user)
                _state.update { it.copy(busy = false, user = pair.user, activeTab = MainTab.WARD) }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(busy = false, error = humanError(e)) }
            }
        }
    }

    fun logout() {
        viewModelScope.launch {
            val rt = vault.getRefreshToken()
            withContext(Dispatchers.IO) {
                if (!rt.isNullOrBlank()) {
                    try {
                        app.currentApi().logout(RefreshRequest(refreshToken = rt))
                    } catch (_: Exception) {
                    }
                }
                vault.clearTokens()
                store.clearAllClinicalData()
            }
            app.appLock.onSignedOut()
            _state.update {
                UiState(
                    initialized = true,
                    serverUrl = vault.getServerUrl(),
                    darkTheme = vault.isDarkTheme(),
                    appLockEnabled = vault.isAppLockEnabled(),
                    screenPrivacyEnabled = vault.isScreenPrivacyEnabled(),
                )
            }
        }
    }

    fun syncAll() {
        val u = _state.value.user ?: return
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null) }
            try {
                val api = app.currentApi()
                val drained = withContext(Dispatchers.IO) { flushPendingOutboxNow(api) }
                val patients = withContext(Dispatchers.IO) {
                    api.listPatients().also { store.savePatients(it) }
                }
                val selId = _state.value.selectedPatientId?.takeIf { id -> patients.any { it.id == id } }
                    ?: patients.firstOrNull()?.id
                val series = if (selId != null) {
                    withContext(Dispatchers.IO) {
                        api.getPatientSeries(selId).also { store.saveSeries(selId, it) }
                    }
                } else emptyList()

                val openAl = withContext(Dispatchers.IO) { api.listAlerts("open").also { store.putCachedJson("alerts_open", gson.toJson(it)) } }
                val ackAl = withContext(Dispatchers.IO) { api.listAlerts("acknowledged").also { store.putCachedJson("alerts_ack", gson.toJson(it)) } }
                val handoffs = withContext(Dispatchers.IO) { api.listHandoffs().also { store.putCachedJson("handoffs", gson.toJson(it)) } }
                val mStat = withContext(Dispatchers.IO) { api.getModelStatus().also { store.putCachedJson("model_status", gson.toJson(it)) } }
                val audit = if (u.role == "Admin" || u.role == "Surgeon") {
                    withContext(Dispatchers.IO) { api.verifyAudit().also { store.putCachedJson("audit_verify", gson.toJson(it)) } }
                } else null
                val outbox = withContext(Dispatchers.IO) { store.pendingOutboxCount() }

                _state.update {
                    it.copy(
                        busy = false,
                        patients = patients,
                        selectedPatientId = selId,
                        selectedSeries = series,
                        openAlerts = openAl,
                        ackAlerts = ackAl,
                        handoffs = handoffs,
                        modelStatus = mStat,
                        auditVerify = audit,
                        pendingOutboxCount = outbox,
                        notice = if (drained > 0) "Synced $drained offline reading(s) to ward server." else it.notice,
                    )
                }
            } catch (e: Exception) {
                val cachedPatients = withContext(Dispatchers.IO) { store.loadPatients() }
                val selId = _state.value.selectedPatientId ?: cachedPatients.firstOrNull()?.id
                val cachedSeries = selId?.let { withContext(Dispatchers.IO) { store.loadSeries(it) } }.orEmpty()
                val cachedOpen = withContext(Dispatchers.IO) { loadCachedList("alerts_open", Array<AlertDto>::class.java) }
                val cachedAck = withContext(Dispatchers.IO) { loadCachedList("alerts_ack", Array<AlertDto>::class.java) }
                val cachedHandoffs = withContext(Dispatchers.IO) { loadCachedList("handoffs", Array<HandoffDto>::class.java) }
                val cachedModel = withContext(Dispatchers.IO) { loadCachedObj("model_status", ModelStatusDto::class.java) }
                val cachedAudit = withContext(Dispatchers.IO) { loadCachedObj("audit_verify", AuditVerifyDto::class.java) }
                val outbox = withContext(Dispatchers.IO) { store.pendingOutboxCount() }
                val offline = e is IOException
                _state.update {
                    it.copy(
                        busy = false,
                        patients = cachedPatients,
                        selectedPatientId = selId,
                        selectedSeries = cachedSeries,
                        openAlerts = cachedOpen,
                        ackAlerts = cachedAck,
                        handoffs = cachedHandoffs,
                        modelStatus = cachedModel,
                        auditVerify = cachedAudit,
                        pendingOutboxCount = outbox,
                        notice = if (offline) "Offline mode: showing encrypted local ward cache." else it.notice,
                        error = if (offline) null else humanError(e),
                    )
                }
            }
        }
    }

    fun selectPatient(patientId: String) {
        _state.update { it.copy(selectedPatientId = patientId, visionResult = null, visionError = null) }
        viewModelScope.launch {
            try {
                val series = withContext(Dispatchers.IO) {
                    app.currentApi().getPatientSeries(patientId).also { store.saveSeries(patientId, it) }
                }
                _state.update { it.copy(selectedSeries = series) }
            } catch (_: Exception) {
                val cached = withContext(Dispatchers.IO) { store.loadSeries(patientId) }
                _state.update { it.copy(selectedSeries = cached) }
            }
        }
    }

    fun enrollPatient(req: CreatePatientRequest, onDone: () -> Unit) {
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null) }
            try {
                val created = withContext(Dispatchers.IO) { app.currentApi().enrollPatient(req) }
                _state.update { it.copy(selectedPatientId = created.id, notice = "Enrolled ${created.fullName}") }
                onDone()
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(busy = false, error = humanError(e)) }
            }
        }
    }

    fun seedSandbox() {
        viewModelScope.launch {
            try {
                val res = withContext(Dispatchers.IO) { app.currentApi().seedSandbox() }
                _state.update { it.copy(notice = "Seeded ${res.seeded} synthetic sandbox cases.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun submitAssessment(patientId: String, req: CreateAssessmentRequest, onDone: () -> Unit) {
        val stampedReq = if (req.recordedAt == null) req.copy(recordedAt = Instant.now().toString()) else req
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null, notice = null) }
            try {
                val res = withContext(Dispatchers.IO) { app.currentApi().recordAssessment(patientId, stampedReq) }
                val msg = if (res.isArtifact) {
                    "Probe artifact flagged (${res.artifactReason}). Risk alarm suppressed."
                } else {
                    val pct = ((res.riskScore ?: 0.0) * 100).toInt()
                    "${res.classification} (risk $pct%, set: ${res.conformalSet.orEmpty().joinToString(", ")})"
                }
                _state.update { it.copy(busy = false, notice = msg) }
                onDone()
                syncAll()
            } catch (_: IOException) {
                withContext(Dispatchers.IO) { store.enqueueAssessment(patientId, stampedReq) }
                AssessmentSyncWorker.enqueue(app)
                val cnt = withContext(Dispatchers.IO) { store.pendingOutboxCount() }
                _state.update {
                    it.copy(
                        busy = false,
                        pendingOutboxCount = cnt,
                        notice = "Offline: saved to SQLCipher encrypted outbox ($cnt pending). Auto-sync queued.",
                    )
                }
                onDone()
            } catch (e: Exception) {
                _state.update { it.copy(busy = false, error = humanError(e)) }
            }
        }
    }

    fun voidAssessment(assessmentId: String, reason: String) {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) {
                    app.currentApi().voidAssessment(assessmentId, VoidAssessmentRequest(reason.trim()))
                }
                _state.update { it.copy(notice = "Reading marked Entered in Error (excluded from trends).") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun recordOutcome(patientId: String, diagnosis: String, method: String, notes: String) {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) {
                    app.currentApi().recordOutcome(patientId, CreateOutcomeRequest(diagnosis, method, notes.trim()))
                }
                _state.update { it.copy(notice = "Verified clinical outcome recorded.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun acknowledgeAlert(alertId: String, actionCode: String, note: String) {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) {
                    app.currentApi().acknowledgeAlert(alertId, AlertAcknowledgeRequest(actionCode, note.trim()))
                }
                _state.update { it.copy(notice = "Alert acknowledged with documented action.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun createHandoff() {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) { app.currentApi().createHandoff() }
                _state.update { it.copy(notice = "SBAR snapshot locked; awaiting incoming clinician sign-off.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun signOffHandoff(handoffId: String) {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) { app.currentApi().signOffHandoff(handoffId) }
                _state.update { it.copy(notice = "Shift handoff accepted and signed off.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun createInvite(role: String) {
        viewModelScope.launch {
            try {
                val inv = withContext(Dispatchers.IO) { app.currentApi().createInvite(CreateInviteRequest(role)) }
                val audit = withContext(Dispatchers.IO) { try { app.currentApi().verifyAudit() } catch (_: Exception) { null } }
                _state.update { it.copy(latestInvite = inv, auditVerify = audit ?: it.auditVerify, notice = "Single-use $role invite token minted.") }
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun analyzeVision(flapB64: String, controlB64: String?) {
        viewModelScope.launch {
            _state.update { it.copy(visionBusy = true, visionError = null) }
            try {
                val res = withContext(Dispatchers.IO) {
                    app.currentApi().analyzeVision(
                        VisionAnalyzeRequest(flapImageB64 = flapB64, controlImageB64 = controlB64)
                    )
                }
                _state.update { it.copy(visionBusy = false, visionResult = res) }
            } catch (e: Exception) {
                _state.update { it.copy(visionBusy = false, visionResult = null, visionError = humanError(e)) }
            }
        }
    }

    fun clearVision() {
        _state.update { it.copy(visionResult = null, visionError = null) }
    }

    private suspend fun flushPendingOutboxNow(api: com.flapguard.v2.data.remote.FlapGuardApiService): Int {
        val pending = store.listPendingOutbox()
        if (pending.isEmpty()) return 0
        var sent = 0
        for (item in pending) {
            try {
                api.recordAssessment(item.patientId, item.payload)
                store.deleteOutboxItem(item.id)
                sent++
            } catch (http: HttpException) {
                if (http.code() in 400..499 && http.code() != 401 && http.code() != 429) {
                    store.deleteOutboxItem(item.id)
                } else {
                    store.incrementRetry(item.id)
                    break
                }
            } catch (_: Exception) {
                store.incrementRetry(item.id)
                break
            }
        }
        return sent
    }

    private fun <T> loadCachedList(key: String, clazz: Class<Array<T>>): List<T> {
        val raw = store.getCachedJson(key) ?: return emptyList()
        return try {
            gson.fromJson(raw, clazz)?.toList().orEmpty()
        } catch (_: Exception) {
            emptyList()
        }
    }

    private fun <T> loadCachedObj(key: String, clazz: Class<T>): T? {
        val raw = store.getCachedJson(key) ?: return null
        return try {
            gson.fromJson(raw, clazz)
        } catch (_: Exception) {
            null
        }
    }

    private fun humanError(e: Exception): String {
        if (e is HttpException) {
            val raw = try { e.response()?.errorBody()?.string().orEmpty() } catch (_: Exception) { "" }
            val m = Regex("\"detail\"\\s*:\\s*\"([^\"]+)\"").find(raw)
            return m?.groupValues?.getOrNull(1) ?: "Server error (HTTP ${e.code()})"
        }
        return e.message ?: "Unexpected network error"
    }
}
