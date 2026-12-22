// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

internal enum class WorkspaceGlyph {
    LEFT, RIGHT, FOLDER, FILE, TEXT, DIAGRAM, SEARCH, TAG, OUTLINE, LINKS, CHANGES, AGENT,
    CODE, EDIT, MORE, CLOSE, ADD_FILE, ADD_FOLDER, COLLAPSE, LOCATE, MENU, BACK, AGENT_NEW, AGENT_HISTORY, SETTINGS, AGENT_SEND, AGENT_STOP, REFRESH,
}

@Composable
internal fun WorkspaceButton(
    glyph: WorkspaceGlyph,
    label: Int,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    active: Boolean = false,
    onClick: () -> Unit,
) {
    val description = stringResource(label)
    val shape = RoundedCornerShape(6.dp)
    val background = if (active) MaterialTheme.colorScheme.primaryContainer else Color.Transparent
    Box(
        modifier.size(32.dp).clip(shape).background(background).semantics {
            contentDescription = description
            if (active) selected = true
        }
            .clickable(role = Role.Button, enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        val color = if (active) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant
        WorkspaceIcon(glyph, Modifier.size(18.dp), if (enabled) color else color.copy(alpha = 0.38f))
    }
}

@Composable
internal fun WorkspaceIcon(glyph: WorkspaceGlyph, modifier: Modifier, tint: Color) {
    Canvas(modifier) {
        scale(size.width / 24f, size.height / 24f, pivot = Offset.Zero) {
            fun line(x1: Int, y1: Int, x2: Int, y2: Int) {
                drawLine(tint, Offset(x1.toFloat(), y1.toFloat()), Offset(x2.toFloat(), y2.toFloat()), 1.7f, StrokeCap.Round)
            }
            fun polyline(vararg points: Pair<Int, Int>) {
                points.asList().zipWithNext().forEach { (a, b) -> line(a.first, a.second, b.first, b.second) }
            }
            fun rect(x: Int, y: Int, w: Int, h: Int) {
                drawRoundRect(tint, Offset(x.toFloat(), y.toFloat()), Size(w.toFloat(), h.toFloat()),
                    CornerRadius(1.7f), style = Stroke(1.7f))
            }
            fun circle(x: Int, y: Int, r: Int, filled: Boolean = false) {
                val center = Offset(x.toFloat(), y.toFloat())
                if (filled) drawCircle(tint, r.toFloat(), center)
                else drawCircle(tint, r.toFloat(), center, style = Stroke(1.7f))
            }
            fun folder() = polyline(3 to 19, 3 to 5, 9 to 5, 12 to 8, 21 to 8, 21 to 19, 3 to 19)
            fun page() {
                polyline(5 to 21, 5 to 3, 14 to 3, 19 to 8, 19 to 21, 5 to 21)
                polyline(14 to 3, 14 to 8, 19 to 8)
            }
            when (glyph) {
                WorkspaceGlyph.AGENT_NEW -> {
                    rect(4, 4, 16, 16)
                    line(8, 12, 16, 12)
                    line(12, 8, 12, 16)
                }
                WorkspaceGlyph.AGENT_HISTORY -> {
                    circle(12, 12, 8)
                    polyline(12 to 7, 12 to 12, 16 to 14)
                }
                WorkspaceGlyph.SETTINGS -> {
                    line(4, 6, 20, 6)
                    line(4, 12, 20, 12)
                    line(4, 18, 20, 18)
                    circle(8, 6, 2, filled = true)
                    circle(16, 12, 2, filled = true)
                    circle(10, 18, 2, filled = true)
                }
                WorkspaceGlyph.AGENT_SEND -> {
                    polyline(6 to 10, 12 to 4, 18 to 10)
                    line(12, 4, 12, 20)
                }
                WorkspaceGlyph.AGENT_STOP -> rect(6, 6, 12, 12)
                WorkspaceGlyph.LEFT, WorkspaceGlyph.RIGHT -> {
                    rect(3, 4, 18, 16)
                    val x = if (glyph == WorkspaceGlyph.LEFT) 9 else 15
                    line(x, 4, x, 20)
                }
                WorkspaceGlyph.FOLDER, WorkspaceGlyph.ADD_FOLDER -> {
                    folder()
                    if (glyph == WorkspaceGlyph.ADD_FOLDER) {
                        line(9, 14, 15, 14)
                        line(12, 11, 12, 17)
                    }
                }
                WorkspaceGlyph.FILE, WorkspaceGlyph.TEXT, WorkspaceGlyph.ADD_FILE -> {
                    page()
                    line(8, 12, 16, 12)
                    if (glyph == WorkspaceGlyph.ADD_FILE) line(12, 9, 12, 15)
                    else if (glyph == WorkspaceGlyph.TEXT) line(8, 16, 16, 16)
                    else line(8, 16, 13, 16)
                }
                WorkspaceGlyph.DIAGRAM -> {
                    rect(8, 3, 8, 5)
                    rect(3, 16, 7, 5)
                    rect(14, 16, 7, 5)
                    polyline(12 to 8, 12 to 12, 6 to 12, 6 to 16)
                    polyline(12 to 12, 17 to 12, 17 to 16)
                }
                WorkspaceGlyph.SEARCH -> {
                    circle(10, 10, 6)
                    line(15, 15, 21, 21)
                }
                WorkspaceGlyph.TAG -> {
                    polyline(3 to 4, 11 to 4, 21 to 14, 14 to 21, 3 to 11, 3 to 4)
                    circle(7, 8, 1, true)
                }
                WorkspaceGlyph.OUTLINE, WorkspaceGlyph.MENU -> {
                    for (y in listOf(6, 12, 18)) {
                        line(if (glyph == WorkspaceGlyph.OUTLINE && y != 6) 8 else 4, y, 20, y)
                    }
                }
                WorkspaceGlyph.LINKS -> {
                    polyline(10 to 7, 14 to 3, 18 to 3, 21 to 6, 21 to 10, 17 to 14)
                    polyline(14 to 17, 10 to 21, 6 to 21, 3 to 18, 3 to 14, 7 to 10)
                    line(8, 16, 16, 8)
                }
                WorkspaceGlyph.CHANGES -> {
                    line(4, 7, 10, 7)
                    line(7, 4, 7, 10)
                    line(14, 17, 20, 17)
                }
                WorkspaceGlyph.AGENT -> {
                    val path = Path().apply {
                        moveTo(12f, 2f)
                        quadraticTo(13f, 10f, 22f, 12f)
                        quadraticTo(13f, 14f, 12f, 22f)
                        quadraticTo(11f, 14f, 2f, 12f)
                        quadraticTo(11f, 10f, 12f, 2f)
                        close()
                    }
                    drawPath(path, tint, style = Stroke(1.7f))
                }
                WorkspaceGlyph.CODE -> {
                    polyline(8 to 6, 2 to 12, 8 to 18)
                    polyline(16 to 6, 22 to 12, 16 to 18)
                    line(14, 5, 10, 19)
                }
                WorkspaceGlyph.EDIT -> {
                    polyline(4 to 20, 5 to 15, 16 to 4, 20 to 8, 9 to 19, 4 to 20)
                    line(14, 6, 18, 10)
                }
                WorkspaceGlyph.MORE -> for (y in listOf(5, 12, 19)) circle(12, y, 1, true)
                WorkspaceGlyph.CLOSE -> {
                    line(6, 6, 18, 18)
                    line(18, 6, 6, 18)
                }
                WorkspaceGlyph.COLLAPSE -> {
                    polyline(6 to 9, 12 to 4, 18 to 9)
                    polyline(6 to 15, 12 to 20, 18 to 15)
                }
                WorkspaceGlyph.LOCATE -> {
                    circle(12, 12, 7)
                    circle(12, 12, 2, true)
                    line(12, 2, 12, 5)
                    line(12, 19, 12, 22)
                    line(2, 12, 5, 12)
                    line(19, 12, 22, 12)
                }
                WorkspaceGlyph.BACK -> {
                    polyline(11 to 5, 4 to 12, 11 to 19)
                    line(4, 12, 20, 12)
                }
                WorkspaceGlyph.REFRESH -> {
                    drawArc(
                        tint,
                        startAngle = -60f,
                        sweepAngle = 290f,
                        useCenter = false,
                        topLeft = Offset(4f, 4f),
                        size = Size(16f, 16f),
                        style = Stroke(1.7f, cap = StrokeCap.Round),
                    )
                    polyline(14 to 3, 18 to 6, 14 to 9)
                }
            }
        }
    }
}
