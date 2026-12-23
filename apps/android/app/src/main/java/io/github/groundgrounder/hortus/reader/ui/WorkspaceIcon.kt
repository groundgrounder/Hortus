// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

private const val ICON_STROKE = 1.65f

internal enum class WorkspaceGlyph {
    LEFT, RIGHT, FOLDER, FILE, TEXT, DIAGRAM, CONFIG, SEARCH, TAG, OUTLINE, LINKS, CHANGES, AGENT,
    CODE, EDIT, MORE, CLOSE, ADD_FILE, ADD_FOLDER, COLLAPSE, LOCATE, MENU, BACK,
    AGENT_NEW, AGENT_HISTORY, SETTINGS, AGENT_TUNING, AGENT_SEND, AGENT_STOP, REFRESH,
    BRAND_MARK, COPY, CHECK, CHECK_CIRCLE, CHEVRON_RIGHT, CHEVRON_DOWN, WARNING, LIGHTBULB, INFO,
    EXPAND_FOCUS,
    FMT_H2, FMT_BOLD, FMT_ITALIC, FMT_CODE, FMT_WIKILINK, FMT_LIST, FMT_TASK, FMT_QUOTE, FMT_TABLE, FMT_MATH,
    UNDO, REDO,
    ARROW_UP, ARROW_DOWN, REPLACE, REPLACE_ALL,
}

@Composable
internal fun WorkspaceButton(
    glyph: WorkspaceGlyph,
    label: Int,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    active: Boolean = false,
    raisedActive: Boolean = false,
    onClick: () -> Unit,
) {
    val description = stringResource(label)
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surfaceContainerLowest.luminance() < 0.5f
    val shape = RoundedCornerShape(8.dp)
    val background = when {
        !active -> Color.Transparent
        raisedActive && dark -> scheme.surfaceContainerHigh
        raisedActive -> scheme.surfaceContainerLowest
        else -> scheme.primaryContainer
    }
    val borderMod = if (active && raisedActive && !dark) {
        Modifier.border(1.dp, scheme.outlineVariant, shape)
    } else Modifier
    Box(
        modifier.size(32.dp).clip(shape).background(background).then(borderMod).semantics {
            contentDescription = description
            if (active) selected = true
        }
            .clickable(role = Role.Button, enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        val color = when {
            active && raisedActive -> scheme.primary
            active -> scheme.onPrimaryContainer
            else -> scheme.onSurfaceVariant
        }
        WorkspaceIcon(glyph, Modifier.size(18.dp), if (enabled) color else color.copy(alpha = 0.38f))
    }
}

@Composable
internal fun WorkspaceIcon(glyph: WorkspaceGlyph, modifier: Modifier, tint: Color) {
    Canvas(modifier) {
        scale(size.width / 24f, size.height / 24f, pivot = Offset.Zero) {
            val stroke = Stroke(ICON_STROKE, cap = StrokeCap.Round, join = StrokeJoin.Round)
            fun line(x1: Float, y1: Float, x2: Float, y2: Float) {
                drawLine(tint, Offset(x1, y1), Offset(x2, y2), ICON_STROKE, StrokeCap.Round)
            }
            fun polyline(vararg points: Pair<Float, Float>, close: Boolean = false) {
                val path = Path().apply {
                    moveTo(points.first().first, points.first().second)
                    for (i in 1 until points.size) lineTo(points[i].first, points[i].second)
                    if (close) close()
                }
                drawPath(path, tint, style = stroke)
            }
            fun rect(x: Float, y: Float, w: Float, h: Float, r: Float = 2f) {
                drawRoundRect(tint, Offset(x, y), Size(w, h), CornerRadius(r), style = stroke)
            }
            fun circle(x: Float, y: Float, r: Float, filled: Boolean = false) {
                val center = Offset(x, y)
                if (filled) drawCircle(tint, r, center)
                else drawCircle(tint, r, center, style = stroke)
            }
            fun folder() {
                val path = Path().apply {
                    moveTo(3.5f, 7.5f)
                    cubicTo(3.5f, 6.4f, 4.4f, 5.5f, 5.5f, 5.5f)
                    lineTo(9.7f, 5.5f)
                    lineTo(11.7f, 7.5f)
                    lineTo(18.5f, 7.5f)
                    cubicTo(19.6f, 7.5f, 20.5f, 8.4f, 20.5f, 9.5f)
                    lineTo(20.5f, 17.5f)
                    cubicTo(20.5f, 18.6f, 19.6f, 19.5f, 18.5f, 19.5f)
                    lineTo(5.5f, 19.5f)
                    cubicTo(4.4f, 19.5f, 3.5f, 18.6f, 3.5f, 17.5f)
                    close()
                }
                drawPath(path, tint, style = stroke)
            }
            fun page() {
                val path = Path().apply {
                    moveTo(14f, 3.5f)
                    lineTo(7f, 3.5f)
                    cubicTo(5.9f, 3.5f, 5f, 4.4f, 5f, 5.5f)
                    lineTo(5f, 18.5f)
                    cubicTo(5f, 19.6f, 5.9f, 20.5f, 7f, 20.5f)
                    lineTo(17f, 20.5f)
                    cubicTo(18.1f, 20.5f, 19f, 19.6f, 19f, 18.5f)
                    lineTo(19f, 8.5f)
                    close()
                }
                drawPath(path, tint, style = stroke)
                polyline(14f to 3.5f, 14f to 8.5f, 19f to 8.5f)
            }
            when (glyph) {
                WorkspaceGlyph.BRAND_MARK -> {
                    line(12f, 20f, 12f, 11f)
                    val leftLeaf = Path().apply {
                        moveTo(12f, 13f)
                        cubicTo(12f, 8.5f, 8.5f, 5f, 4f, 5f)
                        cubicTo(4f, 9.5f, 7.5f, 13f, 12f, 13f)
                        close()
                    }
                    val rightLeaf = Path().apply {
                        moveTo(12f, 11f)
                        cubicTo(12f, 7f, 15f, 4f, 19f, 4f)
                        cubicTo(19f, 8f, 16f, 11f, 12f, 11f)
                        close()
                    }
                    drawPath(leftLeaf, tint, style = stroke)
                    drawPath(rightLeaf, tint, style = stroke)
                }
                WorkspaceGlyph.AGENT_NEW -> {
                    rect(4f, 4f, 16f, 16f, 3.5f)
                    line(12f, 8.5f, 12f, 15.5f)
                    line(8.5f, 12f, 15.5f, 12f)
                }
                WorkspaceGlyph.AGENT_HISTORY -> {
                    circle(12f, 12f, 8f)
                    polyline(12f to 8f, 12f to 12f, 14.8f to 13.8f)
                }
                WorkspaceGlyph.AGENT_TUNING -> {
                    line(4f, 7f, 13f, 7f)
                    line(17f, 7f, 20f, 7f)
                    circle(15f, 7f, 2f)
                    line(4f, 17f, 7f, 17f)
                    line(11f, 17f, 20f, 17f)
                    circle(9f, 17f, 2f)
                }
                WorkspaceGlyph.SETTINGS -> {
                    circle(12f, 12f, 3.1f)
                    val sym = Path().apply {
                        val teeth = 8
                        val outerR = 9.0f
                        val innerR = 6.9f
                        for (i in 0 until teeth) {
                            val base = Math.toRadians(i * 45.0)
                            val a0 = base - 0.19
                            val a1 = base - 0.11
                            val a2 = base + 0.11
                            val a3 = base + 0.19
                            val p0 = Offset((12 + innerR * kotlin.math.cos(a0)).toFloat(), (12 + innerR * kotlin.math.sin(a0)).toFloat())
                            val p1 = Offset((12 + outerR * kotlin.math.cos(a1)).toFloat(), (12 + outerR * kotlin.math.sin(a1)).toFloat())
                            val p2 = Offset((12 + outerR * kotlin.math.cos(a2)).toFloat(), (12 + outerR * kotlin.math.sin(a2)).toFloat())
                            val p3 = Offset((12 + innerR * kotlin.math.cos(a3)).toFloat(), (12 + innerR * kotlin.math.sin(a3)).toFloat())
                            if (i == 0) moveTo(p0.x, p0.y) else lineTo(p0.x, p0.y)
                            lineTo(p1.x, p1.y)
                            lineTo(p2.x, p2.y)
                            lineTo(p3.x, p3.y)
                        }
                        close()
                    }
                    drawPath(sym, tint, style = stroke)
                }
                WorkspaceGlyph.AGENT_SEND -> {
                    line(12f, 19f, 12f, 5f)
                    polyline(6.5f to 10.5f, 12f to 5f, 17.5f to 10.5f)
                }
                WorkspaceGlyph.AGENT_STOP -> {
                    drawRoundRect(tint, Offset(7f, 7f), Size(10f, 10f), CornerRadius(2f))
                }
                WorkspaceGlyph.LEFT, WorkspaceGlyph.RIGHT -> {
                    rect(3f, 4f, 18f, 16f, 2.5f)
                    val x = if (glyph == WorkspaceGlyph.LEFT) 9f else 15f
                    line(x, 4f, x, 20f)
                }
                WorkspaceGlyph.FOLDER, WorkspaceGlyph.ADD_FOLDER -> {
                    folder()
                    if (glyph == WorkspaceGlyph.ADD_FOLDER) {
                        line(12f, 11f, 12f, 16f)
                        line(9.5f, 13.5f, 14.5f, 13.5f)
                    }
                }
                WorkspaceGlyph.FILE, WorkspaceGlyph.TEXT, WorkspaceGlyph.ADD_FILE -> {
                    page()
                    if (glyph == WorkspaceGlyph.ADD_FILE) {
                        line(12f, 11.5f, 12f, 16.5f)
                        line(9.5f, 14f, 14.5f, 14f)
                    } else {
                        line(8.5f, 13f, 15.5f, 13f)
                        line(8.5f, 16.5f, if (glyph == WorkspaceGlyph.TEXT) 15.5f else 13f, 16.5f)
                    }
                }
                WorkspaceGlyph.CONFIG -> {
                    val leftBrace = Path().apply {
                        moveTo(9f, 5f)
                        cubicTo(7.5f, 5f, 6.5f, 5.8f, 6.5f, 7.5f)
                        lineTo(6.5f, 9.5f)
                        cubicTo(6.5f, 10.7f, 5.7f, 12f, 4.5f, 12f)
                        cubicTo(5.7f, 12f, 6.5f, 13.3f, 6.5f, 14.5f)
                        lineTo(6.5f, 16.5f)
                        cubicTo(6.5f, 18.2f, 7.5f, 19f, 9f, 19f)
                    }
                    val rightBrace = Path().apply {
                        moveTo(15f, 5f)
                        cubicTo(16.5f, 5f, 17.5f, 5.8f, 17.5f, 7.5f)
                        lineTo(17.5f, 9.5f)
                        cubicTo(17.5f, 10.7f, 18.3f, 12f, 19.5f, 12f)
                        cubicTo(18.3f, 12f, 17.5f, 13.3f, 17.5f, 14.5f)
                        lineTo(17.5f, 16.5f)
                        cubicTo(17.5f, 18.2f, 16.5f, 19f, 15f, 19f)
                    }
                    drawPath(leftBrace, tint, style = stroke)
                    drawPath(rightBrace, tint, style = stroke)
                }
                WorkspaceGlyph.DIAGRAM -> {
                    rect(8f, 3.5f, 8f, 4.5f, 1.2f)
                    rect(3f, 16f, 7f, 4.5f, 1.2f)
                    rect(14f, 16f, 7f, 4.5f, 1.2f)
                    line(12f, 8f, 12f, 12f)
                    polyline(6.5f to 16f, 6.5f to 12f, 17.5f to 12f, 17.5f to 16f)
                }
                WorkspaceGlyph.SEARCH -> {
                    circle(11f, 11f, 6.5f)
                    line(16f, 16f, 20.5f, 20.5f)
                }
                WorkspaceGlyph.TAG -> {
                    val path = Path().apply {
                        moveTo(4f, 6.5f)
                        cubicTo(4f, 5.1f, 5.1f, 4f, 6.5f, 4f)
                        lineTo(11.2f, 4f)
                        cubicTo(11.7f, 4f, 12.2f, 4.2f, 12.6f, 4.6f)
                        lineTo(19.6f, 11.6f)
                        cubicTo(20.4f, 12.4f, 20.4f, 13.6f, 19.6f, 14.4f)
                        lineTo(14.4f, 19.6f)
                        cubicTo(13.6f, 20.4f, 12.4f, 20.4f, 11.6f, 19.6f)
                        lineTo(4.6f, 12.6f)
                        cubicTo(4.2f, 12.2f, 4f, 11.7f, 4f, 11.2f)
                        close()
                    }
                    drawPath(path, tint, style = stroke)
                    circle(8.5f, 8.5f, 1.2f, filled = true)
                }
                WorkspaceGlyph.OUTLINE -> {
                    line(4f, 6f, 20f, 6f)
                    line(8f, 12f, 20f, 12f)
                    line(8f, 18f, 17f, 18f)
                }
                WorkspaceGlyph.MENU -> {
                    line(4f, 7f, 20f, 7f)
                    line(4f, 12f, 20f, 12f)
                    line(4f, 17f, 20f, 17f)
                }
                WorkspaceGlyph.LINKS -> {
                    val p1 = Path().apply {
                        moveTo(10f, 14f)
                        cubicTo(8.3f, 12.3f, 8.3f, 9.7f, 10f, 8f)
                        lineTo(12.5f, 5.5f)
                        cubicTo(14.2f, 3.8f, 16.8f, 3.8f, 18.5f, 5.5f)
                        cubicTo(20.2f, 7.2f, 20.2f, 9.8f, 18.5f, 11.5f)
                        lineTo(17f, 13f)
                    }
                    val p2 = Path().apply {
                        moveTo(14f, 10f)
                        cubicTo(15.7f, 11.7f, 15.7f, 14.3f, 14f, 16f)
                        lineTo(11.5f, 18.5f)
                        cubicTo(9.8f, 20.2f, 7.2f, 20.2f, 5.5f, 18.5f)
                        cubicTo(3.8f, 16.8f, 3.8f, 14.2f, 5.5f, 12.5f)
                        lineTo(7f, 11f)
                    }
                    drawPath(p1, tint, style = stroke)
                    drawPath(p2, tint, style = stroke)
                }
                WorkspaceGlyph.CHANGES -> {
                    page()
                    line(9.5f, 13f, 14.5f, 13f)
                    line(12f, 10.5f, 12f, 15.5f)
                    line(9.5f, 17.5f, 14.5f, 17.5f)
                }
                WorkspaceGlyph.AGENT -> {
                    val big = Path().apply {
                        moveTo(11f, 3.5f)
                        quadraticTo(11.6f, 7.7f, 17.5f, 10f)
                        quadraticTo(11.6f, 12.3f, 11f, 16.5f)
                        quadraticTo(10.4f, 12.3f, 4.5f, 10f)
                        quadraticTo(10.4f, 7.7f, 11f, 3.5f)
                        close()
                    }
                    val small = Path().apply {
                        moveTo(18.5f, 15.5f)
                        quadraticTo(18.8f, 17f, 21f, 18f)
                        quadraticTo(18.8f, 19f, 18.5f, 20.5f)
                        quadraticTo(18.2f, 19f, 16f, 18f)
                        quadraticTo(18.2f, 17f, 18.5f, 15.5f)
                        close()
                    }
                    drawPath(big, tint, style = stroke)
                    drawPath(small, tint, style = stroke)
                }
                WorkspaceGlyph.CODE -> {
                    polyline(8f to 8f, 4f to 12f, 8f to 16f)
                    polyline(16f to 8f, 20f to 12f, 16f to 16f)
                    line(13.5f, 6f, 10.5f, 18f)
                }
                WorkspaceGlyph.EDIT -> {
                    val body = Path().apply {
                        moveTo(4f, 20f)
                        lineTo(8.2f, 20f)
                        lineTo(19f, 9.2f)
                        cubicTo(19.8f, 8.4f, 19.8f, 7.1f, 19f, 6.2f)
                        lineTo(17.8f, 5f)
                        cubicTo(16.9f, 4.2f, 15.6f, 4.2f, 14.8f, 5f)
                        lineTo(4f, 15.8f)
                        close()
                    }
                    drawPath(body, tint, style = stroke)
                    line(13.5f, 6.5f, 17.5f, 10.5f)
                }
                WorkspaceGlyph.MORE -> for (y in listOf(5.5f, 12f, 18.5f)) circle(12f, y, 1.3f, filled = true)
                WorkspaceGlyph.CLOSE -> {
                    line(7f, 7f, 17f, 17f)
                    line(17f, 7f, 7f, 17f)
                }
                WorkspaceGlyph.COLLAPSE -> {
                    polyline(7f to 9f, 12f to 5f, 17f to 9f)
                    polyline(7f to 15f, 12f to 19f, 17f to 15f)
                }
                WorkspaceGlyph.LOCATE -> {
                    circle(12f, 12f, 6f)
                    circle(12f, 12f, 1.5f, filled = true)
                    line(12f, 3f, 12f, 6f)
                    line(12f, 18f, 12f, 21f)
                    line(3f, 12f, 6f, 12f)
                    line(18f, 12f, 21f, 12f)
                }
                WorkspaceGlyph.BACK -> {
                    polyline(11f to 6f, 5f to 12f, 11f to 18f)
                    line(5f, 12f, 19f, 12f)
                }
                WorkspaceGlyph.REFRESH -> {
                    drawArc(
                        tint,
                        startAngle = -55f,
                        sweepAngle = 290f,
                        useCenter = false,
                        topLeft = Offset(4.5f, 4.5f),
                        size = Size(15f, 15f),
                        style = stroke,
                    )
                    polyline(14f to 3.5f, 18f to 6.5f, 14f to 9.5f)
                }
                WorkspaceGlyph.COPY -> {
                    rect(9f, 9f, 11f, 11f, 2f)
                    val back = Path().apply {
                        moveTo(5f, 15f)
                        lineTo(4f, 15f)
                        cubicTo(2.9f, 15f, 2f, 14.1f, 2f, 13f)
                        lineTo(2f, 4f)
                        cubicTo(2f, 2.9f, 2.9f, 2f, 4f, 2f)
                        lineTo(13f, 2f)
                        cubicTo(14.1f, 2f, 15f, 2.9f, 15f, 4f)
                        lineTo(15f, 5f)
                    }
                    drawPath(back, tint, style = stroke)
                }
                WorkspaceGlyph.CHECK -> {
                    polyline(5.5f to 12.5f, 9.7f to 16.7f, 18.5f to 7.7f)
                }
                WorkspaceGlyph.CHECK_CIRCLE -> {
                    circle(12f, 12f, 8.5f)
                    polyline(8.5f to 12f, 11f to 14.5f, 15.5f to 9.5f)
                }
                WorkspaceGlyph.CHEVRON_RIGHT -> {
                    polyline(9f to 6f, 15f to 12f, 9f to 18f)
                }
                WorkspaceGlyph.CHEVRON_DOWN -> {
                    polyline(7f to 10f, 12f to 15f, 17f to 10f)
                }
                WorkspaceGlyph.WARNING -> {
                    polyline(12f to 4f, 3f to 19.5f, 21f to 19.5f, close = true)
                    line(12f, 10f, 12f, 14.5f)
                    circle(12f, 17.2f, 0.7f, filled = true)
                }
                WorkspaceGlyph.LIGHTBULB -> {
                    line(9f, 18f, 15f, 18f)
                    line(10f, 21f, 14f, 21f)
                    val bulb = Path().apply {
                        moveTo(9f, 15.5f)
                        cubicTo(8.7f, 14.5f, 8.2f, 13.9f, 7.6f, 13.1f)
                        cubicTo(6.6f, 12f, 6f, 10.6f, 6f, 9f)
                        cubicTo(6f, 5.7f, 8.7f, 3f, 12f, 3f)
                        cubicTo(15.3f, 3f, 18f, 5.7f, 18f, 9f)
                        cubicTo(18f, 10.6f, 17.4f, 12f, 16.4f, 13.1f)
                        cubicTo(15.8f, 13.9f, 15.3f, 14.5f, 15f, 15.5f)
                    }
                    drawPath(bulb, tint, style = stroke)
                }
                WorkspaceGlyph.INFO -> {
                    circle(12f, 12f, 8.5f)
                    line(12f, 11f, 12f, 16f)
                    circle(12f, 7.8f, 0.7f, filled = true)
                }
                WorkspaceGlyph.EXPAND_FOCUS -> {
                    polyline(15f to 4f, 20f to 4f, 20f to 9f)
                    polyline(9f to 20f, 4f to 20f, 4f to 15f)
                    line(20f, 4f, 14f, 10f)
                    line(4f, 20f, 10f, 14f)
                }
                WorkspaceGlyph.FMT_H2 -> {
                    line(4f, 6f, 4f, 18f)
                    line(12f, 6f, 12f, 18f)
                    line(4f, 12f, 12f, 12f)
                    val two = Path().apply {
                        moveTo(16f, 11f)
                        cubicTo(16f, 9.7f, 17f, 8.8f, 18.2f, 8.8f)
                        cubicTo(19.5f, 8.8f, 20.2f, 9.8f, 20.2f, 11f)
                        cubicTo(20.2f, 12.6f, 18f, 13.4f, 16f, 15.6f)
                        lineTo(16f, 17f)
                        lineTo(20.2f, 17f)
                    }
                    drawPath(two, tint, style = stroke)
                }
                WorkspaceGlyph.FMT_BOLD -> {
                    val b = Path().apply {
                        moveTo(7f, 5f)
                        lineTo(13f, 5f)
                        cubicTo(15.2f, 5f, 16.5f, 6.5f, 16.5f, 8.5f)
                        cubicTo(16.5f, 10.5f, 15.2f, 12f, 13f, 12f)
                        lineTo(7f, 12f)
                        close()
                        moveTo(7f, 12f)
                        lineTo(14f, 12f)
                        cubicTo(16.2f, 12f, 17.5f, 13.5f, 17.5f, 15.5f)
                        cubicTo(17.5f, 17.5f, 16.2f, 19f, 14f, 19f)
                        lineTo(7f, 19f)
                        close()
                    }
                    drawPath(b, tint, style = Stroke(2.0f, cap = StrokeCap.Round, join = StrokeJoin.Round))
                }
                WorkspaceGlyph.FMT_ITALIC -> {
                    line(10f, 5f, 18f, 5f)
                    line(6f, 19f, 14f, 19f)
                    line(14f, 5f, 10f, 19f)
                }
                WorkspaceGlyph.FMT_CODE -> {
                    polyline(8.5f to 8f, 4.5f to 12f, 8.5f to 16f)
                    polyline(15.5f to 8f, 19.5f to 12f, 15.5f to 16f)
                }
                WorkspaceGlyph.FMT_WIKILINK -> {
                    polyline(8f to 5f, 5f to 5f, 5f to 19f, 8f to 19f)
                    polyline(11f to 8f, 9f to 8f, 9f to 16f, 11f to 16f)
                    polyline(16f to 5f, 19f to 5f, 19f to 19f, 16f to 19f)
                    polyline(13f to 8f, 15f to 8f, 15f to 16f, 13f to 16f)
                }
                WorkspaceGlyph.FMT_LIST -> {
                    for (y in listOf(7f, 12f, 17f)) {
                        circle(5f, y, 1.2f, filled = true)
                        line(9.5f, y, 19.5f, y)
                    }
                }
                WorkspaceGlyph.FMT_TASK -> {
                    rect(4f, 5f, 14f, 14f, 3f)
                    polyline(8f to 12f, 10.5f to 14.5f, 15.5f to 9.5f)
                }
                WorkspaceGlyph.FMT_QUOTE -> {
                    line(5f, 6f, 5f, 18f)
                    line(10f, 8f, 19f, 8f)
                    line(10f, 12f, 19f, 12f)
                    line(10f, 16f, 16f, 16f)
                }
                WorkspaceGlyph.FMT_TABLE -> {
                    rect(3.5f, 5f, 17f, 14f, 2f)
                    line(3.5f, 10f, 20.5f, 10f)
                    line(3.5f, 14.5f, 20.5f, 14.5f)
                    line(9.5f, 5f, 9.5f, 19f)
                    line(15f, 5f, 15f, 19f)
                }
                WorkspaceGlyph.FMT_MATH -> {
                    polyline(18f to 6f, 7f to 6f, 12.5f to 12f, 7f to 18f, 18f to 18f)
                }
                WorkspaceGlyph.UNDO -> {
                    polyline(9f to 14f, 4f to 9f, 9f to 4f)
                    val arc = Path().apply {
                        moveTo(4f, 9f)
                        lineTo(14f, 9f)
                        cubicTo(17.5f, 9f, 20f, 11.4f, 20f, 14.5f)
                        cubicTo(20f, 17.6f, 17.5f, 20f, 14f, 20f)
                        lineTo(11f, 20f)
                    }
                    drawPath(arc, tint, style = stroke)
                }
                WorkspaceGlyph.REDO -> {
                    polyline(15f to 14f, 20f to 9f, 15f to 4f)
                    val arc = Path().apply {
                        moveTo(20f, 9f)
                        lineTo(10f, 9f)
                        cubicTo(6.5f, 9f, 4f, 11.4f, 4f, 14.5f)
                        cubicTo(4f, 17.6f, 6.5f, 20f, 10f, 20f)
                        lineTo(13f, 20f)
                    }
                    drawPath(arc, tint, style = stroke)
                }
                WorkspaceGlyph.ARROW_UP -> {
                    line(12f, 18f, 12f, 6f)
                    polyline(7f to 11f, 12f to 6f, 17f to 11f)
                }
                WorkspaceGlyph.ARROW_DOWN -> {
                    line(12f, 6f, 12f, 18f)
                    polyline(7f to 13f, 12f to 18f, 17f to 13f)
                }
                WorkspaceGlyph.REPLACE -> {
                    polyline(4f to 12f, 15f to 12f)
                    polyline(11f to 8f, 15f to 12f, 11f to 16f)
                    line(19f, 6f, 19f, 18f)
                }
                WorkspaceGlyph.REPLACE_ALL -> {
                    polyline(3f to 9f, 13f to 9f)
                    polyline(10f to 6f, 13f to 9f, 10f to 12f)
                    polyline(3f to 16f, 17f to 16f)
                    polyline(14f to 13f, 17f to 16f, 14f to 19f)
                }
            }
        }
    }
}
