package com.flapguard.v3.camera

import androidx.camera.core.CameraInfo
import androidx.camera.core.ImageCapture

/**
 * Selects linear Adobe DNG RAW capture when supported by the bedside smartphone
 * sensor so smartphone auto-white-balance / tone-mapping never distorts flap
 * chromatic perfusion readings.
 */
object RawCapturePolicy {
    fun selectPreferredOutputFormat(supportedFormats: Set<Int>): Int {
        return when {
            supportedFormats.contains(ImageCapture.OUTPUT_FORMAT_RAW) ->
                ImageCapture.OUTPUT_FORMAT_RAW
            else -> ImageCapture.OUTPUT_FORMAT_JPEG
        }
    }

    fun selectForCamera(cameraInfo: CameraInfo): Int {
        val capabilities = ImageCapture.getImageCaptureCapabilities(cameraInfo)
        return selectPreferredOutputFormat(capabilities.supportedOutputFormats)
    }

    fun buildClinicalImageCapture(cameraInfo: CameraInfo): ImageCapture {
        val outputFormat = selectForCamera(cameraInfo)
        return ImageCapture.Builder()
            .setCaptureMode(ImageCapture.CAPTURE_MODE_MAXIMIZE_QUALITY)
            .setOutputFormat(outputFormat)
            .build()
    }
}
