package com.flapguard.v2.ui.components

import com.flapguard.v2.ui.theme.clinicalGreen
import com.flapguard.v2.ui.theme.clinicalAmber
import com.flapguard.v2.ui.theme.clinicalRed
import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ExifInterface
import android.media.ImageReader
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Base64
import android.view.Surface
import android.view.TextureView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.FlashOff
import androidx.compose.material.icons.filled.FlashOn
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.PhotoCamera
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import com.flapguard.v2.data.remote.dto.VisionAnalyzeResponseDto
import com.flapguard.v2.ui.theme.ClinicalAmber
import com.flapguard.v2.ui.theme.ClinicalGreen
import com.flapguard.v2.ui.theme.ClinicalRed
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.roundToInt

private fun encodeBitmapToDataUrl(raw: Bitmap, maxDim: Int = 1280): String {
    val scale = if (max(raw.width, raw.height) > maxDim) {
        maxDim.toFloat() / max(raw.width, raw.height).toFloat()
    } else 1f
    val resized = if (scale < 1f) {
        Bitmap.createScaledBitmap(
            raw,
            (raw.width * scale).roundToInt().coerceAtLeast(1),
            (raw.height * scale).roundToInt().coerceAtLeast(1),
            true,
        )
    } else raw
    val out = ByteArrayOutputStream()
    resized.compress(Bitmap.CompressFormat.JPEG, 92, out)
    if (resized !== raw) resized.recycle()
    return "data:image/jpeg;base64," + Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
}

private fun decodeJpegBytesUpright(bytes: ByteArray, fallbackDegrees: Int, maxDim: Int = 1440): Bitmap? {
    return try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (max(bounds.outWidth, bounds.outHeight) / sample > maxDim * 2) {
            sample *= 2
        }
        val opts = BitmapFactory.Options().apply { inSampleSize = sample }
        val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts) ?: return null

        val exifRot = try {
            when (ExifInterface(ByteArrayInputStream(bytes)).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_UNDEFINED)) {
                ExifInterface.ORIENTATION_ROTATE_90 -> 90
                ExifInterface.ORIENTATION_ROTATE_180 -> 180
                ExifInterface.ORIENTATION_ROTATE_270 -> 270
                ExifInterface.ORIENTATION_NORMAL -> 0
                else -> -1
            }
        } catch (_: Exception) {
            -1
        }
        val degrees = when {
            exifRot > 0 -> exifRot
            exifRot == 0 -> 0
            fallbackDegrees != 0 && decoded.width > decoded.height -> fallbackDegrees
            else -> 0
        }
        if (degrees == 0) {
            decoded
        } else {
            val matrix = Matrix().apply { postRotate(degrees.toFloat()) }
            val rotated = Bitmap.createBitmap(decoded, 0, 0, decoded.width, decoded.height, matrix, true)
            if (rotated !== decoded) decoded.recycle()
            rotated
        }
    } catch (_: Exception) {
        null
    }
}

private fun decodeUriToBitmap(context: Context, uri: Uri, maxDim: Int = 1280): Bitmap? {
    return try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        var sample = 1
        while (max(bounds.outWidth, bounds.outHeight) / sample > maxDim * 2) {
            sample *= 2
        }
        val opts = BitmapFactory.Options().apply { inSampleSize = sample }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) }
    } catch (_: Exception) {
        null
    }
}

@Composable
fun VisionReticleSection(
    patientKey: String,
    visionBusy: Boolean,
    visionResult: VisionAnalyzeResponseDto?,
    visionError: String?,
    onAnalyze: (flapB64: String, controlB64: String?) -> Unit,
    onClearResult: () -> Unit,
) {
    val context = LocalContext.current
    var cameraOpen by remember(patientKey) { mutableStateOf(false) }
    var flapBitmap by remember(patientKey) { mutableStateOf<Bitmap?>(null) }
    var flapB64 by remember(patientKey) { mutableStateOf<String?>(null) }
    var controlB64 by remember(patientKey) { mutableStateOf<String?>(null) }
    var localErr by remember(patientKey) { mutableStateOf<String?>(null) }

    val permLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            cameraOpen = true
            localErr = null
        } else {
            localErr = "Camera permission denied. Use Upload Photo instead."
        }
    }

    val flapPicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) {
            val bmp = decodeUriToBitmap(context, uri)
            if (bmp != null) {
                flapBitmap = bmp
                flapB64 = encodeBitmapToDataUrl(bmp)
                localErr = null
                onClearResult()
            } else {
                localErr = "Could not decode selected flap photo."
            }
        }
    }

    val controlPicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) {
            val bmp = decodeUriToBitmap(context, uri)
            if (bmp != null) {
                controlB64 = encodeBitmapToDataUrl(bmp)
                localErr = null
            } else {
                localErr = "Could not decode control skin photo."
            }
        }
    }

    Card(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("Flap Photo Check (Optional)", fontWeight = FontWeight.Bold, fontSize = 13.5.sp)
                    Text(
                        "Take a clear photo under even indirect lighting (avoid direct flash glare) or upload one. Center the flap inside the box.",
                        fontSize = 11.5.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (flapB64 != null) {
                    IconButton(onClick = {
                        flapBitmap = null
                        flapB64 = null
                        controlB64 = null
                        onClearResult()
                    }) {
                        Icon(Icons.Default.Close, contentDescription = "Clear photo")
                    }
                }
            }

            if (cameraOpen) {
                LiveCamera2Reticle(
                    onCaptured = { bmp ->
                        flapBitmap = bmp
                        flapB64 = encodeBitmapToDataUrl(bmp)
                        cameraOpen = false
                        localErr = null
                        onClearResult()
                    },
                    onCancel = { cameraOpen = false },
                    onError = { msg ->
                        localErr = msg
                        cameraOpen = false
                    },
                )
            } else if (flapBitmap == null) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                    OutlinedButton(
                        onClick = {
                            try {
                                val ok = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                                    PackageManager.PERMISSION_GRANTED
                                if (ok) cameraOpen = true else permLauncher.launch(Manifest.permission.CAMERA)
                            } catch (e: Exception) {
                                localErr = "Could not open camera permission prompt: ${e.message}"
                            }
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Default.PhotoCamera, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Open Camera", fontSize = 12.sp)
                    }
                    OutlinedButton(
                        onClick = {
                            try {
                                flapPicker.launch("image/*")
                            } catch (e: Exception) {
                                localErr = "Could not open photo picker: ${e.message}"
                            }
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Default.Image, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Upload Photo", fontSize = 12.sp)
                    }
                }
            } else {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Box(
                        modifier = Modifier
                            .width(120.dp)
                            .aspectRatio(4f / 3f)
                            .clip(RoundedCornerShape(10.dp))
                            .background(Color.Black),
                    ) {
                        Image(
                            bitmap = flapBitmap!!.asImageBitmap(),
                            contentDescription = "Captured flap preview",
                            contentScale = ContentScale.Crop,
                            modifier = Modifier.fillMaxSize(),
                        )
                        ReticleOverlayCanvas()
                    }

                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        OutlinedButton(
                            onClick = {
                                try {
                                    controlPicker.launch("image/*")
                                } catch (e: Exception) {
                                    localErr = "Could not open photo picker: ${e.message}"
                                }
                            },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                if (controlB64 != null) "Replace Normal Skin" else "+ Normal Skin Photo",
                                fontSize = 11.5.sp,
                            )
                        }
                        if (visionResult?.qualityPassed == true) {
                            OutlinedButton(
                                onClick = { flapB64?.let { onAnalyze(it, controlB64) } },
                                enabled = !visionBusy,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text(if (visionBusy) "Checking Photo..." else "Re-check Photo", fontSize = 12.sp)
                            }
                        } else {
                            Button(
                                onClick = { flapB64?.let { onAnalyze(it, controlB64) } },
                                enabled = !visionBusy,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text(if (visionBusy) "Checking Photo..." else "Check Photo & Color", fontSize = 12.sp)
                            }
                        }
                        if (visionResult?.qualityPassed == false) {
                            OutlinedButton(
                                onClick = {
                                    flapBitmap = null
                                    flapB64 = null
                                    controlB64 = null
                                    onClearResult()
                                },
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text("Retake / Replace Photo", fontSize = 11.5.sp)
                            }
                        }
                    }
                }
            }

            (localErr ?: visionError)?.let { err ->
                Text(err, color = clinicalRed(), fontSize = 12.sp)
            }

            visionResult?.let { res ->
                Card(
                    colors = CardDefaults.cardColors(
                        containerColor = if (res.qualityPassed) clinicalGreen().copy(alpha = 0.12f) else clinicalAmber().copy(alpha = 0.14f)
                    ),
                ) {
                    Column(modifier = Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            if (res.qualityPassed) "Photo Quality Passed (Attached)"
                            else "Photo Rejected \u2014 Please Retake",
                            fontWeight = FontWeight.Bold,
                            fontSize = 12.5.sp,
                            color = if (res.qualityPassed) clinicalGreen() else clinicalAmber(),
                        )
                        if (!res.qualityPassed) {
                            res.qualityIssues.forEach { iss ->
                                Text("\u2022 $iss", fontSize = 11.5.sp, color = clinicalAmber())
                            }
                        } else {
                            Text(
                                "Sharpness ${res.blurScore.roundToInt()} \u00b7 Glare ${"%.1f".format(res.glarePct)}% \u00b7 " +
                                    "Congestion ${res.congestionIndex?.roundToInt() ?: "-"}/100 \u00b7 Pallor ${res.pallorIndex?.roundToInt() ?: "-"}/100",
                                fontSize = 11.5.sp,
                                fontWeight = FontWeight.Medium,
                            )
                            Text(
                                "Color Shift (LAB) \u0394a ${res.deltaA?.let { "%.1f".format(it) } ?: "-"} \u00b7 \u0394L ${res.deltaL?.let { "%.1f".format(it) } ?: "-"}",
                                fontSize = 11.5.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ReticleOverlayCanvas() {
    Canvas(modifier = Modifier.fillMaxSize()) {
        val left = size.width * 0.325f
        val top = size.height * 0.325f
        val w = size.width * 0.35f
        val h = size.height * 0.35f
        val shade = Color.Black.copy(alpha = 0.35f)
        drawRect(shade, Offset(0f, 0f), Size(size.width, top))
        drawRect(shade, Offset(0f, top + h), Size(size.width, size.height - top - h))
        drawRect(shade, Offset(0f, top), Size(left, h))
        drawRect(shade, Offset(left + w, top), Size(size.width - left - w, h))
        drawRect(
            color = Color(0xFF5AC8FA),
            topLeft = Offset(left, top),
            size = Size(w, h),
            style = Stroke(width = 3.5f),
        )
    }
}

@SuppressLint("MissingPermission")
@Suppress("DEPRECATION")
@Composable
private fun LiveCamera2Reticle(
    onCaptured: (Bitmap) -> Unit,
    onCancel: () -> Unit,
    onError: (String) -> Unit,
) {
    val mainHandler = remember { Handler(Looper.getMainLooper()) }
    val bgThread = remember { HandlerThread("FlapGuardCamera2").apply { start() } }
    val bgHandler = remember { Handler(bgThread.looper) }
    val closed = remember { AtomicBoolean(false) }
    val delivered = remember { AtomicBoolean(false) }

    val textureRef = remember { mutableStateOf<TextureView?>(null) }
    val cameraRef = remember { mutableStateOf<CameraDevice?>(null) }
    val sessionRef = remember { mutableStateOf<CameraCaptureSession?>(null) }
    val surfaceRef = remember { mutableStateOf<Surface?>(null) }
    val readerRef = remember { mutableStateOf<ImageReader?>(null) }
    val hasContinuousAfRef = remember { mutableStateOf(false) }
    val sensorOrientationRef = remember { mutableStateOf(90) }

    var hasFlash by remember { mutableStateOf(false) }
    var torchEnabled by remember { mutableStateOf(false) }
    var capturing by remember { mutableStateOf(false) }

    fun postError(msg: String) {
        if (!closed.get()) {
            mainHandler.post { if (!closed.get()) onError(msg) }
        }
    }

    fun releaseHardware() {
        closed.set(true)
        try { sessionRef.value?.stopRepeating() } catch (_: Exception) {}
        try { sessionRef.value?.close() } catch (_: Exception) {}
        try { cameraRef.value?.close() } catch (_: Exception) {}
        try { readerRef.value?.close() } catch (_: Exception) {}
        try { surfaceRef.value?.release() } catch (_: Exception) {}
        sessionRef.value = null
        cameraRef.value = null
        readerRef.value = null
        surfaceRef.value = null
    }

    fun deliverBitmap(bmp: Bitmap) {
        if (delivered.compareAndSet(false, true)) {
            mainHandler.post {
                releaseHardware()
                onCaptured(bmp)
            }
        }
    }

    fun applyRepeatingPreview(torchOn: Boolean) {
        val cam = cameraRef.value ?: return
        val sess = sessionRef.value ?: return
        val surf = surfaceRef.value ?: return
        if (closed.get()) return
        try {
            bgHandler.post {
                if (closed.get()) return@post
                try {
                    val req = cam.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                        addTarget(surf)
                        if (hasContinuousAfRef.value) {
                            set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                        }
                        set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                        set(
                            CaptureRequest.FLASH_MODE,
                            if (torchOn) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF,
                        )
                    }.build()
                    sess.setRepeatingRequest(req, null, bgHandler)
                } catch (_: Exception) {
                }
            }
        } catch (_: Exception) {
        }
    }

    fun triggerStillCapture() {
        if (capturing || closed.get()) return
        capturing = true
        val cam = cameraRef.value
        val sess = sessionRef.value
        val reader = readerRef.value
        if (cam == null || sess == null || reader == null) {
            val fallback = try { textureRef.value?.bitmap } catch (_: Exception) { null }
            if (fallback != null && fallback.width > 0) deliverBitmap(fallback)
            else {
                capturing = false
                onError("Camera frame not ready yet; wait a second and try again.")
            }
            return
        }

        // Watchdog fallback to TextureView snapshot if vendor HAL delays JPEG callback
        mainHandler.postDelayed({
            if (!delivered.get() && !closed.get()) {
                val fb = try { textureRef.value?.bitmap } catch (_: Exception) { null }
                if (fb != null && fb.width > 0) deliverBitmap(fb)
            }
        }, 2500L)

        try {
            bgHandler.post {
                if (closed.get()) return@post
                try {
                    val stillReq = cam.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE).apply {
                        addTarget(reader.surface)
                        if (hasContinuousAfRef.value) {
                            set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                        }
                        set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                        set(
                            CaptureRequest.FLASH_MODE,
                            if (torchEnabled) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF,
                        )
                        set(CaptureRequest.JPEG_ORIENTATION, sensorOrientationRef.value)
                        set(CaptureRequest.JPEG_QUALITY, 95.toByte())
                    }.build()
                    sess.capture(stillReq, null, bgHandler)
                } catch (_: Exception) {
                    val fb = try { textureRef.value?.bitmap } catch (_: Exception) { null }
                    if (fb != null && fb.width > 0) deliverBitmap(fb)
                    else postError("Still capture failed; try again or upload a photo.")
                }
            }
        } catch (_: Exception) {
            val fb = try { textureRef.value?.bitmap } catch (_: Exception) { null }
            if (fb != null && fb.width > 0) deliverBitmap(fb)
            else postError("Still capture worker unavailable.")
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            releaseHardware()
            try { bgThread.quitSafely() } catch (_: Exception) {}
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(4f / 3f)
                .clip(RoundedCornerShape(12.dp))
                .background(Color.Black),
        ) {
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { ctx ->
                    TextureView(ctx).apply {
                        textureRef.value = this
                        surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                            override fun onSurfaceTextureAvailable(st: SurfaceTexture, width: Int, height: Int) {
                                if (closed.get()) return
                                try {
                                    bgHandler.post {
                                        if (closed.get()) return@post
                                        try {
                                            val mgr = ctx.getSystemService(Context.CAMERA_SERVICE) as CameraManager
                                            val backId = mgr.cameraIdList.firstOrNull { id ->
                                                mgr.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING) ==
                                                    CameraCharacteristics.LENS_FACING_BACK
                                            } ?: mgr.cameraIdList.firstOrNull()
                                            if (backId == null) {
                                                postError("No camera detected on this device.")
                                                return@post
                                            }

                                            val chars = mgr.getCameraCharacteristics(backId)
                                            val flashAvailable = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
                                            val orientation = chars.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
                                            sensorOrientationRef.value = orientation
                                            mainHandler.post { hasFlash = flashAvailable }

                                            val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
                                            val previewSizes = map?.getOutputSizes(SurfaceTexture::class.java).orEmpty()
                                            val chosenPreview = previewSizes
                                                .filter { it.width <= 1280 && it.height <= 960 }
                                                .minByOrNull { abs((it.width.toDouble() / it.height.toDouble()) - (4.0 / 3.0)) * 1000.0 - it.width * 0.01 }
                                                ?: previewSizes.firstOrNull()
                                            if (chosenPreview != null) {
                                                st.setDefaultBufferSize(chosenPreview.width, chosenPreview.height)
                                            }

                                            val jpegSizes = map?.getOutputSizes(ImageFormat.JPEG).orEmpty()
                                            val chosenStill = jpegSizes
                                                .filter { it.width in 1024..2400 && it.height in 768..1800 }
                                                .minByOrNull { abs((it.width.toDouble() / it.height.toDouble()) - (4.0 / 3.0)) * 1000.0 - it.width * 0.01 }
                                                ?: jpegSizes.filter { it.width <= 2400 }.maxByOrNull { it.width * it.height }
                                                ?: jpegSizes.firstOrNull()

                                            val reader = if (chosenStill != null) {
                                                ImageReader.newInstance(chosenStill.width, chosenStill.height, ImageFormat.JPEG, 2).apply {
                                                    setOnImageAvailableListener({ r ->
                                                        val img = try { r.acquireLatestImage() } catch (_: Exception) { null } ?: return@setOnImageAvailableListener
                                                        try {
                                                            val buf = img.planes[0].buffer
                                                            val bytes = ByteArray(buf.remaining())
                                                            buf.get(bytes)
                                                            val bmp = decodeJpegBytesUpright(bytes, orientation)
                                                            if (bmp != null) {
                                                                deliverBitmap(bmp)
                                                            }
                                                        } finally {
                                                            try { img.close() } catch (_: Exception) {}
                                                        }
                                                    }, bgHandler)
                                                }
                                            } else null
                                            readerRef.value = reader

                                            val afModes = chars.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES) ?: IntArray(0)
                                            hasContinuousAfRef.value = afModes.contains(CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)

                                            mgr.openCamera(
                                                backId,
                                                object : CameraDevice.StateCallback() {
                                                    override fun onOpened(camera: CameraDevice) {
                                                        if (closed.get()) {
                                                            try { camera.close() } catch (_: Exception) {}
                                                            return
                                                        }
                                                        cameraRef.value = camera
                                                        try {
                                                            val surface = Surface(st)
                                                            surfaceRef.value = surface
                                                            val outputs = if (reader != null) listOf(surface, reader.surface) else listOf(surface)
                                                            camera.createCaptureSession(
                                                                outputs,
                                                                object : CameraCaptureSession.StateCallback() {
                                                                    override fun onConfigured(session: CameraCaptureSession) {
                                                                        if (closed.get()) {
                                                                            try { session.close() } catch (_: Exception) {}
                                                                            return
                                                                        }
                                                                        sessionRef.value = session
                                                                        applyRepeatingPreview(torchEnabled)
                                                                    }

                                                                    override fun onConfigureFailed(session: CameraCaptureSession) {
                                                                        postError("Camera preview session could not be configured.")
                                                                    }
                                                                },
                                                                bgHandler,
                                                            )
                                                        } catch (e: Exception) {
                                                            postError("Camera session error: ${e.message}")
                                                        }
                                                    }

                                                    override fun onDisconnected(camera: CameraDevice) {
                                                        try { camera.close() } catch (_: Exception) {}
                                                        postError("Camera disconnected.")
                                                    }

                                                    override fun onError(camera: CameraDevice, error: Int) {
                                                        try { camera.close() } catch (_: Exception) {}
                                                        postError("Camera hardware error ($error).")
                                                    }
                                                },
                                                bgHandler,
                                            )
                                        } catch (e: Exception) {
                                            postError("Unable to open camera: ${e.message}")
                                        }
                                    }
                                } catch (e: Exception) {
                                    postError("Camera worker unavailable: ${e.message}")
                                }
                            }

                            override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, w: Int, h: Int) {}
                            override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean {
                                releaseHardware()
                                return true
                            }
                            override fun onSurfaceTextureUpdated(st: SurfaceTexture) {}
                        }
                    }
                },
            )
            ReticleOverlayCanvas()

            if (hasFlash) {
                FilledTonalIconButton(
                    onClick = {
                        torchEnabled = !torchEnabled
                        applyRepeatingPreview(torchEnabled)
                    },
                    modifier = Modifier.align(Alignment.TopEnd).padding(8.dp),
                    colors = IconButtonDefaults.filledTonalIconButtonColors(
                        containerColor = if (torchEnabled) ClinicalAmber else Color.Black.copy(alpha = 0.55f),
                        contentColor = Color.White,
                    ),
                ) {
                    Icon(
                        if (torchEnabled) Icons.Default.FlashOn else Icons.Default.FlashOff,
                        contentDescription = if (torchEnabled) "Turn Torch Off" else "Turn Torch On",
                    )
                }
            }

            Text(
                if (torchEnabled) "Light ON \u00b7 Center Flap Here" else "Center Flap Here",
                color = Color.White,
                fontSize = 11.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = 8.dp)
                    .background(Color.Black.copy(alpha = 0.6f), RoundedCornerShape(6.dp))
                    .padding(horizontal = 8.dp, vertical = 2.dp),
            )
        }

        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
            Button(
                onClick = { triggerStillCapture() },
                enabled = !capturing,
                modifier = Modifier.weight(1f),
            ) {
                Text(if (capturing) "Taking Photo..." else "Take Photo")
            }
            OutlinedButton(
                onClick = {
                    releaseHardware()
                    onCancel()
                },
                modifier = Modifier.weight(1f),
            ) {
                Text("Cancel")
            }
        }
    }
}
