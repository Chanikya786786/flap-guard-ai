@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package com.flapguard.v2.ui

import java.util.Locale
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.ui.platform.LocalLifecycleOwner
import kotlinx.coroutines.delay
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.flapguard.v2.R
import com.flapguard.v2.data.remote.dto.*
import com.flapguard.v2.domain.ClinicalMath
import com.flapguard.v2.security.SessionVault
import com.flapguard.v2.ui.components.AvatarCircle
import com.flapguard.v2.ui.components.ProfileTab
import com.flapguard.v2.ui.components.TeamOpsTab
import com.flapguard.v2.ui.components.TimeScaledTrendCanvas
import com.flapguard.v2.ui.components.VisionReticleSection
import com.flapguard.v2.ui.theme.*
import kotlin.math.roundToInt

private val ACTION_CODES = listOf(
    "bedside_normal" to "Bedside Exam Normal",
    "probe_repositioned" to "Probe Repositioned",
    "attending_notified" to "Attending Notified",
    "or_takeback_initiated" to "OR Take-Back Initiated",
    "anticoagulation_adjusted" to "Anticoagulation Adjusted",
    "other" to "Other Documented Action",
)

private val FLAP_PRESETS = listOf(
    "Radial Forearm Free Flap",
    "Fibula Osteocutaneous Flap",
    "Anterolateral Thigh (ALT) Flap",
    "DCIA Flap",
    "Other / Custom",
)

@Composable
fun FlapGuardRoot(
    vm: MainViewModel,
    isAppLocked: Boolean,
    onRequestUnlock: () -> Unit,
) {
    val state by vm.state.collectAsState()

    FlapGuardTheme(darkTheme = state.darkTheme) {
        Box(modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
            if (!state.initialized) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator()
                }
            } else if (state.user == null) {
                AuthScreen(state = state, vm = vm)
            } else {
                AuthenticatedShell(state = state, vm = vm)
            }

            if (isAppLocked && state.user != null) {
                AppLockOverlay(onRequestUnlock = onRequestUnlock)
            }
        }
    }
}

@Composable
private fun AppLockOverlay(onRequestUnlock: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(14.dp),
            modifier = Modifier.padding(32.dp),
        ) {
            Icon(Icons.Default.Lock, contentDescription = "Locked", modifier = Modifier.size(48.dp), tint = MaterialTheme.colorScheme.primary)
            Text("FlapGuard Locked", fontSize = 22.sp, fontWeight = FontWeight.Bold)
            Text(
                "Verify your fingerprint or device PIN to access patient data.",
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 14.sp,
            )
            Button(onClick = onRequestUnlock, shape = RoundedCornerShape(14.dp)) {
                Text("Unlock with Biometrics")
            }
        }
    }
}

@Composable
private fun AuthScreen(state: UiState, vm: MainViewModel) {
    var mode by remember { mutableStateOf(0) }
    var email by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var fullName by remember { mutableStateOf("") }
    var inviteToken by remember { mutableStateOf("") }
    var wardName by remember { mutableStateOf("OMFS Microsurgery ICU") }
    var isSandbox by remember { mutableStateOf(false) }
    var showServerDialog by remember { mutableStateOf(false) }
    var showPoliciesDialog by remember { mutableStateOf(false) }
    var showPassword by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 22.dp, vertical = 36.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Image(painter = painterResource(R.drawable.ic_brand_v2), contentDescription = "FlapGuard", modifier = Modifier.size(56.dp))
        Text("FlapGuard", fontSize = 26.sp, fontWeight = FontWeight.Bold)
        Text("Free-Flap Clinical Monitor", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)

        if (SessionVault.isLikelyRooted()) {
            Card(colors = CardDefaults.cardColors(containerColor = ClinicalAmber.copy(alpha = 0.14f))) {
                Text(
                    "Security Notice: Rooted device indicators detected. Avoid storing real PHI on compromised devices.",
                    color = clinicalAmber(),
                    fontSize = 12.sp,
                    modifier = Modifier.padding(12.dp),
                )
            }
        }

        Card(
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(22.dp),
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        ) {
            Column(modifier = Modifier.padding(18.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(12.dp))
                        .padding(3.dp),
                ) {
                    listOf("Sign In", "Join Ward", "New Ward").forEachIndexed { idx, label ->
                        val active = mode == idx
                        TextButton(
                            onClick = {
                                mode = idx
                                vm.clearBanner()
                            },
                            modifier = Modifier
                                .weight(1f)
                                .background(if (active) MaterialTheme.colorScheme.surface else Color.Transparent, RoundedCornerShape(9.dp)),
                        ) {
                            Text(
                                label,
                                fontSize = 12.5.sp,
                                fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
                                color = if (active) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }

                if (mode == 2) {
                    OutlinedTextField(value = wardName, onValueChange = { wardName = it }, label = { Text("Ward Name") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = isSandbox, onCheckedChange = { isSandbox = it })
                        Text("Demo / Practice Ward (lets you load sample patients)", fontSize = 12.5.sp)
                    }
                }
                if (mode == 1) {
                    OutlinedTextField(value = inviteToken, onValueChange = { inviteToken = it }, label = { Text("Ward Invite Code") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
                }
                if (mode != 0) {
                    OutlinedTextField(value = fullName, onValueChange = { fullName = it }, label = { Text("Full Name") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
                }
                OutlinedTextField(value = email, onValueChange = { email = it }, label = { Text("Hospital Email") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    label = { Text(if (mode == 0) "Password" else "Password (12+ chars)") },
                    visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
                    trailingIcon = {
                        IconButton(onClick = { showPassword = !showPassword }) {
                            Icon(
                                if (showPassword) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                                contentDescription = if (showPassword) "Hide password" else "Show password",
                            )
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                )

                state.error?.let {
                    Text(it, color = MaterialTheme.colorScheme.error, fontSize = 12.5.sp)
                }

                Button(
                    onClick = {
                        when (mode) {
                            0 -> vm.login(email, password)
                            1 -> vm.registerWithInvite(inviteToken, fullName, email, password)
                            else -> vm.bootstrapWard(wardName, isSandbox, fullName, email, password)
                        }
                    },
                    enabled = !state.busy,
                    modifier = Modifier.fillMaxWidth().height(50.dp),
                    shape = RoundedCornerShape(14.dp),
                ) {
                    Text(
                        if (state.busy) "Authenticating..."
                        else when (mode) {
                            0 -> "Sign In"
                            1 -> "Join Ward"
                            else -> "Create Ward"
                        },
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
        }

        TextButton(onClick = { showServerDialog = true }) {
            Text("Server: ${if (state.serverUrl.contains("127.0.0.1")) "Laptop USB (Demo)" else "Cloud (Internet)"}  \u00b7  Switch", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            "Research Prototype \u00b7 Not CDSCO/FDA/CE Cleared\nMIT License \u00b7 Tap for Privacy & Clinical Notice",
            fontSize = 11.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.clickable { showPoliciesDialog = true },
        )
    }

    if (showServerDialog) {
        var urlInput by remember { mutableStateOf(state.serverUrl) }
        AlertDialog(
            onDismissRequest = { showServerDialog = false },
            title = { Text("Server Connection") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Tap Cloud for normal internet use, or Laptop USB for offline viva demos.", fontSize = 12.5.sp)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        OutlinedButton(onClick = { urlInput = com.flapguard.v2.security.SessionVault.DEFAULT_CLOUD_URL }, modifier = Modifier.weight(1f)) { Text("Cloud", fontSize = 12.sp) }
                        OutlinedButton(onClick = { urlInput = com.flapguard.v2.security.SessionVault.DEFAULT_USB_URL }, modifier = Modifier.weight(1f)) { Text("Laptop USB", fontSize = 12.sp) }
                    }
                    OutlinedTextField(value = urlInput, onValueChange = { urlInput = it }, singleLine = true, modifier = Modifier.fillMaxWidth())
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    vm.setServerUrl(urlInput)
                    showServerDialog = false
                }) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { showServerDialog = false }) { Text("Cancel") } },
        )
    }

    if (showPoliciesDialog) {
        AlertDialog(
            onDismissRequest = { showPoliciesDialog = false },
            title = { Text("FlapGuard Policies & MIT License") },
            text = {
                Text(
                    "Clinical Notice: FlapGuard is a research decision-support prototype trained on a synthetic benchmark. " +
                        "It is NOT CDSCO/FDA/CE cleared. Always confirm findings clinically at bedside.\n\n" +
                        "Security: Local ward cache & offline outbox use AES-256 SQLCipher with Android Keystore keys; access tokens remain in RAM only.\n\n" +
                        "License: MIT License (c) 2026 Chanikya Mysur.",
                    fontSize = 13.sp,
                )
            },
            confirmButton = { TextButton(onClick = { showPoliciesDialog = false }) { Text("Close") } },
        )
    }
}

@Composable
private fun AuthenticatedShell(state: UiState, vm: MainViewModel) {
    val user = state.user ?: return
    var showEnrollDialog by remember { mutableStateOf(false) }
    val lifecycleOwner = LocalLifecycleOwner.current
    LaunchedEffect(user.id, lifecycleOwner) {
        lifecycleOwner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                delay(4000L)
                vm.syncAll(silent = true)
            }
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        AvatarCircle(
                            name = user.fullName,
                            avatarDataUrl = user.avatarDataUrl,
                            size = 34.dp,
                            onClick = { vm.selectTab(MainTab.PROFILE) },
                        )
                        Column {
                            Text(
                                if (user.isSandbox) "${user.wardName} (DEMO)" else user.wardName,
                                fontWeight = FontWeight.Bold,
                                fontSize = 15.sp,
                                maxLines = 1,
                            )
                            Text(
                                "${ClinicalMath.formatClinicianName(user.fullName)} \u00b7 ${user.role} \u00b7 " +
                                    (if (state.serverUrl.contains("127.0.0.1")) "USB Live" else "Cloud Live") +
                                    if (state.pendingOutboxCount > 0) " \u00b7 ${state.pendingOutboxCount} queued" else "",
                                fontSize = 11.5.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                            )
                        }
                    }
                },
                actions = {
                    IconButton(onClick = { vm.syncAll() }) {
                        Icon(Icons.Default.Sync, contentDescription = "Sync")
                    }
                    IconButton(onClick = { vm.toggleDarkTheme(!state.darkTheme) }) {
                        Icon(if (state.darkTheme) Icons.Default.LightMode else Icons.Default.DarkMode, contentDescription = "Theme")
                    }
                },
            )
        },
        bottomBar = {
            NavigationBar {
                NavigationBarItem(
                    selected = state.activeTab == MainTab.WARD,
                    onClick = { vm.selectTab(MainTab.WARD) },
                    icon = { Icon(Icons.Default.LocalHospital, contentDescription = "Ward") },
                    label = { Text("Ward", fontSize = 11.sp) },
                )
                NavigationBarItem(
                    selected = state.activeTab == MainTab.ASSESS,
                    onClick = { vm.selectTab(MainTab.ASSESS) },
                    icon = { Icon(Icons.Default.MonitorHeart, contentDescription = "Assess") },
                    label = { Text("Assess", fontSize = 11.sp) },
                )
                NavigationBarItem(
                    selected = state.activeTab == MainTab.ALERTS,
                    onClick = { vm.selectTab(MainTab.ALERTS) },
                    icon = {
                        BadgedBox(badge = {
                            if (state.openAlerts.isNotEmpty()) Badge { Text("${state.openAlerts.size}") }
                        }) { Icon(Icons.Default.Notifications, contentDescription = "Alerts") }
                    },
                    label = { Text("Alerts", fontSize = 11.sp) },
                )
                NavigationBarItem(
                    selected = state.activeTab == MainTab.TEAM,
                    onClick = { vm.selectTab(MainTab.TEAM) },
                    icon = { Icon(Icons.Default.VerifiedUser, contentDescription = "Team") },
                    label = { Text("Team", fontSize = 11.sp) },
                )
                NavigationBarItem(
                    selected = state.activeTab == MainTab.PROFILE,
                    onClick = { vm.selectTab(MainTab.PROFILE) },
                    icon = { Icon(Icons.Default.Person, contentDescription = "Profile") },
                    label = { Text("Profile", fontSize = 11.sp) },
                )
            }
        },
    ) { innerPadding ->
        Column(modifier = Modifier.fillMaxSize().padding(innerPadding).padding(horizontal = 14.dp)) {
            state.error?.let {
                Card(
                    modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
                    colors = CardDefaults.cardColors(containerColor = clinicalRed().copy(alpha = 0.14f)),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(it, color = clinicalRed(), fontSize = 12.5.sp, modifier = Modifier.weight(1f))
                        IconButton(onClick = { vm.clearBanner() }, modifier = Modifier.size(30.dp)) {
                            Icon(Icons.Default.Close, contentDescription = "Dismiss", tint = clinicalRed(), modifier = Modifier.size(16.dp))
                        }
                    }
                }
            }
            state.notice?.let {
                val isWarn = it.startsWith("Sensor issue", ignoreCase = true) || it.startsWith("Probe artifact", ignoreCase = true)
                val tone = if (isWarn) clinicalAmber() else clinicalGreen()
                Card(
                    modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
                    colors = CardDefaults.cardColors(containerColor = tone.copy(alpha = 0.14f)),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(it, color = tone, fontSize = 12.5.sp, modifier = Modifier.weight(1f))
                        IconButton(onClick = { vm.clearBanner() }, modifier = Modifier.size(30.dp)) {
                            Icon(Icons.Default.Close, contentDescription = "Dismiss", tint = tone, modifier = Modifier.size(16.dp))
                        }
                    }
                }
            }

            when (state.activeTab) {
                MainTab.WARD -> WardTab(state = state, vm = vm, onOpenEnroll = { showEnrollDialog = true })
                MainTab.ASSESS -> AssessTab(state = state, vm = vm)
                MainTab.ALERTS -> AlertsTab(state = state, vm = vm)
                MainTab.TEAM -> TeamOpsTab(state = state, vm = vm)
                MainTab.PROFILE -> ProfileTab(state = state, vm = vm)
            }
        }
    }

    if (showEnrollDialog) {
        EnrollPatientDialog(
            onDismiss = { showEnrollDialog = false },
            onEnroll = { req -> vm.enrollPatient(req) { showEnrollDialog = false } },
        )
    }
}

@Composable
private fun WardTab(state: UiState, vm: MainViewModel, onOpenEnroll: () -> Unit) {
    val user = state.user ?: return
    var voidTarget by remember { mutableStateOf<AssessmentDto?>(null) }
    var showOutcomeDialog by remember { mutableStateOf(false) }
    var showEditDialog by remember { mutableStateOf(false) }
    var showArchived by remember { mutableStateOf(false) }
    var search by remember { mutableStateOf("") }

    val activePatients = remember(state.patients) { state.patients.filter { !it.isDischarged } }
    val archivedPatients = remember(state.patients) { state.patients.filter { it.isDischarged } }
    val dueOrBaselineCount = remember(activePatients) {
        activePatients.count {
            val k = ClinicalMath.derivePatientStatus(it).key
            k == "baseline" || k == "overdue" || k == "warning" || k == "critical"
        }
    }
    val visiblePatients = remember(activePatients, archivedPatients, showArchived, search) {
        val base = if (showArchived) archivedPatients else activePatients
        val q = search.trim().lowercase()
        if (q.isEmpty()) base else base.filter {
            it.fullName.lowercase().contains(q) || it.mrn.lowercase().contains(q) || it.flapType.lowercase().contains(q)
        }
    }

    LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp), contentPadding = PaddingValues(bottom = 24.dp)) {
        // Overview KPI Strip
        item {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                KpiMiniCard("Active", "${activePatients.size}", MaterialTheme.colorScheme.primary, Modifier.weight(1f))
                KpiMiniCard("Needs Check", "$dueOrBaselineCount", if (dueOrBaselineCount > 0) clinicalAmber() else clinicalGreen(), Modifier.weight(1f))
                KpiMiniCard("Alerts", "${state.openAlerts.size}", if (state.openAlerts.isNotEmpty()) clinicalRed() else clinicalGreen(), Modifier.weight(1f))
            }
        }

        // Active / Archived Filter + Search
        item {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FilterChip(selected = !showArchived, onClick = { showArchived = false }, label = { Text("Active (${activePatients.size})") })
                    FilterChip(selected = showArchived, onClick = { showArchived = true }, label = { Text("Archived (${archivedPatients.size})") })
                    Spacer(Modifier.weight(1f))
                    FilledTonalButton(
                        onClick = onOpenEnroll,
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                    ) {
                        Icon(Icons.Default.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("Enroll", fontSize = 12.sp, maxLines = 1)
                    }
                }
                if (state.patients.isNotEmpty()) {
                    OutlinedTextField(
                        value = search,
                        onValueChange = { search = it },
                        placeholder = { Text("Search name, MRN, flap...", fontSize = 13.sp) },
                        leadingIcon = { Icon(Icons.Default.Search, contentDescription = null, modifier = Modifier.size(18.dp)) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(12.dp),
                    )
                }
            }
        }

        if (user.isSandbox && (user.role == "Admin" || user.role == "Surgeon") && state.patients.isEmpty()) {
            item {
                OutlinedButton(onClick = { vm.seedSandbox() }, modifier = Modifier.fillMaxWidth()) {
                    Text("Load Sample Patients (Demo)")
                }
            }
        }

        if (visiblePatients.isEmpty()) {
            item {
                Card(modifier = Modifier.fillMaxWidth()) {
                    Text(
                        if (showArchived) "No discharged patients archived yet."
                        else if (search.isNotBlank()) "No active patients match \"$search\"."
                        else "No active patients in ${user.wardName} yet. Tap Enroll to add one.",
                        modifier = Modifier.padding(18.dp),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        } else {
            items(visiblePatients, key = { it.id }) { p ->
                val selected = p.id == state.selectedPatient?.id
                val st = ClinicalMath.derivePatientStatus(p)
                val badgeColor = when (st.tone) {
                    "critical" -> clinicalRed()
                    "warning" -> clinicalAmber()
                    "normal" -> clinicalGreen()
                    else -> MaterialTheme.colorScheme.onSurfaceVariant
                }
                Card(
                    modifier = Modifier.fillMaxWidth().clickable { vm.selectPatient(p.id) },
                    shape = RoundedCornerShape(16.dp),
                    colors = CardDefaults.cardColors(
                        containerColor = if (selected) MaterialTheme.colorScheme.primary.copy(alpha = 0.10f) else MaterialTheme.colorScheme.surface
                    ),
                ) {
                    Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                            Text(p.fullName, fontWeight = FontWeight.Bold, fontSize = 15.5.sp)
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = badgeColor.copy(alpha = 0.14f),
                            ) {
                                Text(
                                    st.label,
                                    color = badgeColor,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                )
                            }
                        }
                        Text("${p.flapType} \u2014 ${p.reconstructionSite}", fontSize = 13.sp)
                        val postOp = ClinicalMath.formatHoursPostOp(p.surgeryCompletedAt)
                        val metaLine = if (postOp.isNotBlank()) "${p.mrn} \u00b7 ${p.age}y \u00b7 $postOp \u00b7 Q${p.checkIntervalHours}h" else "${p.mrn} \u00b7 ${p.age}y \u00b7 Q${p.checkIntervalHours}h"
                        Text(metaLine, fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }

            state.selectedPatient?.let { patient ->
                item {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.fillMaxWidth()) {
                        Text(
                            "Selected Patient: ${patient.fullName} (${patient.mrn})",
                            fontSize = 12.5.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                            OutlinedButton(onClick = { showEditDialog = true }, modifier = Modifier.weight(1f)) {
                                Icon(Icons.Default.Edit, contentDescription = null, modifier = Modifier.size(15.dp))
                                Spacer(Modifier.width(4.dp))
                                Text("Edit", fontSize = 12.sp)
                            }
                            OutlinedButton(
                                onClick = { vm.updatePatient(patient.id, UpdatePatientRequest(isDischarged = !patient.isDischarged)) },
                                modifier = Modifier.weight(1f),
                            ) {
                                Text(if (patient.isDischarged) "Re-Admit" else "Discharge", fontSize = 12.sp)
                            }
                        }
                    }
                }

                item {
                    TimeScaledTrendCanvas(assessments = state.selectedSeries)
                }

                if (user.role == "Admin" || user.role == "Surgeon") {
                    item {
                        OutlinedButton(onClick = { showOutcomeDialog = true }, modifier = Modifier.fillMaxWidth()) {
                            Text("Log Confirmed Outcome")
                        }
                    }
                }

                item {
                    Text("Assessment Log (${state.selectedSeries.size})", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                }

                items(state.selectedSeries.reversed(), key = { it.id }) { a ->
                    Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(14.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(12.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                val title = if (a.enteredInError) "Voided" else if (a.isArtifact) "Sensor Issue" else a.classification
                                val titleColor = when {
                                    a.enteredInError -> MaterialTheme.colorScheme.onSurfaceVariant
                                    a.isArtifact -> clinicalAmber()
                                    a.classification.contains("Compromise", ignoreCase = true) -> clinicalRed()
                                    a.classification.equals("Normal", ignoreCase = true) -> clinicalGreen()
                                    else -> MaterialTheme.colorScheme.onSurface
                                }
                                val riskStr = if (!a.isArtifact && !a.enteredInError && a.riskScore != null) {
                                    " \u00b7 ${(a.riskScore * 100).roundToInt()}% (${((a.riskIntervalLow ?: 0.0) * 100).roundToInt()}-${((a.riskIntervalHigh ?: 0.0) * 100).roundToInt()}%)"
                                } else ""
                                val tsLabel = ClinicalMath.formatLocalTimestamp(a.recordedAt)
                                if (tsLabel.isNotBlank()) {
                                    Text(tsLabel, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                                Text("$title$riskStr", fontWeight = FontWeight.SemiBold, fontSize = 14.sp, color = titleColor)
                                Text(
                                    "\u0394T ${a.tempDeltaC?.let { "%.1f\u00b0C".format(Locale.US, it) } ?: "-"} \u00b7 SpO2 ${a.tissueSpo2Pct?.let { "%.1f%%".format(Locale.US, it) } ?: "-"} \u00b7 Doppler ${a.dopplerFlowCms?.let { "%.1f cm/s".format(Locale.US, it) } ?: "-"}",
                                    fontSize = 12.sp,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                if (a.isArtifact && !a.artifactReason.isNullOrBlank()) {
                                    Text(a.artifactReason, fontSize = 11.5.sp, color = clinicalAmber())
                                }
                                if (!a.conformalSet.isNullOrEmpty() && !a.isArtifact && !a.enteredInError) {
                                    Text("90% AI Range: ${a.conformalSet.joinToString(" / ")}", fontSize = 11.5.sp, color = MaterialTheme.colorScheme.primary)
                                }
                                if (a.enteredInError && !a.voidReason.isNullOrBlank()) {
                                    Text("Void reason: ${a.voidReason}", fontSize = 11.5.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                            }
                            if (!a.enteredInError) {
                                TextButton(onClick = { voidTarget = a }) { Text("Void", fontSize = 12.sp) }
                            }
                        }
                    }
                }
            }
        }
    }

    val activePatient = state.selectedPatient
    if (showEditDialog && activePatient != null) {
        var eName by remember(activePatient.id) { mutableStateOf(activePatient.fullName) }
        var eAge by remember(activePatient.id) { mutableStateOf(activePatient.age.toString()) }
        var eFlap by remember(activePatient.id) { mutableStateOf(activePatient.flapType) }
        var eSite by remember(activePatient.id) { mutableStateOf(activePatient.reconstructionSite) }
        var eInterval by remember(activePatient.id) { mutableStateOf(activePatient.checkIntervalHours.toString()) }
        AlertDialog(
            onDismissRequest = { showEditDialog = false },
            title = { Text("Edit Patient (${activePatient.mrn})") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(value = eName, onValueChange = { eName = it }, label = { Text("Full Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(value = eAge, onValueChange = { eAge = it }, label = { Text("Age") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), modifier = Modifier.weight(1f), singleLine = true)
                        OutlinedTextField(value = eInterval, onValueChange = { eInterval = it }, label = { Text("Check (h)") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), modifier = Modifier.weight(1f), singleLine = true)
                    }
                    OutlinedTextField(value = eFlap, onValueChange = { eFlap = it }, label = { Text("Flap Type") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(value = eSite, onValueChange = { eSite = it }, label = { Text("Site") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                }
            },
            confirmButton = {
                val ageInt = eAge.trim().toIntOrNull()
                val intInt = eInterval.trim().toIntOrNull()
                val ok = eName.trim().length >= 2 && eFlap.trim().length >= 2 && eSite.trim().length >= 2 && ageInt in 0..120 && intInt in 1..24
                TextButton(
                    enabled = ok,
                    onClick = {
                        vm.updatePatient(
                            activePatient.id,
                            UpdatePatientRequest(
                                fullName = eName.trim(),
                                age = ageInt,
                                flapType = eFlap.trim(),
                                reconstructionSite = eSite.trim(),
                                checkIntervalHours = intInt,
                            ),
                        ) { showEditDialog = false }
                    },
                ) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { showEditDialog = false }) { Text("Cancel") } },
        )
    }

    voidTarget?.let { target ->
        var reason by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { voidTarget = null },
            title = { Text("Void Incorrect Entry") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Removes this entry from charts while keeping it in the activity log.", fontSize = 12.5.sp)
                    OutlinedTextField(value = reason, onValueChange = { reason = it }, label = { Text("Reason (min 5 chars)") }, modifier = Modifier.fillMaxWidth())
                }
            },
            confirmButton = {
                TextButton(
                    enabled = reason.trim().length >= 5,
                    onClick = {
                        vm.voidAssessment(target.id, reason)
                        voidTarget = null
                    },
                ) { Text("Confirm Void", color = clinicalRed()) }
            },
            dismissButton = { TextButton(onClick = { voidTarget = null }) { Text("Cancel") } },
        )
    }

    if (showOutcomeDialog && activePatient != null) {
        val pid = activePatient.id
        var diag by remember { mutableStateOf("Normal") }
        var notes by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { showOutcomeDialog = false },
            title = { Text("Record Confirmed Outcome") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf("Normal", "Venous Compromise", "Arterial Compromise").forEach { d ->
                        FilterChip(selected = diag == d, onClick = { diag = d }, label = { Text(d) })
                    }
                    OutlinedTextField(value = notes, onValueChange = { notes = it }, label = { Text("Surgeon Notes (optional)") }, modifier = Modifier.fillMaxWidth())
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    vm.recordOutcome(pid, diag, "bedside_exam", notes)
                    showOutcomeDialog = false
                }) { Text("Save Outcome") }
            },
            dismissButton = { TextButton(onClick = { showOutcomeDialog = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun KpiMiniCard(label: String, value: String, tint: Color, modifier: Modifier = Modifier) {
    Card(modifier = modifier, shape = RoundedCornerShape(14.dp)) {
        Column(modifier = Modifier.padding(10.dp), horizontalAlignment = Alignment.Start) {
            Text(value, fontWeight = FontWeight.Bold, fontSize = 18.sp, color = tint)
            Text(label, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun AssessTab(state: UiState, vm: MainViewModel) {
    val patient = state.selectedPatient
    if (patient == null) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Text("Enroll or select a patient in Ward first.", color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        return
    }
    if (patient.isDischarged) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Text("${patient.fullName} is discharged. Re-admit or select an active patient.", color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        return
    }

    var flapTemp by remember(patient.id) { mutableStateOf("") }
    var controlTemp by remember(patient.id) { mutableStateOf("") }
    var spo2 by remember(patient.id) { mutableStateOf("") }
    var doppler by remember(patient.id) { mutableStateOf("") }
    var capRefill by remember(patient.id) { mutableStateOf<String?>(null) }
    var flapTurgor by remember(patient.id) { mutableStateOf<String?>(null) }
    var pinprick by remember(patient.id) { mutableStateOf<String?>(null) }
    var artDoppler by remember(patient.id) { mutableStateOf<String?>(null) }

    val liveDeltaT = ClinicalMath.computeLiveDeltaT(flapTemp, controlTemp)
    val probeWarning = ClinicalMath.previewProbeArtifactWarning(
        flapTemp = flapTemp.toDoubleOrNull(),
        controlTemp = controlTemp.toDoubleOrNull(),
        deltaT = liveDeltaT,
        spo2 = spo2.toDoubleOrNull(),
        doppler = doppler.toDoubleOrNull(),
    )

    Column(
        modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(14.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column {
                    Text(patient.fullName, fontWeight = FontWeight.Bold, fontSize = 16.sp)
                    Text("${patient.mrn} \u00b7 ${patient.flapType}", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (liveDeltaT != null) {
                    Text(
                        "\u0394T ${"%.1f".format(liveDeltaT)}\u00b0C",
                        fontWeight = FontWeight.Bold,
                        color = if (liveDeltaT >= 1.8) ClinicalRed else ClinicalGreen,
                    )
                }
            }
        }

        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
            Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Bedside Vitals (Enter at least 2)", fontWeight = FontWeight.Bold)
                OutlinedTextField(
                    value = flapTemp, onValueChange = { flapTemp = it },
                    label = { Text("Flap Temp (\u00b0C)") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth(), singleLine = true,
                )
                OutlinedTextField(
                    value = controlTemp, onValueChange = { controlTemp = it },
                    label = { Text("Control Skin (\u00b0C)") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth(), singleLine = true,
                )
                OutlinedTextField(
                    value = spo2, onValueChange = { spo2 = it },
                    label = { Text("Tissue SpO2 (%)") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth(), singleLine = true,
                )
                OutlinedTextField(
                    value = doppler, onValueChange = { doppler = it },
                    label = { Text("Doppler Flow (cm/s)") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth(), singleLine = true,
                )

                if (probeWarning != null) {
                    Text("Sensor Check: $probeWarning", color = clinicalAmber(), fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold)
                }

                Text("Capillary Refill (Optional)", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("1-3s", "<1s Brisk", ">3s Slow", "Absent").forEach { opt ->
                        FilterChip(
                            selected = capRefill == opt,
                            onClick = { capRefill = if (capRefill == opt) null else opt },
                            label = { Text(opt, fontSize = 11.sp) },
                        )
                    }
                }

                Text("Flap Turgor", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("Soft", "Tense", "Flaccid").forEach { opt ->
                        FilterChip(
                            selected = flapTurgor == opt,
                            onClick = { flapTurgor = if (flapTurgor == opt) null else opt },
                            label = { Text(opt, fontSize = 11.sp) },
                        )
                    }
                }

                Text("Pinprick Bleeding", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("Bright Red", "Dark Rapid", "Minimal").forEach { opt ->
                        FilterChip(
                            selected = pinprick == opt,
                            onClick = { pinprick = if (pinprick == opt) null else opt },
                            label = { Text(opt, fontSize = 11.sp) },
                        )
                    }
                }

                Text("Arterial Doppler Signal", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("Tri", "Bi", "Weak", "Ven Only", "Absent").forEach { opt ->
                        FilterChip(
                            selected = artDoppler == opt,
                            onClick = { artDoppler = if (artDoppler == opt) null else opt },
                            label = { Text(opt, fontSize = 11.sp) },
                        )
                    }
                }

                VisionReticleSection(
                    patientKey = patient.id,
                    visionBusy = state.visionBusy,
                    visionResult = state.visionResult,
                    visionError = state.visionError,
                    onAnalyze = { flapB64, controlB64 -> vm.analyzeVision(flapB64, controlB64) },
                    onClearResult = { vm.clearVision() },
                )

                val passedVision = state.visionResult?.takeIf { it.qualityPassed }
                val validation = ClinicalMath.validateAssessmentInputs(
                    flapTempRaw = flapTemp,
                    controlTempRaw = controlTemp,
                    spo2Raw = spo2,
                    dopplerRaw = doppler,
                    hasPassedVision = passedVision != null,
                )
                val anyTyped = flapTemp.isNotBlank() || controlTemp.isNotBlank() || spo2.isNotBlank() || doppler.isNotBlank() || passedVision != null
                if (anyTyped && !validation.valid && validation.error != null) {
                    Text(validation.error, color = clinicalRed(), fontSize = 12.sp)
                }

                Button(
                    onClick = {
                        vm.submitAssessment(
                            patient.id,
                            CreateAssessmentRequest(
                                flapTempC = validation.flapTemp,
                                controlTempC = validation.controlTemp,
                                tissueSpo2Pct = validation.spo2,
                                dopplerFlowCms = validation.doppler,
                                capillaryRefill = capRefill,
                                flapTurgor = flapTurgor,
                                pinprickBleeding = pinprick,
                                arterialDoppler = artDoppler,
                                visualDeltaA = passedVision?.deltaA,
                                visualDeltaL = passedVision?.deltaL,
                            ),
                        ) {
                            flapTemp = ""; controlTemp = ""; spo2 = ""; doppler = ""
                            capRefill = null; flapTurgor = null; pinprick = null; artDoppler = null
                            vm.clearVision()
                        }
                    },
                    enabled = !state.busy && validation.valid,
                    modifier = Modifier.fillMaxWidth().height(50.dp),
                    shape = RoundedCornerShape(14.dp),
                ) {
                    Text(if (state.busy) "Submitting..." else "Assess Flap Risk", fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

@Composable
private fun AlertsTab(state: UiState, vm: MainViewModel) {
    var showHistory by remember { mutableStateOf(false) }
    var ackTarget by remember { mutableStateOf<AlertDto?>(null) }
    val list = if (showHistory) state.ackAlerts else state.openAlerts
    val patientMap = remember(state.patients) { state.patients.associateBy { it.id } }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.fillMaxSize()) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(selected = !showHistory, onClick = { showHistory = false }, label = { Text("Needs Action (${state.openAlerts.size})") })
            FilterChip(selected = showHistory, onClick = { showHistory = true }, label = { Text("Resolved (${state.ackAlerts.size})") })
        }

        if (list.isEmpty()) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text("No ${if (showHistory) "resolved" else "open"} clinical alerts.", color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        } else {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                items(list, key = { it.id }) { a ->
                    val pat = patientMap[a.patientId]
                    Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                Text(pat?.let { "${it.fullName} (${it.mrn})" } ?: a.etiology, fontWeight = FontWeight.Bold)
                                Text(
                                    if (a.occurrenceCount > 1) "${a.severity.uppercase()} \u00b7 x${a.occurrenceCount}" else a.severity.uppercase(),
                                    color = clinicalRed(),
                                    fontSize = 11.5.sp,
                                    fontWeight = FontWeight.Bold,
                                )
                            }
                            Text(a.summary, fontSize = 13.sp)
                            if (a.status == "open") {
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Button(onClick = { ackTarget = a }) { Text("Resolve Alert") }
                                    if (pat != null) {
                                        OutlinedButton(onClick = {
                                            vm.selectPatient(pat.id)
                                            vm.selectTab(MainTab.WARD)
                                        }) { Text("Open Chart") }
                                    }
                                }
                            } else {
                                val actionLabel = ACTION_CODES.firstOrNull { it.first == a.actionCode }?.second ?: a.actionCode ?: "Recorded"
                                val noteSuffix = a.actionNote?.takeIf { it.isNotBlank() }?.let { " - $it" }.orEmpty()
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text("Action: $actionLabel$noteSuffix", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.weight(1f))
                                    if (pat != null) {
                                        TextButton(onClick = {
                                            vm.selectPatient(pat.id)
                                            vm.selectTab(MainTab.WARD)
                                        }) { Text("Open Chart", fontSize = 12.sp) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    ackTarget?.let { target ->
        var selectedCode by remember { mutableStateOf<String?>(null) }
        var note by remember { mutableStateOf("") }
        val targetPat = patientMap[target.patientId]
        AlertDialog(
            onDismissRequest = { ackTarget = null },
            title = { Text("Resolve Clinical Alert") },
            text = {
                Column(modifier = Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (targetPat != null) {
                        Text("${targetPat.fullName} (${targetPat.mrn})", fontWeight = FontWeight.SemiBold, fontSize = 13.sp)
                    }
                    Text(target.summary, fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    HorizontalDivider(modifier = Modifier.padding(vertical = 2.dp))
                    ACTION_CODES.forEach { (code, label) ->
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier.fillMaxWidth().clickable { selectedCode = code },
                        ) {
                            RadioButton(selected = selectedCode == code, onClick = { selectedCode = code })
                            Text(label, fontSize = 13.sp)
                        }
                    }
                    OutlinedTextField(value = note, onValueChange = { note = it }, label = { Text("Clinical Note (optional)") }, modifier = Modifier.fillMaxWidth())
                }
            },
            confirmButton = {
                TextButton(
                    enabled = selectedCode != null,
                    onClick = {
                        vm.acknowledgeAlert(target.id, selectedCode!!, note)
                        ackTarget = null
                    },
                ) { Text("Confirm") }
            },
            dismissButton = { TextButton(onClick = { ackTarget = null }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun EnrollPatientDialog(onDismiss: () -> Unit, onEnroll: (CreatePatientRequest) -> Unit) {
    var mrn by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    var age by remember { mutableStateOf("") }
    var hours by remember { mutableStateOf("0") }
    var interval by remember { mutableStateOf("1") }
    var selectedFlap by remember { mutableStateOf(FLAP_PRESETS.first()) }
    var customFlap by remember { mutableStateOf("") }
    var site by remember { mutableStateOf("") }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Enroll Free-Flap Patient") },
        text = {
            Column(modifier = Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(value = mrn, onValueChange = { mrn = it }, label = { Text("MRN") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(value = name, onValueChange = { name = it }, label = { Text("Patient Full Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(value = age, onValueChange = { age = it }, label = { Text("Age (yrs)") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), modifier = Modifier.weight(1f), singleLine = true)
                    OutlinedTextField(value = hours, onValueChange = { hours = it }, label = { Text("Post-Op hrs") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal), modifier = Modifier.weight(1f), singleLine = true)
                }
                OutlinedTextField(value = interval, onValueChange = { interval = it }, label = { Text("Check Interval (hours)") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), modifier = Modifier.fillMaxWidth(), singleLine = true)
                FLAP_PRESETS.forEach { preset ->
                    FilterChip(selected = selectedFlap == preset, onClick = { selectedFlap = preset }, label = { Text(preset, fontSize = 12.sp) })
                }
                if (selectedFlap == "Other / Custom") {
                    OutlinedTextField(value = customFlap, onValueChange = { customFlap = it }, label = { Text("Custom Flap Name (e.g. DIEP)") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                }
                OutlinedTextField(value = site, onValueChange = { site = it }, label = { Text("Reconstruction Site") }, singleLine = true, modifier = Modifier.fillMaxWidth())
            }
        },
        confirmButton = {
            val resolvedFlap = if (selectedFlap == "Other / Custom") customFlap.trim() else selectedFlap
            val enrollErr = ClinicalMath.validateEnrollInputs(mrn, name, age, hours, resolvedFlap, site)
            TextButton(
                enabled = enrollErr == null,
                onClick = {
                    onEnroll(
                        CreatePatientRequest(
                            mrn = mrn.trim(),
                            fullName = name.trim(),
                            age = age.trim().toInt(),
                            flapType = resolvedFlap,
                            reconstructionSite = site.trim(),
                            hoursPostOp = hours.trim().toDouble(),
                            checkIntervalHours = interval.trim().toIntOrNull()?.coerceIn(1, 24) ?: 1,
                        )
                    )
                },
            ) { Text("Enroll") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
