package com.flapguard.v2.ui

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.flapguard.v2.FlapGuardApp
import com.flapguard.v2.data.remote.dto.*
import com.flapguard.v2.worker.AssessmentSyncWorker
import com.google.gson.Gson
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import retrofit2.HttpException
import java.io.IOException
import java.time.Instant

enum class MainTab { WARD, ASSESS, ALERTS, TEAM, PROFILE }

data class UiState(
    val initialized: Boolean = false,
    val user: UserProfileDto? = null,
    val sessionFamilyId: String? = null,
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
    val members: List<WardMemberDto> = emptyList(),
    val invites: List<InviteSummaryDto> = emptyList(),
    val sessions: List<SessionInfoDto> = emptyList(),
    val modelStatus: ModelStatusDto? = null,
    val auditVerify: AuditVerifyDto? = null,
    val latestInvite: InviteResponseDto? = null,
    val pendingOutboxCount: Int = 0,
    val visionBusy: Boolean = false,
    val visionResult: VisionAnalyzeResponseDto? = null,
    val visionError: String? = null,
) {
    val selectedPatient: PatientDto?
        get() = patients.firstOrNull { it.id == selectedPatientId }
            ?: patients.firstOrNull { !it.isDischarged }
            ?: patients.firstOrNull()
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
            val famId = withContext(Dispatchers.IO) { store.getCachedJson("session_family_id") }

            if (vault.hasSavedSession() && savedUser != null) {
                app.appLock.lockNowIfEnabled(vault.isAppLockEnabled(), true)
                val firstId = cachedPatients.firstOrNull { !it.isDischarged }?.id ?: cachedPatients.firstOrNull()?.id
                val cachedSeries = firstId?.let { withContext(Dispatchers.IO) { store.loadSeries(it) } }.orEmpty()
                val cachedOpen = withContext(Dispatchers.IO) { loadCachedList("alerts_open", Array<AlertDto>::class.java) }
                val cachedAck = withContext(Dispatchers.IO) { loadCachedList("alerts_ack", Array<AlertDto>::class.java) }
                val cachedHandoffs = withContext(Dispatchers.IO) { loadCachedList("handoffs", Array<HandoffDto>::class.java) }
                val cachedMembers = withContext(Dispatchers.IO) { loadCachedList("members", Array<WardMemberDto>::class.java) }
                val cachedInvites = withContext(Dispatchers.IO) { loadCachedList("invites", Array<InviteSummaryDto>::class.java) }
                val cachedSessions = withContext(Dispatchers.IO) { loadCachedList("sessions", Array<SessionInfoDto>::class.java) }
                val cachedModel = withContext(Dispatchers.IO) { loadCachedObj("model_status", ModelStatusDto::class.java) }
                val cachedAudit = withContext(Dispatchers.IO) { loadCachedObj("audit_verify", AuditVerifyDto::class.java) }
                _state.update {
                    it.copy(
                        initialized = true,
                        user = savedUser,
                        sessionFamilyId = famId,
                        patients = cachedPatients,
                        selectedPatientId = firstId,
                        selectedSeries = cachedSeries,
                        openAlerts = cachedOpen,
                        ackAlerts = cachedAck,
                        handoffs = cachedHandoffs,
                        members = cachedMembers,
                        invites = cachedInvites,
                        sessions = cachedSessions,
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
                pair.sessionFamilyId?.let { fid -> withContext(Dispatchers.IO) { store.putCachedJson("session_family_id", fid) } }
                _state.update { it.copy(user = pair.user, sessionFamilyId = pair.sessionFamilyId ?: it.sessionFamilyId) }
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
        if (tab == MainTab.ALERTS || tab == MainTab.TEAM || tab == MainTab.PROFILE) syncAll()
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
                pair.sessionFamilyId?.let { fid -> withContext(Dispatchers.IO) { store.putCachedJson("session_family_id", fid) } }
                _state.update {
                    it.copy(
                        busy = false,
                        user = pair.user,
                        sessionFamilyId = pair.sessionFamilyId,
                        activeTab = MainTab.WARD,
                    )
                }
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

    fun deleteAccount(currentPassword: String, onDone: () -> Unit) {
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null) }
            try {
                withContext(Dispatchers.IO) {
                    app.currentApi().deleteAccount(DeleteAccountRequest(currentPassword))
                    vault.clearTokens()
                    store.clearAllClinicalData()
                }
                app.appLock.onSignedOut()
                onDone()
                _state.update {
                    UiState(
                        initialized = true,
                        serverUrl = vault.getServerUrl(),
                        darkTheme = vault.isDarkTheme(),
                        appLockEnabled = vault.isAppLockEnabled(),
                        screenPrivacyEnabled = vault.isScreenPrivacyEnabled(),
                        notice = "Your account and personal data have been permanently erased.",
                    )
                }
            } catch (e: Exception) {
                _state.update { it.copy(busy = false, error = humanError(e)) }
            }
        }
    }

    private var syncInFlight = false

    fun syncAll(silent: Boolean = false) {
        val u = _state.value.user ?: return
        if (silent && (syncInFlight || _state.value.busy)) return
        syncInFlight = true
        viewModelScope.launch {
            if (!silent) {
                _state.update { it.copy(busy = true, error = null) }
            }
            try {
                val api = app.currentApi()
                val drained = withContext(Dispatchers.IO) { flushPendingOutboxNow(api) }
                val freshUser = withContext(Dispatchers.IO) {
                    try { api.getMe().also { vault.saveUserProfile(it) } } catch (_: Exception) { u }
                }
                val patients = withContext(Dispatchers.IO) {
                    api.listPatients(includeDischarged = true).also { store.savePatients(it) }
                }
                val selId = _state.value.selectedPatientId?.takeIf { id -> patients.any { it.id == id } }
                    ?: patients.firstOrNull { !it.isDischarged }?.id
                    ?: patients.firstOrNull()?.id
                val series = if (selId != null) {
                    withContext(Dispatchers.IO) {
                        api.getPatientSeries(selId).also { store.saveSeries(selId, it) }
                    }
                } else emptyList()

                val openAl = withContext(Dispatchers.IO) { api.listAlerts("open").also { store.putCachedJson("alerts_open", gson.toJson(it)) } }
                val ackAl = withContext(Dispatchers.IO) { api.listAlerts("acknowledged").also { store.putCachedJson("alerts_ack", gson.toJson(it)) } }
                val handoffs = withContext(Dispatchers.IO) { api.listHandoffs().also { store.putCachedJson("handoffs", gson.toJson(it)) } }
                val members = withContext(Dispatchers.IO) {
                    try { api.listMembers().also { store.putCachedJson("members", gson.toJson(it)) } } catch (_: Exception) { loadCachedList("members", Array<WardMemberDto>::class.java) }
                }
                val invites = if (freshUser.role == "Admin") {
                    withContext(Dispatchers.IO) {
                        try { api.listInvites().also { store.putCachedJson("invites", gson.toJson(it)) } } catch (_: Exception) { emptyList() }
                    }
                } else emptyList()
                val sessions = withContext(Dispatchers.IO) {
                    try { api.listSessions().also { store.putCachedJson("sessions", gson.toJson(it)) } } catch (_: Exception) { emptyList() }
                }
                val mStat = withContext(Dispatchers.IO) { api.getModelStatus().also { store.putCachedJson("model_status", gson.toJson(it)) } }
                val audit = if (freshUser.role == "Admin" || freshUser.role == "Surgeon") {
                    withContext(Dispatchers.IO) { api.verifyAudit().also { store.putCachedJson("audit_verify", gson.toJson(it)) } }
                } else null
                val outbox = withContext(Dispatchers.IO) { store.pendingOutboxCount() }

                _state.update {
                    it.copy(
                        busy = if (silent) it.busy else false,
                        user = freshUser,
                        patients = patients,
                        selectedPatientId = selId,
                        selectedSeries = series,
                        openAlerts = openAl,
                        ackAlerts = ackAl,
                        handoffs = handoffs,
                        members = members,
                        invites = invites,
                        sessions = sessions,
                        modelStatus = mStat,
                        auditVerify = audit,
                        pendingOutboxCount = outbox,
                        notice = if (drained > 0) "Synced $drained offline reading(s) to ward server." else it.notice,
                    )
                }
            } catch (e: Exception) {
                if (silent) return@launch
                val cachedPatients = withContext(Dispatchers.IO) { store.loadPatients() }
                val selId = _state.value.selectedPatientId ?: cachedPatients.firstOrNull { !it.isDischarged }?.id ?: cachedPatients.firstOrNull()?.id
                val cachedSeries = selId?.let { withContext(Dispatchers.IO) { store.loadSeries(it) } }.orEmpty()
                val cachedOpen = withContext(Dispatchers.IO) { loadCachedList("alerts_open", Array<AlertDto>::class.java) }
                val cachedAck = withContext(Dispatchers.IO) { loadCachedList("alerts_ack", Array<AlertDto>::class.java) }
                val cachedHandoffs = withContext(Dispatchers.IO) { loadCachedList("handoffs", Array<HandoffDto>::class.java) }
                val cachedMembers = withContext(Dispatchers.IO) { loadCachedList("members", Array<WardMemberDto>::class.java) }
                val cachedInvites = withContext(Dispatchers.IO) { loadCachedList("invites", Array<InviteSummaryDto>::class.java) }
                val cachedSessions = withContext(Dispatchers.IO) { loadCachedList("sessions", Array<SessionInfoDto>::class.java) }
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
                        members = cachedMembers,
                        invites = cachedInvites,
                        sessions = cachedSessions,
                        modelStatus = cachedModel,
                        auditVerify = cachedAudit,
                        pendingOutboxCount = outbox,
                        notice = if (offline) "Offline mode: showing encrypted local ward cache." else it.notice,
                        error = if (offline) null else humanError(e),
                    )
                }
            } finally {
                syncInFlight = false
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

    fun updatePatient(patientId: String, req: UpdatePatientRequest, onDone: () -> Unit = {}) {
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null) }
            try {
                val updated = withContext(Dispatchers.IO) { app.currentApi().updatePatient(patientId, req) }
                val label = when (req.isDischarged) {
                    true -> "Discharged ${updated.fullName}"
                    false -> "Re-admitted ${updated.fullName}"
                    null -> "Updated ${updated.fullName}"
                }
                _state.update { it.copy(busy = false, notice = label) }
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
                _state.update { it.copy(notice = if (res.seeded > 0) "Loaded ${res.seeded} sample patients with vital histories." else "Sample patients are already loaded.") }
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
                _state.update { it.copy(notice = "Shift handoff created; awaiting incoming clinician sign-off.") }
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
                _state.update { it.copy(latestInvite = inv, notice = "Single-use $role invite token minted.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun revokeInvite(inviteId: String) {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) { app.currentApi().revokeInvite(inviteId) }
                _state.update { it.copy(notice = "Unused invite token revoked.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun updateMember(userId: String, role: String? = null, isActive: Boolean? = null) {
        viewModelScope.launch {
            try {
                val updated = withContext(Dispatchers.IO) {
                    app.currentApi().updateMember(userId, UpdateMemberRequest(role = role, isActive = isActive))
                }
                _state.update { it.copy(notice = "Updated ${updated.fullName} (${updated.role}).") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun updateWardSettings(name: String, specialty: String) {
        viewModelScope.launch {
            try {
                val updated = withContext(Dispatchers.IO) {
                    app.currentApi().updateWard(UpdateWardRequest(name.trim(), specialty.trim()))
                }
                val cur = _state.value.user
                if (cur != null) {
                    val nextUser = cur.copy(wardName = updated.name, wardSpecialty = updated.specialty)
                    withContext(Dispatchers.IO) { vault.saveUserProfile(nextUser) }
                    _state.update { it.copy(user = nextUser, notice = "Ward settings saved.") }
                }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun updateProfile(
        fullName: String,
        phoneNumber: String?,
        avatarDataUrl: String? = null,
        clearAvatar: Boolean = false,
    ) {
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null) }
            try {
                val updated = withContext(Dispatchers.IO) {
                    app.currentApi().updateMe(
                        UpdateProfileRequest(
                            fullName = fullName.trim(),
                            phoneNumber = phoneNumber?.trim()?.takeIf { it.isNotEmpty() },
                            avatarDataUrl = avatarDataUrl,
                            clearAvatar = clearAvatar,
                        )
                    )
                }
                withContext(Dispatchers.IO) { vault.saveUserProfile(updated) }
                val msg = when {
                    clearAvatar -> "Profile photo removed."
                    avatarDataUrl != null -> "Profile photo updated."
                    else -> "Profile details saved."
                }
                _state.update { it.copy(busy = false, user = updated, notice = msg) }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(busy = false, error = humanError(e)) }
            }
        }
    }

    fun changePassword(currentPassword: String, newPassword: String, onDone: () -> Unit) {
        viewModelScope.launch {
            _state.update { it.copy(busy = true, error = null) }
            try {
                val pair = withContext(Dispatchers.IO) {
                    app.currentApi().changePassword(ChangePasswordRequest(currentPassword, newPassword))
                }
                vault.saveTokens(pair.accessToken, pair.refreshToken)
                vault.saveUserProfile(pair.user)
                pair.sessionFamilyId?.let { fid -> withContext(Dispatchers.IO) { store.putCachedJson("session_family_id", fid) } }
                _state.update {
                    it.copy(
                        busy = false,
                        user = pair.user,
                        sessionFamilyId = pair.sessionFamilyId ?: it.sessionFamilyId,
                        notice = "Password updated. Other active sessions signed out.",
                    )
                }
                onDone()
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(busy = false, error = humanError(e)) }
            }
        }
    }

    fun revokeSession(familyId: String) {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) { app.currentApi().revokeSession(familyId) }
                _state.update { it.copy(notice = "Device session revoked.") }
                syncAll()
            } catch (e: Exception) {
                _state.update { it.copy(error = humanError(e)) }
            }
        }
    }

    fun revokeOtherSessions() {
        val keepId = _state.value.sessionFamilyId ?: return
        viewModelScope.launch {
            try {
                val res = withContext(Dispatchers.IO) {
                    app.currentApi().revokeOtherSessions(RevokeOtherSessionsRequest(keepId))
                }
                _state.update { it.copy(notice = "Signed out ${res.revokedCount} other device session(s).") }
                syncAll()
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
            val strMatch = Regex("\"detail\"\\s*:\\s*\"([^\"]+)\"").find(raw)
            if (strMatch != null) return strMatch.groupValues[1]
            val arrMatch = Regex("\"msg\"\\s*:\\s*\"([^\"]+)\"").find(raw)
            if (arrMatch != null) return arrMatch.groupValues[1].removePrefix("Value error, ")
            return "Server error (HTTP ${e.code()})"
        }
        if (e is java.net.ConnectException || (e is IOException && (e.message?.contains("127.0.0.1") == true || e.message?.contains("Failed to connect") == true))) {
            return if (_state.value.serverUrl.contains("127.0.0.1")) {
                "Cannot reach Laptop USB server. Start START_DEMO.ps1 on your laptop and ensure USB debugging is connected."
            } else {
                "Cannot reach ward server. Check internet connection or switch to Laptop USB."
            }
        }
        return e.message ?: "Unexpected network error"
    }
}
