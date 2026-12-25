package com.flapguard.v3

import android.Manifest
import android.content.pm.PackageManager
import android.os.Bundle
import android.util.Base64
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.flapguard.v3.audio.DopplerAudioCapture
import com.flapguard.v3.camera.DualRoiFrameSample
import com.flapguard.v3.camera.RawCapturePolicy
import com.flapguard.v3.camera.RppgFrameExtractor
import com.flapguard.v3.core.MobileConformalDecision
import com.flapguard.v3.core.MobileDischargeDecision
import com.flapguard.v3.core.MobileDopplerReport
import com.flapguard.v3.core.MobileGateDecision
import com.flapguard.v3.core.MobileRppgReport
import com.flapguard.v3.ml.OnnxPerfusionEngine
import com.flapguard.v3.network.FlapGuardSyncClient
import com.flapguard.v3.safety.FlapGuardBridge
import com.flapguard.v3.storage.ClinicalJson
import com.flapguard.v3.storage.EncryptedClinicalOutbox
import com.flapguard.v3.theme.FlapGuardTheme
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private var onnxEngine: OnnxPerfusionEngine? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Block PHI screenshots, screen recording, Recents thumbnails, non-secure displays & Android 17 Content Capture
        window.setFlags(
            WindowManager.LayoutParams.FLAG_SECURE,
            WindowManager.LayoutParams.FLAG_SECURE,
        )
        enableEdgeToEdge()

        val outbox = EncryptedClinicalOutbox.openAndroid(this)
        val syncClient = FlapGuardSyncClient()

        val modelsDir = File(filesDir, "models")
        val modelFile = File(modelsDir, "flapguard_multimodal_fp32.onnx")
        val manifestFile = File(modelsDir, "model_manifest.json")
        val expectedSha = if (manifestFile.exists()) {
            ClinicalJson.extractJsonString(manifestFile.readText(), "model_sha256")
        } else {
            null
        }
        val engineLoad = if (modelFile.exists()) {
            OnnxPerfusionEngine.loadVerified(modelFile, expectedSha, imageSize = 128)
        } else {
            null
        }
        onnxEngine = engineLoad?.getOrNull()
        val mlEngineLabel = when {
            onnxEngine != null -> "On-Device ONNX: ${onnxEngine?.modelTag}"
            engineLoad?.isFailure == true -> "ONNX Rejected (SHA-256 mismatch) · Calibrated Fallback"
            else -> "Calibrated Physiology Engine (provision models/flapguard_multimodal_fp32.onnx for ONNX)"
        }

        setContent {
            var oledDark by remember { mutableStateOf(true) }
            FlapGuardTheme(oledDark = oledDark) {
                FlapGuardBedsideScreen(
                    oledDark = oledDark,
                    onToggleTheme = { oledDark = it },
                    outbox = outbox,
                    syncClient = syncClient,
                    onnxEngine = onnxEngine,
                    mlEngineLabel = mlEngineLabel,
                )
            }
        }
    }

    override fun onDestroy() {
        onnxEngine?.close()
        onnxEngine = null
        super.onDestroy()
    }
}

@Composable
fun FlapGuardBedsideScreen(
    oledDark: Boolean,
    onToggleTheme: (Boolean) -> Unit,
    outbox: EncryptedClinicalOutbox,
    syncClient: FlapGuardSyncClient,
    onnxEngine: OnnxPerfusionEngine?,
    mlEngineLabel: String,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val queuedItems by outbox.itemsFlow.collectAsState(initial = emptyList())

    var patientId by remember { mutableStateOf("BED-01") }
    var actorId by remember { mutableStateOf("dr-alden") }
    var flapTemp by remember { mutableStateOf("34.2") }
    var ctrlTemp by remember { mutableStateOf("36.5") }
    var spo2 by remember { mutableStateOf("78.5") }
    var doppler by remember { mutableStateOf("9.2") }
    var openAlerts by remember { mutableIntStateOf(1) }

    var serverUrl by remember { mutableStateOf("http://10.0.2.2:8080") }
    var smartBearer by remember { mutableStateOf("") }
    var syncStatus by remember { mutableStateOf("FLAG_SECURE Active · Tink AES-256-GCM Ready") }

    var gateDecision by remember { mutableStateOf<MobileGateDecision?>(null) }
    var conformalDecision by remember { mutableStateOf<MobileConformalDecision?>(null) }
    var dischargeDecision by remember { mutableStateOf<MobileDischargeDecision?>(null) }
    var lastInferenceSummary by remember { mutableStateOf(mlEngineLabel) }

    var cameraEnabled by remember { mutableStateOf(false) }
    var cameraStatus by remember { mutableStateOf("CameraX RAW DNG / rPPG idle") }
    var capturedPhotoB64 by remember { mutableStateOf<String?>(null) }
    var rppgReport by remember { mutableStateOf<MobileRppgReport?>(null) }
    var dopplerReport by remember { mutableStateOf<MobileDopplerReport?>(null) }
    var audioStatus by remember { mutableStateOf("16 kHz Doppler microphone idle") }
    var imageCaptureRef by remember { mutableStateOf<ImageCapture?>(null) }
    var capturingRppg by remember { mutableStateOf(false) }
    val rppgFrames = remember { mutableListOf<DualRoiFrameSample>() }

    val cameraPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        cameraEnabled = granted
        cameraStatus = if (granted) "CameraX active (RAW DNG + 16-patch rPPG)" else "Camera permission denied"
    }

    val audioPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            scope.launch {
                audioStatus = "Recording 2s 16 kHz Doppler PCM..."
                val res = DopplerAudioCapture.recordAndAnalyze(durationSeconds = 2)
                res.onSuccess { rep ->
                    haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                    dopplerReport = rep
                    audioStatus = "Doppler PI=${"%.2f".format(rep.pulsatilityIndex)} | Centroid=${"%.0f".format(rep.spectralCentroidHz)} Hz"
                }.onFailure { err ->
                    haptic.performHapticFeedback(HapticFeedbackType.Reject)
                    audioStatus = "Doppler capture failed: ${err.message}"
                }
            }
        } else {
            audioStatus = "Microphone permission denied"
        }
    }

    Scaffold(modifier = Modifier.fillMaxSize()) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .padding(16.dp)
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("FlapGuard v3 Bedside", style = MaterialTheme.typography.headlineSmall)
                    Text(
                        "Rust UniFFI · FLAG_SECURE · CameraX RAW/rPPG · Doppler · Tink Sync",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("OLED", modifier = Modifier.padding(end = 6.dp))
                    Switch(
                        checked = oledDark,
                        onCheckedChange = {
                            haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                            onToggleTheme(it)
                        },
                    )
                }
            }

            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Physiological Gate & Mondrian Triage", style = MaterialTheme.typography.titleMedium)
                    Text(
                        lastInferenceSummary,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(
                            modifier = Modifier.heightIn(min = 48.dp),
                            onClick = {
                                haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                                flapTemp = "36.2"; ctrlTemp = "36.6"; spo2 = "95.0"; doppler = "19.5"
                            },
                        ) { Text("Normal") }
                        OutlinedButton(
                            modifier = Modifier.heightIn(min = 48.dp),
                            onClick = {
                                haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                                flapTemp = "34.0"; ctrlTemp = "36.5"; spo2 = "76.0"; doppler = "9.0"
                            },
                        ) { Text("Venous") }
                        OutlinedButton(
                            modifier = Modifier.heightIn(min = 48.dp),
                            onClick = {
                                haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                                flapTemp = "36.0"; ctrlTemp = "36.5"; spo2 = "9.0"; doppler = "18.0"
                            },
                        ) { Text("Detached") }
                    }

                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = patientId,
                            onValueChange = { patientId = it },
                            label = { Text("Patient ID") },
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedTextField(
                            value = actorId,
                            onValueChange = { actorId = it },
                            label = { Text("Clinician") },
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = flapTemp,
                            onValueChange = { flapTemp = it },
                            label = { Text("Flap °C") },
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedTextField(
                            value = ctrlTemp,
                            onValueChange = { ctrlTemp = it },
                            label = { Text("Ctrl °C") },
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = spo2,
                            onValueChange = { spo2 = it },
                            label = { Text("SpO2 %") },
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedTextField(
                            value = doppler,
                            onValueChange = { doppler = it },
                            label = { Text("Doppler cm/s") },
                            modifier = Modifier.weight(1f),
                        )
                    }

                    Button(
                        onClick = {
                            val ft = flapTemp.toDoubleOrNull()
                            val ct = ctrlTemp.toDoubleOrNull()
                            val sp = spo2.toDoubleOrNull()
                            val dp = doppler.toDoubleOrNull()
                            val gate = FlapGuardBridge.evaluateVitals(ft, ct, sp, dp)
                            gateDecision = gate
                            if (gate.status == "valid") {
                                val probs = if (onnxEngine != null) {
                                    val vitalsArr = floatArrayOf(
                                        (gate.tempDeltaC ?: 0.0).toFloat(),
                                        (gate.tissueSpo2Pct ?: 0.0).toFloat(),
                                        (gate.dopplerFlowCms ?: 0.0).toFloat(),
                                        24.0f,
                                        if (gate.tempDeltaC != null) 1.0f else 0.0f,
                                        if (gate.tissueSpo2Pct != null) 1.0f else 0.0f,
                                        if (gate.dopplerFlowCms != null) 1.0f else 0.0f,
                                        1.0f,
                                    )
                                    val rppgArr = rppgReport?.rppgFeatures?.toFloatArray() ?: FloatArray(4)
                                    val audArr = dopplerReport?.audioFeatures?.toFloatArray() ?: FloatArray(8)
                                    val out = onnxEngine.infer(
                                        vitals = vitalsArr,
                                        rppgFeatures = rppgArr,
                                        audioFeatures = audArr,
                                    )
                                    lastInferenceSummary = "${out.modelTag} · OOD=${"%.2f".format(out.oodDistance)}"
                                    out.probs
                                } else {
                                    FlapGuardBridge.computeDemoProbabilities(
                                        tempDeltaC = gate.tempDeltaC ?: 0.5,
                                        spo2Pct = gate.tissueSpo2Pct ?: 94.0,
                                        dopplerCms = gate.dopplerFlowCms ?: 18.0,
                                    )
                                }
                                val bits =
                                    (if (gate.tempDeltaC != null) 1 else 0) or
                                        (if (gate.tissueSpo2Pct != null) 2 else 0) or
                                        (if (gate.dopplerFlowCms != null) 4 else 0) or
                                        (if (capturedPhotoB64 != null) 8 else 0) or
                                        (if (rppgReport != null) 16 else 0) or
                                        (if (dopplerReport != null) 32 else 0)
                                val conf = FlapGuardBridge.evaluateMondrian(probs = probs, availableModalityBits = bits)
                                conformalDecision = conf
                                if (conf.abstainedOod || conf.conformalSet.any { it != "Normal" }) {
                                    openAlerts += 1
                                    haptic.performHapticFeedback(HapticFeedbackType.Reject)
                                } else {
                                    haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                                }
                            } else {
                                conformalDecision = null
                                haptic.performHapticFeedback(HapticFeedbackType.Reject)
                            }

                            scope.launch {
                                val queued = outbox.enqueue(
                                    patientId = patientId,
                                    actorId = actorId,
                                    hoursPostOp = 24.0,
                                    flapTempC = ft,
                                    controlTempC = ct,
                                    tissueSpo2Pct = sp,
                                    dopplerFlowCms = dp,
                                    rppgFeatures = rppgReport?.rppgFeatures,
                                    audioFeatures = dopplerReport?.audioFeatures,
                                    flapImageB64 = capturedPhotoB64,
                                )
                                syncStatus = "Sealed in Tink AES-256-GCM outbox (UUIDv7 ${queued.idempotencyKey.take(13)}...)"
                            }
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                    ) {
                        Text("Run Rust Safety Check & Seal Offline")
                    }

                    gateDecision?.let { gate ->
                        Text(
                            text = if (gate.status == "artifact") {
                                "ALARM SUPPRESSED · Artifact: ${gate.artifactCode}"
                            } else {
                                "Gate: ${gate.status} (${gate.modalityCount} modalities, ΔT=${gate.tempDeltaC ?: "N/A"}°C)"
                            },
                        )
                    }
                    conformalDecision?.let { conf ->
                        Text("Mondrian 90% Set: ${conf.conformalSet.joinToString()} | Next: ${conf.nextBestCheck ?: "None"}")
                    }
                }
            }

            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Live CameraX RAW DNG & Contactless rPPG", style = MaterialTheme.typography.titleMedium)
                    Text(cameraStatus, style = MaterialTheme.typography.bodySmall)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            modifier = Modifier.heightIn(min = 48.dp),
                            onClick = {
                                haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                                val hasPerm = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                                    PackageManager.PERMISSION_GRANTED
                                if (hasPerm) {
                                    cameraEnabled = !cameraEnabled
                                } else {
                                    cameraPermLauncher.launch(Manifest.permission.CAMERA)
                                }
                            },
                        ) {
                            Text(if (cameraEnabled) "Stop Camera" else "Start CameraX")
                        }
                        if (cameraEnabled) {
                            OutlinedButton(
                                modifier = Modifier.heightIn(min = 48.dp),
                                onClick = {
                                    val ic = imageCaptureRef ?: return@OutlinedButton
                                    val outFile = File(context.cacheDir, "flap_${System.currentTimeMillis()}.img")
                                    val opts = ImageCapture.OutputFileOptions.Builder(outFile).build()
                                    ic.takePicture(
                                        opts,
                                        ContextCompat.getMainExecutor(context),
                                        object : ImageCapture.OnImageSavedCallback {
                                            override fun onImageSaved(output: ImageCapture.OutputFileResults) {
                                                val bytes = runCatching { outFile.readBytes() }.getOrNull()
                                                if (bytes != null && bytes.size <= 3 * 1024 * 1024) {
                                                    capturedPhotoB64 = Base64.encodeToString(bytes, Base64.NO_WRAP)
                                                    haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                                                    cameraStatus = "Captured bedside flap image (${bytes.size / 1024} KB)"
                                                }
                                                outFile.delete()
                                            }

                                            override fun onError(exc: ImageCaptureException) {
                                                haptic.performHapticFeedback(HapticFeedbackType.Reject)
                                                cameraStatus = "Capture failed: ${exc.message}"
                                            }
                                        },
                                    )
                                },
                            ) { Text("Capture RAW/Photo") }
                            OutlinedButton(
                                modifier = Modifier.heightIn(min = 48.dp),
                                onClick = {
                                    haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                                    rppgFrames.clear()
                                    capturingRppg = true
                                    cameraStatus = "Sampling 90 frames for Rust AETHER rPPG..."
                                },
                            ) { Text("Scan rPPG") }
                        }
                    }

                    if (cameraEnabled) {
                        val analysisExecutor = remember { Executors.newSingleThreadExecutor() }
                        DisposableEffect(Unit) {
                            onDispose { analysisExecutor.shutdown() }
                        }
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(200.dp),
                        ) {
                            AndroidView(
                                modifier = Modifier.fillMaxSize(),
                                factory = { ctx ->
                                    PreviewView(ctx).apply {
                                        val providerFuture = ProcessCameraProvider.getInstance(ctx)
                                        providerFuture.addListener({
                                            val provider = providerFuture.get()
                                            val selector = CameraSelector.DEFAULT_BACK_CAMERA
                                            val preview = Preview.Builder().build().also {
                                                it.surfaceProvider = surfaceProvider
                                            }
                                            val cameraInfo = provider.getCameraInfo(selector)
                                            val capture = RawCapturePolicy.buildClinicalImageCapture(cameraInfo)
                                            imageCaptureRef = capture
                                            val analysis = ImageAnalysis.Builder()
                                                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                                                .build()
                                            analysis.setAnalyzer(analysisExecutor) { proxy ->
                                                try {
                                                    if (capturingRppg) {
                                                        val sample = RppgFrameExtractor.extractFromImageProxy(proxy)
                                                        rppgFrames.add(sample)
                                                        if (rppgFrames.size >= 90) {
                                                            capturingRppg = false
                                                            val (flapFlat, refFlat) = RppgFrameExtractor.packToUniFfiFlat(rppgFrames.toList())
                                                            val rep = FlapGuardBridge.analyzeRppgFlat(
                                                                flapRgbFlat = flapFlat,
                                                                flapPatchCount = RppgFrameExtractor.PATCH_COUNT,
                                                                refRgbFlat = refFlat,
                                                                refPatchCount = RppgFrameExtractor.PATCH_COUNT,
                                                                frameCount = rppgFrames.size,
                                                                fps = 30.0,
                                                            )
                                                            rppgReport = rep
                                                            cameraStatus = "AETHER rPPG: ${"%.1f".format(rep.dominantBpm)} BPM | Coh=${"%.2f".format(rep.referenceCorrectedCoherence)}"
                                                        }
                                                    }
                                                } finally {
                                                    proxy.close()
                                                }
                                            }
                                            provider.unbindAll()
                                            provider.bindToLifecycle(lifecycleOwner, selector, preview, capture, analysis)
                                        }, ContextCompat.getMainExecutor(ctx))
                                    }
                                },
                            )
                            Canvas(modifier = Modifier.fillMaxSize()) {
                                drawRect(
                                    color = Color(0xFF22C55E),
                                    topLeft = Offset(size.width * 0.30f, size.height * 0.30f),
                                    size = Size(size.width * 0.40f, size.height * 0.40f),
                                    style = Stroke(width = 3.dp.toPx()),
                                )
                                drawRect(
                                    color = Color(0xFF38BDF8),
                                    topLeft = Offset(size.width * 0.05f, size.height * 0.05f),
                                    size = Size(size.width * 0.20f, size.height * 0.20f),
                                    style = Stroke(width = 2.dp.toPx()),
                                )
                            }
                        }
                    }
                }
            }

            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Acoustic Doppler Capture (16 kHz PCM -> Rust 64-Mel)", style = MaterialTheme.typography.titleMedium)
                    Text(audioStatus, style = MaterialTheme.typography.bodySmall)
                    Button(
                        modifier = Modifier.heightIn(min = 48.dp),
                        onClick = {
                            haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                            val hasPerm = ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) ==
                                PackageManager.PERMISSION_GRANTED
                            if (hasPerm) {
                                scope.launch {
                                    audioStatus = "Recording 2s 16 kHz Doppler PCM..."
                                    DopplerAudioCapture.recordAndAnalyze(2).onSuccess { rep ->
                                        haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                                        dopplerReport = rep
                                        audioStatus = "Doppler PI=${"%.2f".format(rep.pulsatilityIndex)} | Centroid=${"%.0f".format(rep.spectralCentroidHz)} Hz"
                                    }.onFailure { err ->
                                        haptic.performHapticFeedback(HapticFeedbackType.Reject)
                                        audioStatus = "Doppler capture failed: ${err.message}"
                                    }
                                }
                            } else {
                                audioPermLauncher.launch(Manifest.permission.RECORD_AUDIO)
                            }
                        },
                    ) {
                        Text("Record 2s Doppler Audio")
                    }
                }
            }

            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Encrypted Outbox (${queuedItems.size} queued) & Server Sync", style = MaterialTheme.typography.titleMedium)
                    Text(syncStatus, style = MaterialTheme.typography.bodySmall)
                    OutlinedTextField(
                        value = serverUrl,
                        onValueChange = { serverUrl = it },
                        label = { Text("FlapGuard Server URL (HTTPS on LAN)") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = smartBearer,
                        onValueChange = { smartBearer = it },
                        label = { Text("SMART OAuth2 Bearer Token (session memory)") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Button(
                        onClick = {
                            scope.launch {
                                syncStatus = "Syncing ${queuedItems.size} sealed record(s)..."
                                val (synced, rem) = outbox.flush { item ->
                                    val outcome = runCatching {
                                        syncClient.submitAssessment(serverUrl, item, smartBearer)
                                    }.getOrNull()
                                    if (outcome != null && outcome.accepted) {
                                        outcome.openAlerts?.let { openAlerts = it }
                                        true
                                    } else {
                                        syncStatus = outcome?.message ?: "Sync blocked (invalid URL or network error)"
                                        false
                                    }
                                }
                                if (synced > 0) {
                                    haptic.performHapticFeedback(HapticFeedbackType.Confirm)
                                    syncStatus = "Synced $synced record(s); $rem remaining in encrypted outbox"
                                } else {
                                    haptic.performHapticFeedback(HapticFeedbackType.Reject)
                                }
                            }
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                    ) {
                        Text("Flush Encrypted Outbox to Rust Server")
                    }
                }
            }

            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Formally Verified Discharge Guard", style = MaterialTheme.typography.titleMedium)
                    Text("Open Alerts: $openAlerts")
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            modifier = Modifier.heightIn(min = 48.dp),
                            onClick = {
                                val res = FlapGuardBridge.checkDischarge(openAlerts)
                                dischargeDecision = res
                                haptic.performHapticFeedback(
                                    if (res.allowed) HapticFeedbackType.Confirm else HapticFeedbackType.Reject,
                                )
                            },
                        ) {
                            Text("Check Discharge")
                        }
                        OutlinedButton(
                            modifier = Modifier.heightIn(min = 48.dp),
                            onClick = {
                                haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
                                openAlerts = 0
                            },
                        ) {
                            Text("Resolve Local (0)")
                        }
                    }
                    dischargeDecision?.let { d ->
                        Text(
                            if (d.allowed) {
                                "DISCHARGE ALLOWED (0 open alerts)"
                            } else {
                                "DISCHARGE BLOCKED (HTTP 409 · ${d.openAlerts} open alerts)"
                            },
                        )
                    }
                }
            }
        }
    }
}
