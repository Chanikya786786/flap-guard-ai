@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package com.flapguard.v2.ui.components

import com.flapguard.v2.ui.theme.clinicalGreen
import com.flapguard.v2.ui.theme.clinicalAmber
import com.flapguard.v2.ui.theme.clinicalRed
import androidx.compose.foundation.BorderStroke
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.Base64
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.flapguard.v2.domain.ClinicalMath
import com.flapguard.v2.security.SessionVault
import com.flapguard.v2.ui.MainViewModel
import com.flapguard.v2.ui.UiState
import com.flapguard.v2.ui.theme.ClinicalAmber
import com.flapguard.v2.ui.theme.ClinicalGreen
import com.flapguard.v2.ui.theme.ClinicalRed
import java.io.ByteArrayOutputStream
import kotlin.math.min

fun decodeDataUrlBitmap(dataUrl: String?): Bitmap? {
    if (dataUrl.isNullOrBlank()) return null
    val idx = dataUrl.indexOf("base64,")
    if (idx < 0) return null
    return try {
        val bytes = Base64.decode(dataUrl.substring(idx + 7), Base64.DEFAULT)
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    } catch (_: Exception) {
        null
    }
}

private fun encodeAvatarUriToDataUrl(context: Context, uri: Uri, maxDim: Int = 256): String? {
    return try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        var sample = 1
        while (min(bounds.outWidth, bounds.outHeight) / sample > maxDim * 2) sample *= 2
        val opts = BitmapFactory.Options().apply { inSampleSize = sample }
        val decoded = context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) }
            ?: return null
        val side = min(decoded.width, decoded.height)
        val x = (decoded.width - side) / 2
        val y = (decoded.height - side) / 2
        val cropped = Bitmap.createBitmap(decoded, x, y, side, side)
        if (cropped !== decoded) decoded.recycle()
        val finalDim = min(maxDim, side)
        val scaled = if (side > finalDim) Bitmap.createScaledBitmap(cropped, finalDim, finalDim, true) else cropped
        if (scaled !== cropped) cropped.recycle()
        val out = ByteArrayOutputStream()
        scaled.compress(Bitmap.CompressFormat.JPEG, 85, out)
        scaled.recycle()
        "data:image/jpeg;base64," + Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    } catch (_: Exception) {
        null
    }
}

@Composable
fun AvatarCircle(
    name: String,
    avatarDataUrl: String?,
    size: Dp = 36.dp,
    onClick: (() -> Unit)? = null,
) {
    val bmp = remember(avatarDataUrl) { decodeDataUrlBitmap(avatarDataUrl) }
    val mod = Modifier
        .size(size)
        .clip(CircleShape)
        .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.14f))
        .let { if (onClick != null) it.clickable { onClick() } else it }

    Box(modifier = mod, contentAlignment = Alignment.Center) {
        if (bmp != null) {
            Image(
                bitmap = bmp.asImageBitmap(),
                contentDescription = name,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        } else {
            Text(
                ClinicalMath.getInitials(name),
                color = MaterialTheme.colorScheme.primary,
                fontWeight = FontWeight.Bold,
                fontSize = if (size >= 52.dp) 18.sp else 13.sp,
            )
        }
    }
}

@Composable
fun TeamOpsTab(state: UiState, vm: MainViewModel) {
    val user = state.user ?: return
    var subTab by remember { mutableStateOf(0) } // 0=SBAR, 1=Team, 2=Audit & ML
    val ctx = LocalContext.current

    Column(modifier = Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(selected = subTab == 0, onClick = { subTab = 0 }, label = { Text("Handoff") })
            FilterChip(selected = subTab == 1, onClick = { subTab = 1 }, label = { Text("Team (${state.members.size})") })
            FilterChip(selected = subTab == 2, onClick = { subTab = 2 }, label = { Text("AI & Log") })
        }

        LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(bottom = 24.dp)) {
            if (subTab == 0) {
                item {
                    Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(14.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f).padding(end = 12.dp)) {
                                Text("Shift Handoffs", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                Text("Requires two different clinicians to create and sign off a shift", fontSize = 11.5.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            Button(onClick = { vm.createHandoff() }) { Text("Create Handoff", fontSize = 12.sp) }
                        }
                    }
                }
                if (state.handoffs.isEmpty()) {
                    item {
                        Card(modifier = Modifier.fillMaxWidth()) {
                            Text("No shift handoffs recorded yet.", modifier = Modifier.padding(18.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                } else {
                    items(state.handoffs.take(10), key = { it.id }) { h ->
                        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(14.dp)) {
                            Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                    Column {
                                        Text(
                                            if (h.acknowledgedAt != null) "Signed Off" else "Awaiting Incoming Sign-Off",
                                            color = if (h.acknowledgedAt != null) clinicalGreen() else clinicalAmber(),
                                            fontWeight = FontWeight.Bold,
                                            fontSize = 12.sp,
                                        )
                                        Text(ClinicalMath.formatLocalTimestamp(h.createdAt), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    }
                                    TextButton(onClick = {
                                        val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                                        cm.setPrimaryClip(ClipData.newPlainText("SBAR", h.sbarText))
                                    }) {
                                        Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(14.dp))
                                        Spacer(Modifier.width(4.dp))
                                        Text("Copy", fontSize = 12.sp)
                                    }
                                }
                                Text(h.sbarText, fontSize = 12.sp)
                                if (h.acknowledgedAt == null) {
                                    val isSelf = h.outgoingUserId == user.id
                                    if (isSelf) {
                                        Surface(
                                            shape = RoundedCornerShape(10.dp),
                                            color = MaterialTheme.colorScheme.surfaceVariant,
                                        ) {
                                            Text(
                                                "Waiting for Incoming Clinician",
                                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                                fontSize = 12.sp,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            )
                                        }
                                    } else {
                                        Button(onClick = { vm.signOffHandoff(h.id) }) { Text("Accept & Sign Off") }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if (subTab == 1) {
                item {
                    Text("Ward Clinicians (${state.members.size})", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                }
                items(state.members, key = { it.id }) { m ->
                    val isSelf = m.id == user.id
                    val isDeleted = m.email.endsWith("@deleted.example.com")
                    Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(14.dp)) {
                        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                AvatarCircle(name = m.fullName, avatarDataUrl = m.avatarDataUrl, size = 38.dp)
                                Column(Modifier.weight(1f)) {
                                    Text(
                                        ClinicalMath.formatClinicianName(m.fullName) + if (isSelf) " (You)" else "",
                                        fontWeight = FontWeight.SemiBold,
                                        fontSize = 14.sp,
                                    )
                                    Text(m.email, fontSize = 11.5.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                                Surface(
                                    shape = RoundedCornerShape(8.dp),
                                    color = if (m.isActive) clinicalGreen().copy(alpha = 0.14f) else MaterialTheme.colorScheme.surfaceVariant,
                                ) {
                                    Text(
                                        "${m.role} \u00b7 ${if (m.isActive) "Active" else if (isDeleted) "Deleted" else "Disabled"}",
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                                        fontSize = 11.sp,
                                        color = if (m.isActive) clinicalGreen() else MaterialTheme.colorScheme.onSurfaceVariant,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                }
                            }
                            if (user.role == "Admin" && !isSelf && !isDeleted) {
                                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                                    listOf("Surgeon", "Nurse", "Resident").forEach { r ->
                                        FilterChip(
                                            selected = m.role == r,
                                            onClick = { if (m.role != r) vm.updateMember(m.id, role = r) },
                                            label = { Text(r, fontSize = 11.sp) },
                                        )
                                    }
                                    Spacer(Modifier.weight(1f))
                                    TextButton(onClick = { vm.updateMember(m.id, isActive = !m.isActive) }) {
                                        Text(if (m.isActive) "Disable" else "Enable", color = if (m.isActive) clinicalRed() else clinicalGreen(), fontSize = 12.sp)
                                    }
                                }
                            }
                        }
                    }
                }

                if (user.role == "Admin") {
                    item {
                        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                            Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text("Single-Use Ward Invites", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    listOf("Nurse", "Resident", "Surgeon", "Admin").forEach { r ->
                                        OutlinedButton(onClick = { vm.createInvite(r) }) { Text("+ $r", fontSize = 12.sp) }
                                    }
                                }
                                var copied by remember(state.latestInvite?.inviteId) { mutableStateOf(false) }
                                state.latestInvite?.let { inv ->
                                    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant)) {
                                        Column(modifier = Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                            Text("New ${inv.role} Token (shown once)", fontWeight = FontWeight.SemiBold, fontSize = 12.sp)
                                            Text(inv.inviteToken, fontSize = 11.5.sp, color = MaterialTheme.colorScheme.primary)
                                            OutlinedButton(onClick = {
                                                val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                                                cm.setPrimaryClip(ClipData.newPlainText("FlapGuard Invite", inv.inviteToken))
                                                copied = true
                                            }) {
                                                Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(14.dp))
                                                Spacer(Modifier.width(6.dp))
                                                Text(if (copied) "Copied" else "Copy Invite Token", fontSize = 12.sp)
                                            }
                                        }
                                    }
                                }
                                state.invites.take(8).forEach { inv ->
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.SpaceBetween,
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Text("${inv.role} \u00b7 ${inv.status.uppercase()}", fontSize = 12.5.sp, fontWeight = FontWeight.Medium)
                                        if (inv.status == "active") {
                                            TextButton(onClick = { vm.revokeInvite(inv.id) }) {
                                                Text("Revoke", color = clinicalRed(), fontSize = 12.sp)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    item {
                        var wName by remember(user.wardName) { mutableStateOf(user.wardName) }
                        var wSpec by remember(user.wardSpecialty) { mutableStateOf(user.wardSpecialty) }
                        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                            Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text("Ward Settings", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                OutlinedTextField(value = wName, onValueChange = { wName = it }, label = { Text("Ward Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                                OutlinedTextField(value = wSpec, onValueChange = { wSpec = it }, label = { Text("Specialty") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                                Button(
                                    onClick = { vm.updateWardSettings(wName, wSpec) },
                                    enabled = wName.trim().length >= 2 && wSpec.trim().length >= 2,
                                ) { Text("Save Ward Settings") }
                            }
                        }
                    }
                }
            } else {
                state.modelStatus?.let { ms ->
                    item {
                        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                            Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                Text("AI Confidence & Accuracy (90% Range)", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                Text(
                                    "90% Range Accuracy: ${"%.1f".format(ms.empiricalCoverage90 * 100)}% \u00b7 Test Accuracy: ${"%.1f".format(ms.testAccuracy * 100)}%",
                                    fontSize = 12.5.sp,
                                )
                                Text("Confirmed Bedside Cases: ${ms.verifiedClinicalOutcomesCount}", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                Text("Research decision-support tool. Always confirm alerts at bedside.", fontSize = 11.5.sp, color = clinicalAmber())
                            }
                        }
                    }
                }
                state.auditVerify?.let { av ->
                    item {
                        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                            Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text("Tamper-Proof Activity Log", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                Text(
                                    if (av.valid) "All ${av.checkedEvents} activity records verified intact"
                                    else "TAMPER DETECTED at seq #${av.brokenSeq}",
                                    color = if (av.valid) clinicalGreen() else clinicalRed(),
                                    fontWeight = FontWeight.SemiBold,
                                    fontSize = 13.sp,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun ProfileTab(state: UiState, vm: MainViewModel) {
    val user = state.user ?: return
    val ctx = LocalContext.current
    var showServerDialog by remember { mutableStateOf(false) }
    var showDeleteDialog by remember { mutableStateOf(false) }

    var fullName by remember(user.fullName) { mutableStateOf(ClinicalMath.formatClinicianName(user.fullName)) }
    var phone by remember(user.phoneNumber) { mutableStateOf(user.phoneNumber.orEmpty()) }

    var curPw by remember { mutableStateOf("") }
    var newPw by remember { mutableStateOf("") }
    var confirmPw by remember { mutableStateOf("") }
    var showPw by remember { mutableStateOf(false) }
    var localPwErr by remember { mutableStateOf<String?>(null) }

    val avatarPicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) {
            val encoded = encodeAvatarUriToDataUrl(ctx, uri, 256)
            if (encoded != null) {
                vm.updateProfile(fullName, phone, avatarDataUrl = encoded)
            }
        }
    }

    LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(bottom = 24.dp)) {
        // Identity & Photo Card
        item {
            Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        AvatarCircle(name = user.fullName, avatarDataUrl = user.avatarDataUrl, size = 56.dp)
                        Column(Modifier.weight(1f)) {
                            Text(ClinicalMath.formatClinicianName(user.fullName), fontWeight = FontWeight.Bold, fontSize = 16.sp)
                            Text("${user.role} \u00b7 ${user.wardName}", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Text(user.email, fontSize = 11.5.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(onClick = { avatarPicker.launch("image/*") }) {
                            Icon(Icons.Default.PhotoCamera, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(if (user.avatarDataUrl != null) "Change Photo" else "Upload Photo", fontSize = 12.sp)
                        }
                        if (user.avatarDataUrl != null) {
                            OutlinedButton(onClick = { vm.updateProfile(fullName, phone, clearAvatar = true) }) {
                                Text("Remove", color = clinicalRed(), fontSize = 12.sp)
                            }
                        }
                    }
                }
            }
        }

        // Personal Details Card
        item {
            Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Personal Details", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                    OutlinedTextField(value = fullName, onValueChange = { fullName = it }, label = { Text("Display Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(value = phone, onValueChange = { phone = it }, label = { Text("On-Call Phone (Optional)") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    Button(
                        onClick = { vm.updateProfile(fullName, phone) },
                        enabled = !state.busy && fullName.trim().length >= 2,
                    ) { Text("Save Profile") }
                }
            }
        }

        // Change Password Card
        item {
            Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Text("Change Password", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                        TextButton(onClick = { showPw = !showPw }) { Text(if (showPw) "Hide" else "Show", fontSize = 12.sp) }
                    }
                    val vis = if (showPw) VisualTransformation.None else PasswordVisualTransformation()
                    OutlinedTextField(value = curPw, onValueChange = { curPw = it }, label = { Text("Current Password") }, visualTransformation = vis, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(value = newPw, onValueChange = { newPw = it }, label = { Text("New Password (12+ chars)") }, visualTransformation = vis, singleLine = true, modifier = Modifier.fillMaxWidth())
                    OutlinedTextField(value = confirmPw, onValueChange = { confirmPw = it }, label = { Text("Confirm New Password") }, visualTransformation = vis, singleLine = true, modifier = Modifier.fillMaxWidth())
                    localPwErr?.let { Text(it, color = clinicalRed(), fontSize = 12.sp) }
                    Button(
                        onClick = {
                            if (newPw.length < 12) {
                                localPwErr = "New password must be at least 12 characters."
                            } else if (newPw != confirmPw) {
                                localPwErr = "Passwords do not match."
                            } else {
                                localPwErr = null
                                vm.changePassword(curPw, newPw) {
                                    curPw = ""; newPw = ""; confirmPw = ""
                                }
                            }
                        },
                        enabled = !state.busy && curPw.isNotEmpty() && newPw.isNotEmpty(),
                    ) { Text("Update Password") }
                }
            }
        }

        // Active Device Sessions Card
        item {
            Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Text("Active Sessions (${state.sessions.size})", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                        if (state.sessionFamilyId != null && state.sessions.size > 1) {
                            TextButton(onClick = { vm.revokeOtherSessions() }) { Text("Sign Out Others", fontSize = 12.sp) }
                        }
                    }
                    state.sessions.forEach { s ->
                        val isCurrent = state.sessionFamilyId != null && s.familyId == state.sessionFamilyId
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(s.deviceLabel + if (isCurrent) " (This Device)" else "", fontWeight = FontWeight.Medium, fontSize = 13.sp)
                                Text(ClinicalMath.formatLocalTimestamp(s.createdAt), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            if (!isCurrent) {
                                TextButton(onClick = { vm.revokeSession(s.familyId) }) { Text("Revoke", color = clinicalRed(), fontSize = 12.sp) }
                            }
                        }
                    }
                }
            }
        }

        // Device Security (MASVS-L2) & Server Switcher
        item {
            Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp)) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Phone Security & Connection", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text("Fingerprint / Face Lock", fontWeight = FontWeight.Medium)
                            Text("Lock app when you switch away", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        Switch(checked = state.appLockEnabled, onCheckedChange = { vm.toggleAppLock(it) })
                    }
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text("Block Screenshots", fontWeight = FontWeight.Medium)
                            Text("Prevent screen captures of patient data", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        Switch(checked = state.screenPrivacyEnabled, onCheckedChange = { vm.toggleScreenPrivacy(it) })
                    }
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text("Server Connection", fontWeight = FontWeight.Medium)
                            Text(if (state.serverUrl.contains("127.0.0.1")) "Laptop USB (Demo) \u00b7 ${state.serverUrl}" else "Cloud (Internet) \u00b7 ${state.serverUrl}", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        TextButton(onClick = { showServerDialog = true }) { Text("Switch") }
                    }
                    HorizontalDivider()
                    OutlinedButton(onClick = { vm.logout() }, modifier = Modifier.fillMaxWidth()) {
                        Icon(Icons.AutoMirrored.Filled.Logout, contentDescription = null, tint = MaterialTheme.colorScheme.onSurface)
                        Spacer(Modifier.width(6.dp))
                        Text("Sign Out & Clear Phone Data", color = MaterialTheme.colorScheme.onSurface)
                    }
                    OutlinedButton(
                        onClick = { showDeleteDialog = true },
                        modifier = Modifier.fillMaxWidth(),
                        border = BorderStroke(1.dp, clinicalRed().copy(alpha = 0.55f)),
                    ) {
                        Icon(Icons.Default.DeleteForever, contentDescription = null, tint = clinicalRed())
                        Spacer(Modifier.width(6.dp))
                        Text("Delete Account", color = clinicalRed())
                    }
                }
            }
        }
    }

    if (showServerDialog) {
        var urlInput by remember { mutableStateOf(state.serverUrl) }
        AlertDialog(
            onDismissRequest = { showServerDialog = false },
            title = { Text("Choose Server Mode") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Tap Cloud for normal internet use, or Laptop USB for offline viva demos.", fontSize = 12.5.sp)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        OutlinedButton(onClick = { urlInput = SessionVault.DEFAULT_CLOUD_URL }, modifier = Modifier.weight(1f)) { Text("Cloud", fontSize = 12.sp) }
                        OutlinedButton(onClick = { urlInput = SessionVault.DEFAULT_USB_URL }, modifier = Modifier.weight(1f)) { Text("Laptop USB", fontSize = 12.sp) }
                    }
                    OutlinedTextField(value = urlInput, onValueChange = { urlInput = it }, label = { Text("Server URL") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    vm.setServerUrl(urlInput)
                    showServerDialog = false
                    vm.syncAll()
                }) { Text("Save & Sync") }
            },
            dismissButton = { TextButton(onClick = { showServerDialog = false }) { Text("Cancel") } },
        )
    }

    if (showDeleteDialog) {
        var delPw by remember { mutableStateOf("") }
        var delConfirm by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { showDeleteDialog = false },
            title = { Text("Permanently Delete Account") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        "Erases your name, email, phone, photo, and login access on all devices. Past clinical checks remain preserved in the ward medical log.",
                        fontSize = 12.5.sp,
                    )
                    OutlinedTextField(
                        value = delPw,
                        onValueChange = { delPw = it },
                        label = { Text("Current Password") },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = delConfirm,
                        onValueChange = { delConfirm = it },
                        label = { Text("Type DELETE to confirm") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            },
            confirmButton = {
                TextButton(
                    enabled = delPw.length >= 8 && delConfirm.trim() == "DELETE" && !state.busy,
                    onClick = {
                        vm.deleteAccount(delPw) {
                            showDeleteDialog = false
                        }
                    },
                ) { Text("Delete Forever", color = clinicalRed()) }
            },
            dismissButton = { TextButton(onClick = { showDeleteDialog = false }) { Text("Cancel") } },
        )
    }
}
