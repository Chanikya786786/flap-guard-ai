package com.flapguard.v3.camera

import androidx.camera.core.ImageProxy
import kotlin.math.max
import kotlin.math.min

data class DualRoiFrameSample(
    val flapPatchesRgb: List<Triple<Double, Double, Double>>,
    val refPatchesRgb: List<Triple<Double, Double, Double>>,
)

/**
 * Extracts a 4x4 (16-patch) central flap ROI and 4x4 (16-patch) peripheral reference skin ROI
 * directly from CameraX YUV_420_888 frames, converting via BT.601 YUV->RGB and packing into
 * the flat `[patch][frame][rgb]` layout consumed by `FlapGuardBridge.analyzeRppgFlat`.
 */
object RppgFrameExtractor {
    const val GRID_SIDE = 4
    const val PATCH_COUNT = GRID_SIDE * GRID_SIDE

    fun yuvToRgb(y: Int, u: Int, v: Int): Triple<Double, Double, Double> {
        val yf = y.toDouble()
        val uf = (u - 128).toDouble()
        val vf = (v - 128).toDouble()
        val r = (yf + 1.402 * vf).coerceIn(0.0, 255.0)
        val g = (yf - 0.344136 * uf - 0.714136 * vf).coerceIn(0.0, 255.0)
        val b = (yf + 1.772 * uf).coerceIn(0.0, 255.0)
        return Triple(r, g, b)
    }

    /** Pure-Kotlin extractor operating on raw YUV plane arrays (directly unit-testable on JVM). */
    fun extractFromYuvPlanes(
        width: Int,
        height: Int,
        yBytes: ByteArray,
        yRowStride: Int,
        uBytes: ByteArray,
        vBytes: ByteArray,
        uvRowStride: Int,
        uvPixelStride: Int,
    ): DualRoiFrameSample {
        fun sampleRegion(x0: Int, y0: Int, x1: Int, y1: Int): List<Triple<Double, Double, Double>> {
            val patches = ArrayList<Triple<Double, Double, Double>>(PATCH_COUNT)
            val regionW = max(GRID_SIDE, x1 - x0)
            val regionH = max(GRID_SIDE, y1 - y0)
            val cellW = max(1, regionW / GRID_SIDE)
            val cellH = max(1, regionH / GRID_SIDE)

            for (gy in 0 until GRID_SIDE) {
                for (gx in 0 until GRID_SIDE) {
                    var rSum = 0.0
                    var gSum = 0.0
                    var bSum = 0.0
                    var count = 0
                    val sx0 = (x0 + gx * cellW).coerceIn(0, width - 1)
                    val sy0 = (y0 + gy * cellH).coerceIn(0, height - 1)
                    val sx1 = min(width, sx0 + cellW)
                    val sy1 = min(height, sy0 + cellH)
                    val stepX = max(1, (sx1 - sx0) / 4)
                    val stepY = max(1, (sy1 - sy0) / 4)

                    var py = sy0
                    while (py < sy1) {
                        var px = sx0
                        while (px < sx1) {
                            val yIdx = py * yRowStride + px
                            val uvIdx = (py / 2) * uvRowStride + (px / 2) * uvPixelStride
                            if (yIdx in yBytes.indices && uvIdx in uBytes.indices && uvIdx in vBytes.indices) {
                                val (r, g, b) = yuvToRgb(
                                    yBytes[yIdx].toInt() and 0xFF,
                                    uBytes[uvIdx].toInt() and 0xFF,
                                    vBytes[uvIdx].toInt() and 0xFF,
                                )
                                rSum += r
                                gSum += g
                                bSum += b
                                count += 1
                            }
                            px += stepX
                        }
                        py += stepY
                    }
                    val inv = if (count > 0) 1.0 / count else 1.0
                    patches.add(Triple(rSum * inv, gSum * inv, bSum * inv))
                }
            }
            return patches
        }

        // Center 40% box = flap island; upper-left peripheral reference strip = control skin
        val flap = sampleRegion(
            x0 = (width * 0.30).toInt(),
            y0 = (height * 0.30).toInt(),
            x1 = (width * 0.70).toInt(),
            y1 = (height * 0.70).toInt(),
        )
        val ref = sampleRegion(
            x0 = (width * 0.05).toInt(),
            y0 = (height * 0.05).toInt(),
            x1 = (width * 0.25).toInt(),
            y1 = (height * 0.25).toInt(),
        )
        return DualRoiFrameSample(flapPatchesRgb = flap, refPatchesRgb = ref)
    }

    fun extractFromImageProxy(image: ImageProxy): DualRoiFrameSample {
        val yPlane = image.planes[0]
        val uPlane = image.planes[1]
        val vPlane = image.planes[2]

        val yBuf = yPlane.buffer
        val uBuf = uPlane.buffer
        val vBuf = vPlane.buffer

        val yBytes = ByteArray(yBuf.remaining()).also { yBuf.get(it) }
        val uBytes = ByteArray(uBuf.remaining()).also { uBuf.get(it) }
        val vBytes = ByteArray(vBuf.remaining()).also { vBuf.get(it) }

        return extractFromYuvPlanes(
            width = image.width,
            height = image.height,
            yBytes = yBytes,
            yRowStride = yPlane.rowStride,
            uBytes = uBytes,
            vBytes = vBytes,
            uvRowStride = uPlane.rowStride,
            uvPixelStride = uPlane.pixelStride,
        )
    }

    /** Packs frame-major samples into patch-major flat `[patch][frame][rgb]` layout for Rust UniFFI. */
    fun packToUniFfiFlat(frames: List<DualRoiFrameSample>): Pair<List<Double>, List<Double>> {
        val frameCount = frames.size
        val flapFlat = ArrayList<Double>(PATCH_COUNT * frameCount * 3)
        val refFlat = ArrayList<Double>(PATCH_COUNT * frameCount * 3)
        for (p in 0 until PATCH_COUNT) {
            for (t in 0 until frameCount) {
                val fRgb = frames[t].flapPatchesRgb[p]
                flapFlat.add(fRgb.first)
                flapFlat.add(fRgb.second)
                flapFlat.add(fRgb.third)

                val rRgb = frames[t].refPatchesRgb[p]
                refFlat.add(rRgb.first)
                refFlat.add(rRgb.second)
                refFlat.add(rRgb.third)
            }
        }
        return flapFlat to refFlat
    }
}
