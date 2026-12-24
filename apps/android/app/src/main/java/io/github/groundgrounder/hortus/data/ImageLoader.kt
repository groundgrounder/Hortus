// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.data

import android.content.ComponentCallbacks2
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.util.LruCache
import com.caverock.androidsvg.SVG
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.core.model.LoadedImage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileInputStream
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt

internal data class BitmapDecodePlan(
    val sampleSize: Int,
    val outputWidth: Int,
    val outputHeight: Int,
)

internal object ImageLoader {
    internal const val MAX_IMAGE_DIMENSION_PX = 4096
    internal const val MAX_IMAGE_PIXELS = 8L * 1024L * 1024L
    private const val MIN_CACHE_BYTES = 16L * 1024L * 1024L
    private const val MAX_CACHE_BYTES = 48L * 1024L * 1024L
    private const val DEFAULT_CACHE_BYTES = 32 * 1024 * 1024

    private val cache = object : LruCache<String, LoadedImage>(DEFAULT_CACHE_BYTES) {
        override fun sizeOf(key: String, value: LoadedImage): Int =
            value.bitmap?.allocationByteCount ?: 1
    }

    internal fun computeCacheBudgetBytes(memoryClassMb: Int): Int {
        val raw = memoryClassMb.coerceAtLeast(32).toLong() * 1024L * 1024L / 8L
        return raw.coerceIn(MIN_CACHE_BYTES, MAX_CACHE_BYTES).toInt()
    }

    fun configureMemoryClass(memoryClassMb: Int) {
        cache.resize(computeCacheBudgetBytes(memoryClassMb))
    }

    internal fun isPixelCountAllowed(
        width: Int,
        height: Int,
        maxDimension: Int = MAX_IMAGE_DIMENSION_PX,
        maxPixels: Long = MAX_IMAGE_PIXELS,
    ): Boolean {
        if (width <= 0 || height <= 0) return false
        if (width > maxDimension || height > maxDimension) return false
        return width.toLong() * height.toLong() <= maxPixels
    }

    internal fun computeSvgOutputSize(
        docWidth: Float,
        docHeight: Float,
        targetWidthPx: Int,
        maxDimension: Int = MAX_IMAGE_DIMENSION_PX,
        maxPixels: Long = MAX_IMAGE_PIXELS,
    ): Pair<Int, Int>? {
        if (!docWidth.isFinite() || !docHeight.isFinite() || docWidth <= 0f || docHeight <= 0f) {
            return null
        }
        var scale = targetWidthPx.coerceAtLeast(1).toDouble() / docWidth.toDouble()
        if (docWidth * scale > maxDimension) scale = maxDimension.toDouble() / docWidth.toDouble()
        if (docHeight * scale > maxDimension) scale = min(scale, maxDimension.toDouble() / docHeight.toDouble())
        val rawPixels = (docWidth * scale) * (docHeight * scale)
        if (rawPixels > maxPixels.toDouble()) {
            scale *= sqrt(maxPixels.toDouble() / rawPixels)
        }
        val outWidth = max(1, floor(docWidth * scale).toInt())
        val outHeight = max(1, floor(docHeight * scale).toInt())
        if (!isPixelCountAllowed(outWidth, outHeight, maxDimension, maxPixels)) return null
        return outWidth to outHeight
    }

    internal fun computeBitmapDecodePlan(
        srcWidth: Int,
        srcHeight: Int,
        targetWidthPx: Int,
        maxDimension: Int = MAX_IMAGE_DIMENSION_PX,
        maxPixels: Long = MAX_IMAGE_PIXELS,
    ): BitmapDecodePlan? {
        if (srcWidth <= 0 || srcHeight <= 0) return null
        val target = targetWidthPx.coerceAtLeast(1)
        var sample = 1
        while (srcWidth / (sample * 2) >= target && srcHeight / (sample * 2) >= 1) {
            sample *= 2
        }
        // Keep the decoded buffer within both side and total-pixel budgets before allocation.
        while (sample < (1 shl 20)) {
            val sampledW = max(1, (srcWidth + sample - 1) / sample)
            val sampledH = max(1, (srcHeight + sample - 1) / sample)
            if (isPixelCountAllowed(sampledW, sampledH, maxDimension, maxPixels)) break
            sample *= 2
        }
        val sampledW = max(1, (srcWidth + sample - 1) / sample)
        val sampledH = max(1, (srcHeight + sample - 1) / sample)
        if (!isPixelCountAllowed(sampledW, sampledH, maxDimension, maxPixels)) return null
        var scale = min(1.0, target.toDouble() / sampledW.toDouble())
        if (sampledW * scale > maxDimension) scale = min(scale, maxDimension.toDouble() / sampledW.toDouble())
        if (sampledH * scale > maxDimension) scale = min(scale, maxDimension.toDouble() / sampledH.toDouble())
        val outPixels = (sampledW * scale) * (sampledH * scale)
        if (outPixels > maxPixels.toDouble()) {
            scale *= sqrt(maxPixels.toDouble() / outPixels)
        }
        val outW = max(1, floor(sampledW * scale).toInt())
        val outH = max(1, floor(sampledH * scale).toInt())
        if (!isPixelCountAllowed(outW, outH, maxDimension, maxPixels)) return null
        return BitmapDecodePlan(sample, outW, outH)
    }

    @Suppress("DEPRECATION")
    fun trimMemory(level: Int) {
        when {
            level >= ComponentCallbacks2.TRIM_MEMORY_COMPLETE -> cache.evictAll()
            level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND ||
                level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL -> cache.trimToSize(cache.maxSize() / 4)
            level >= ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN ||
                level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW -> cache.trimToSize(cache.maxSize() / 2)
        }
    }

    fun clear() {
        cache.evictAll()
    }

    private fun stamp(path: String): String? {
        val file = File(path)
        return if (file.isFile && file.canRead()) "${file.lastModified()}:${file.length()}" else null
    }

    suspend fun load(
        path: String,
        targetWidthPx: Int,
        requestedWidthPx: Int? = null,
    ): LoadedImage = withContext(Dispatchers.IO) {
        DebugProbes.traceMainThread("imageDecode") {
            loadBlocking(path, targetWidthPx, requestedWidthPx)
        }
    }

    private fun loadBlocking(path: String, targetWidthPx: Int, requestedWidthPx: Int?): LoadedImage {
        if (path.isBlank()) return LoadedImage(null, 0, 0, 0, 0, "image.missing")
        val stamp = stamp(path) ?: return LoadedImage(null, 0, 0, 0, 0, "image.missing")
        val target = max(1, min(targetWidthPx, requestedWidthPx ?: targetWidthPx))
        val key = "$path|$stamp|$target"
        cache.get(key)?.let { return it }
        val extension = path.substringAfterLast('.', "").lowercase()
        val loaded = if (extension == "svg") loadSvg(path, target) else loadBitmap(path, target)
        if (loaded.bitmap != null || loaded.reason.isNotEmpty()) cache.put(key, loaded)
        DebugProbes.recordImage(path, loaded)
        return loaded
    }

    private fun loadSvg(path: String, target: Int): LoadedImage {
        return try {
            val svg = FileInputStream(path).use { SVG.getFromInputStream(it) }
            val width = svg.documentWidth
            val height = svg.documentHeight
            if (!width.isFinite() || !height.isFinite() || width <= 0f || height <= 0f) {
                return LoadedImage(null, 0, 0, 0, 0, "image.decode_failed")
            }
            val (outWidth, outHeight) = computeSvgOutputSize(width, height, target)
                ?: return LoadedImage(null, 0, 0, width.roundToInt(), height.roundToInt(), "image.too_large")
            val bitmap = Bitmap.createBitmap(outWidth, outHeight, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(bitmap)
            canvas.scale(outWidth / width, outHeight / height)
            svg.renderToCanvas(canvas)
            LoadedImage(
                bitmap,
                outWidth,
                outHeight,
                width.roundToInt(),
                height.roundToInt(),
                "",
            )
        } catch (_: OutOfMemoryError) {
            LoadedImage(null, 0, 0, 0, 0, "image.too_large")
        } catch (_: Exception) {
            LoadedImage(null, 0, 0, 0, 0, "image.svg_unsupported")
        }
    }

    private fun loadBitmap(path: String, target: Int): LoadedImage {
        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(path, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) {
                return LoadedImage(null, 0, 0, 0, 0, "image.decode_failed")
            }
            val plan = computeBitmapDecodePlan(bounds.outWidth, bounds.outHeight, target)
                ?: return LoadedImage(null, 0, 0, bounds.outWidth, bounds.outHeight, "image.too_large")
            val options = BitmapFactory.Options().apply {
                inSampleSize = plan.sampleSize
                inPreferredConfig = Bitmap.Config.ARGB_8888
            }
            val decoded = BitmapFactory.decodeFile(path, options)
                ?: return LoadedImage(null, 0, 0, 0, 0, "image.decode_failed")
            val outWidth = min(plan.outputWidth, decoded.width).coerceAtLeast(1)
            val outHeight = min(plan.outputHeight, decoded.height).coerceAtLeast(1)
            val bitmap = if (outWidth == decoded.width && outHeight == decoded.height) {
                decoded
            } else {
                Bitmap.createScaledBitmap(decoded, outWidth, outHeight, true).also {
                    if (it !== decoded) decoded.recycle()
                }
            }
            LoadedImage(
                bitmap,
                outWidth,
                outHeight,
                bounds.outWidth,
                bounds.outHeight,
                "",
            )
        } catch (_: OutOfMemoryError) {
            LoadedImage(null, 0, 0, 0, 0, "image.too_large")
        } catch (_: Exception) {
            LoadedImage(null, 0, 0, 0, 0, "image.decode_failed")
        }
    }
}
