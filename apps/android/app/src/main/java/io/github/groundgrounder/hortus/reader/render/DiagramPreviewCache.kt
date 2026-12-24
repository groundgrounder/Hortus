// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.render

import android.content.ComponentCallbacks2
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.core.SceneData
import io.github.groundgrounder.hortus.core.ScenePrimitive
import java.util.TreeMap
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.min

/** 图表引擎的主文字逻辑字号；屏幕上应按正文像素字号绘制。 */
internal const val DIAGRAM_LOGICAL_FONT_SIZE = 15f

/** 逻辑点到屏幕像素的系数：15 逻辑点主文字对应阅读正文的像素字号。 */
internal fun diagramUnitScale(bodySizePx: Float, density: Float): Float =
    (bodySizePx / DIAGRAM_LOGICAL_FONT_SIZE).takeIf { it > 0f && it.isFinite() }
        ?: (density * (16f / DIAGRAM_LOGICAL_FONT_SIZE))

/** 主正文预览绘制倍率，IO 预热与 UI 绘制共用同一公式以精确命中 SceneTextMetrics 缓存。 */
internal fun previewDrawZoom(sceneWidth: Double, contentWidthPx: Int, unitScale: Float): Float =
    if (sceneWidth > 0.0 && contentWidthPx > 0) {
        min(unitScale, contentWidthPx.toFloat() / sceneWidth.toFloat())
    } else {
        unitScale
    }

/** 图中出现次数最多的文本字号，即节点主文字的逻辑字号。 */
internal fun diagramMainFontSize(scene: SceneData): Float {
    val counts = TreeMap<Float, Int>()
    for (primitive in scene.primitives) {
        if (primitive !is ScenePrimitive.Text) continue
        val size = primitive.span.fontSize.toFloat()
        counts[size] = (counts[size] ?: 0) + 1
    }
    return counts.maxByOrNull { it.value }?.key ?: 0f
}

/**
 * 离屏位图缓存的纯 JVM LRU 与尺寸/像素预算策略；
 * 超出上限时返回不可缓存，交由调用方无缝回退到矢量绘制。
 */
internal class DiagramBitmapCacheStore<T>(
    private val maxEntries: Int = MAX_ENTRIES,
    private val maxDimensionPx: Int = MAX_DIMENSION_PX,
    private val maxEntryPixels: Long = MAX_ENTRY_PIXELS,
    private val maxTotalPixels: Long = MAX_TOTAL_PIXELS,
) {
    private data class Entry<T>(val value: T, val pixels: Long)

    private val entries = LinkedHashMap<String, Entry<T>>(6, 0.75f, true)
    private var totalPixels: Long = 0L

    fun isCacheable(width: Int, height: Int): Boolean {
        if (width <= 0 || height <= 0) return false
        if (width > maxDimensionPx || height > maxDimensionPx) return false
        val pixels = width.toLong() * height.toLong()
        return pixels in 1L..maxEntryPixels && pixels <= maxTotalPixels
    }

    fun size(): Int = synchronized(entries) { entries.size }

    fun pixelCount(): Long = synchronized(entries) { totalPixels }

    fun get(key: String): T? = synchronized(entries) { entries[key]?.value }

    fun getOrCreate(
        key: String,
        width: Int,
        height: Int,
        isUsable: (T) -> Boolean = { true },
        create: (Int, Int) -> T?,
    ): T? {
        if (!isCacheable(width, height)) return null
        synchronized(entries) {
            val existing = entries[key]
            if (existing != null) {
                if (isUsable(existing.value)) return existing.value
                entries.remove(key)
                totalPixels -= existing.pixels
            }
        }
        val created = create(width, height) ?: return null
        val pixels = width.toLong() * height.toLong()
        synchronized(entries) {
            val raced = entries[key]
            if (raced != null && isUsable(raced.value)) {
                return raced.value
            }
            if (raced != null) {
                entries.remove(key)
                totalPixels -= raced.pixels
            }
            entries[key] = Entry(created, pixels)
            totalPixels += pixels
            evictLocked()
        }
        return created
    }

    fun clear() = synchronized(entries) {
        entries.clear()
        totalPixels = 0L
    }

    private fun evictLocked() {
        val iterator = entries.entries.iterator()
        while (iterator.hasNext() && (entries.size > maxEntries || totalPixels > maxTotalPixels)) {
            val eldest = iterator.next()
            totalPixels -= eldest.value.pixels
            iterator.remove()
        }
    }

    companion object {
        const val MAX_ENTRIES = 12
        const val MAX_DIMENSION_PX = 4096
        const val MAX_ENTRY_PIXELS = 6L * 1024L * 1024L
        const val MAX_TOTAL_PIXELS = 12L * 1024L * 1024L
    }
}

/**
 * 正文里的图按精准像素尺寸离屏光栅化为透明背景 Bitmap，避免在 Compose Canvas 内
 * 跨帧重放外部 RenderNode 导致的真机 HWUI 显示列表丢失；超出尺寸上限或分配失败时
 * 返回 null，由调用方无缝回退至直接矢量 SceneRenderer.draw。
 * 驱逐/清理仅移除引用，不主动调用 recycle()，交由 API 29+ NativeAllocationRegistry
 * 在活跃帧不再引用后安全回收，杜绝并发绘制 recycled bitmap 崩溃。
 */
internal object DiagramPreviewCache {
    private val store = DiagramBitmapCacheStore<Bitmap>()

    fun size(): Int = store.size()

    fun bitmap(
        key: String,
        scene: SceneData,
        width: Int,
        height: Int,
        zoom: Float,
        foreground: Int,
    ): Bitmap? {
        val bitmapWidth = width.coerceAtLeast(1)
        val bitmapHeight = height.coerceAtLeast(1)
        return store.getOrCreate(
            key = key,
            width = bitmapWidth,
            height = bitmapHeight,
            isUsable = { !it.isRecycled },
            create = { targetWidth, targetHeight ->
                rasterize(key, scene, targetWidth, targetHeight, zoom, foreground)
            },
        )
    }

    private fun rasterize(
        key: String,
        scene: SceneData,
        width: Int,
        height: Int,
        zoom: Float,
        foreground: Int,
    ): Bitmap? = try {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        bitmap.density = Bitmap.DENSITY_NONE
        bitmap.eraseColor(Color.TRANSPARENT)
        val canvas = Canvas(bitmap)
        canvas.density = Bitmap.DENSITY_NONE
        SceneRenderer.draw(
            canvas,
            scene,
            foreground,
            zoom = zoom,
        )
        DebugProbes.onDiagramPreviewRecorded(key, scene, zoom)
        bitmap
    } catch (_: OutOfMemoryError) {
        null
    } catch (_: RuntimeException) {
        null
    }

    @Suppress("DEPRECATION")
    fun trimMemory(level: Int) {
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND ||
            level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW
        ) {
            store.clear()
        }
    }

    fun reset() {
        store.clear()
    }
}

/**
 * 全屏页改变折叠状态后，正文预览不用重新打开笔记就能看到新状态。
 * 键包含库路径，切换笔记库时清空，避免跨库同名笔记串扰。
 */
internal object DiagramStateBus {
    var version by mutableIntStateOf(0)
        private set
    private val collapsed = ConcurrentHashMap<String, List<String>>()

    private fun key(vaultPath: String, notePath: String, ordinal: Int): String =
        "$vaultPath|$notePath|$ordinal"

    fun publish(vaultPath: String, notePath: String, ordinal: Int, nodes: List<String>) {
        collapsed[key(vaultPath, notePath, ordinal)] = nodes.toList()
        version += 1
    }

    fun nodes(vaultPath: String, notePath: String, ordinal: Int): List<String>? =
        collapsed[key(vaultPath, notePath, ordinal)]

    fun clear() {
        collapsed.clear()
        version += 1
    }
}
