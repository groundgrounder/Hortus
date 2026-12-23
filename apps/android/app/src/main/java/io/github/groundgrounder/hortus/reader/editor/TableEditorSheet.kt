// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.ui.WorkspaceGlyph
import io.github.groundgrounder.hortus.reader.ui.WorkspaceIcon
import io.github.groundgrounder.hortus.ui.verticalScrollbar

internal data class TableEditorSession(
    val range: SourceRange,
    val model: TableModel,
    val originalSlice: String,
)

private enum class TableGlyph {
    ROW_ABOVE,
    ROW_BELOW,
    ROW_DELETE,
    COL_LEFT,
    COL_RIGHT,
    COL_DELETE,
    ALIGN_LEFT,
    ALIGN_CENTER,
    ALIGN_RIGHT,
}

@Composable
internal fun TableEditorSheet(
    initialModel: TableModel,
    palette: ReaderPalette,
    tablet: Boolean,
    committing: Boolean,
    onCommit: (TableModel) -> Unit,
    onSource: () -> Unit,
    onCancel: () -> Unit,
) {
    var model by remember(initialModel) { mutableStateOf(initialModel) }
    var cellValues by remember(initialModel) {
        mutableStateOf(
            initialModel.rows.map { row ->
                row.map { text -> TextFieldValue(text, TextRange(text.length)) }
            },
        )
    }
    var focused by remember(initialModel) { mutableStateOf(TableCellCoord(0, 0)) }
    // 手机端打开时先完整展示表格与操作栏，点击单元格后再唤起软键盘；平板端直接聚焦便于硬件键盘输入。
    var pendingFocus by remember(initialModel, tablet) {
        mutableStateOf<TableCellCoord?>(if (tablet) TableCellCoord(0, 0) else null)
    }
    val focusRequesters = remember(initialModel) { mutableStateMapOf<TableCellCoord, FocusRequester>() }

    fun snapshotModel(): TableModel {
        val escapedRows = cellValues.map { row ->
            row.map { field -> TableModel.escapeCell(field.text) }
        }
        return model.copy(rows = escapedRows)
    }

    fun applyStructural(result: Pair<TableModel, TableCellCoord>?) {
        val (nextModel, nextFocus) = result ?: return
        model = nextModel
        cellValues = nextModel.rows.map { row ->
            row.map { text -> TextFieldValue(text, TextRange(text.length)) }
        }
        val clamped = nextModel.clamped(nextFocus)
        focused = clamped
        pendingFocus = clamped
    }

    // 工具栏动作始终作用于 `focused` 记录的当前单元格列；该状态只在单元格获得焦点或结构变更时更新，
    // 点击操作栏按钮（会短暂移走文本焦点）不会丢失当前列，避免对齐/插列落到旧列上。
    fun setAlignment(alignment: TableColumnAlignment) {
        val targetColumn = model.clamped(focused).column
        val (updated, changed) = snapshotModel().settingAlignment(alignment, targetColumn)
        if (changed) {
            model = updated
        }
    }

    fun navigateNext() {
        val col = focused.column
        val row = focused.row
        if (col + 1 < model.columnCount) {
            pendingFocus = TableCellCoord(row, col + 1)
        } else if (row + 1 < model.rowCount) {
            pendingFocus = TableCellCoord(row + 1, 0)
        } else {
            applyStructural(snapshotModel().insertingRowBelow(focused, focusFirstColumn = true))
        }
    }

    fun navigatePrevious() {
        val col = focused.column
        val row = focused.row
        when {
            col > 0 -> pendingFocus = TableCellCoord(row, col - 1)
            row > 0 -> pendingFocus = TableCellCoord(row - 1, model.columnCount - 1)
        }
    }

    fun navigateDown() {
        if (focused.row + 1 < model.rowCount) {
            pendingFocus = TableCellCoord(focused.row + 1, focused.column)
        }
    }

    LaunchedEffect(pendingFocus, model.rowCount, model.columnCount) {
        val target = pendingFocus ?: return@LaunchedEffect
        val requester = focusRequesters[target] ?: return@LaunchedEffect
        runCatching { requester.requestFocus() }
        pendingFocus = null
    }

    val safeFocus = model.clamped(focused)
    val currentAlign = model.alignments.getOrNull(safeFocus.column) ?: TableColumnAlignment.LEFT
    val vScroll = rememberScrollState()
    val hScroll = rememberScrollState()
    val shape = RoundedCornerShape(12.dp)

    BackHandler(enabled = !committing, onBack = onCancel)

    // 使用同窗遮罩层而非独立 Dialog 窗口，确保 Android 15/16 边缘手势条、IME inset 与焦点归还一致。
    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.28f))
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = {},
            )
            .windowInsetsPadding(WindowInsets.statusBars.union(WindowInsets.navigationBars).union(WindowInsets.ime))
            .padding(horizontal = if (tablet) 24.dp else 8.dp, vertical = if (tablet) 20.dp else 12.dp),
        contentAlignment = if (tablet) Alignment.Center else Alignment.BottomCenter,
    ) {
        Surface(
            modifier = Modifier
                .then(if (tablet) Modifier.widthIn(max = 860.dp) else Modifier)
                .fillMaxWidth()
                .border(1.dp, palette.rule, shape)
                .onPreviewKeyEvent { event ->
                    if (event.type == KeyEventType.KeyDown &&
                        event.key == Key.Escape &&
                        !event.isShiftPressed &&
                        !event.isCtrlPressed &&
                        !event.isMetaPressed &&
                        !event.isAltPressed
                    ) {
                        val activeField = cellValues.getOrNull(safeFocus.row)?.getOrNull(safeFocus.column)
                        if (activeField?.composition == null && !committing) {
                            onCommit(snapshotModel())
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                },
            shape = shape,
            color = palette.surface,
            tonalElevation = 0.dp,
            shadowElevation = 6.dp,
        ) {
            Column(Modifier.fillMaxWidth()) {
                TableActionBar(
                    tablet = tablet,
                    canInsertRowAbove = !committing && model.canInsertRowAbove(safeFocus.row),
                    canInsertRowBelow = !committing && model.canInsertRowBelow(safeFocus.row),
                    canDeleteRow = !committing && model.canDeleteRow(safeFocus.row),
                    canInsertColLeft = !committing && model.canInsertColumnLeft(safeFocus.column),
                    canInsertColRight = !committing && model.canInsertColumnRight(safeFocus.column),
                    canDeleteCol = !committing && model.canDeleteColumn(safeFocus.column),
                    currentAlignment = currentAlign,
                    palette = palette,
                    enabled = !committing,
                    onRowAbove = { applyStructural(snapshotModel().insertingRowAbove(safeFocus)) },
                    onRowBelow = { applyStructural(snapshotModel().insertingRowBelow(safeFocus)) },
                    onRowDelete = { applyStructural(snapshotModel().deletingRow(safeFocus)) },
                    onColLeft = { applyStructural(snapshotModel().insertingColumnLeft(safeFocus)) },
                    onColRight = { applyStructural(snapshotModel().insertingColumnRight(safeFocus)) },
                    onColDelete = { applyStructural(snapshotModel().deletingColumn(safeFocus)) },
                    onAlign = ::setAlignment,
                    onSource = onSource,
                    onCancel = onCancel,
                    onDone = { onCommit(snapshotModel()) },
                )
                HorizontalDivider(color = palette.rule)
                BoxWithConstraints(
                    Modifier
                        .weight(1f, fill = false)
                        .fillMaxWidth()
                        .verticalScrollbar(vScroll)
                        .padding(horizontal = 10.dp, vertical = 10.dp),
                ) {
                    val columnWidths = remember(model.rows, model.columnCount, maxWidth, tablet) {
                        computeEditorColumnWidths(model, maxWidth, tablet)
                    }
                    val totalGridWidth = remember(columnWidths) {
                        columnWidths.fold(0.dp) { acc, item -> acc + item }
                    }
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .verticalScroll(vScroll)
                            .horizontalScroll(hScroll),
                    ) {
                        Column(
                            Modifier
                                .width(totalGridWidth)
                                .border(1.dp, palette.rule),
                        ) {
                            for (row in 0 until model.rowCount) {
                                val isHeader = row == 0
                                if (row > 0) {
                                    HorizontalDivider(color = palette.rule, thickness = 1.dp)
                                }
                                Row(
                                    Modifier
                                        .fillMaxWidth()
                                        .height(IntrinsicSize.Min)
                                        .background(
                                            if (isHeader) palette.codeBackground.copy(alpha = 0.55f)
                                            else Color.Transparent,
                                        ),
                                ) {
                                    for (col in 0 until model.columnCount) {
                                        if (col > 0) {
                                            Box(
                                                Modifier
                                                    .fillMaxHeight()
                                                    .width(1.dp)
                                                    .background(palette.rule),
                                            )
                                        }
                                        val coord = TableCellCoord(row, col)
                                        val requester = focusRequesters.getOrPut(coord) { FocusRequester() }
                                        val field = cellValues.getOrNull(row)?.getOrNull(col)
                                            ?: TextFieldValue("")
                                        val alignment = model.alignments.getOrNull(col)
                                            ?: TableColumnAlignment.LEFT
                                        val textAlign = when (alignment) {
                                            TableColumnAlignment.LEFT -> TextAlign.Start
                                            TableColumnAlignment.CENTER -> TextAlign.Center
                                            TableColumnAlignment.RIGHT -> TextAlign.End
                                        }
                                        val isFocusedCell = safeFocus == coord
                                        Box(
                                            Modifier
                                                .width(columnWidths[col])
                                                .fillMaxHeight()
                                                .then(
                                                    if (isFocusedCell) {
                                                        Modifier.border(1.5.dp, palette.accent)
                                                    } else {
                                                        Modifier
                                                    },
                                                )
                                                .padding(horizontal = 10.dp, vertical = 8.dp),
                                            contentAlignment = when (alignment) {
                                                TableColumnAlignment.LEFT -> Alignment.CenterStart
                                                TableColumnAlignment.CENTER -> Alignment.Center
                                                TableColumnAlignment.RIGHT -> Alignment.CenterEnd
                                            },
                                        ) {
                                            BasicTextField(
                                                value = field,
                                                onValueChange = { next ->
                                                    cellValues = cellValues.mapIndexed { r, rowList ->
                                                        if (r == row) {
                                                            rowList.mapIndexed { c, value ->
                                                                if (c == col) next else value
                                                            }
                                                        } else {
                                                            rowList
                                                        }
                                                    }
                                                },
                                                enabled = !committing,
                                                textStyle = MaterialTheme.typography.bodyMedium.copy(
                                                    color = palette.text,
                                                    fontWeight = if (isHeader) FontWeight.Bold else FontWeight.Normal,
                                                    textAlign = textAlign,
                                                ),
                                                cursorBrush = SolidColor(palette.accent),
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .focusRequester(requester)
                                                    .onFocusChanged { focusState ->
                                                        if (focusState.isFocused) {
                                                            focused = coord
                                                        }
                                                    }
                                                    .onPreviewKeyEvent { event ->
                                                        if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                                                        val latest = cellValues.getOrNull(row)?.getOrNull(col) ?: field
                                                        if (latest.composition != null) return@onPreviewKeyEvent false
                                                        val noMods = !event.isShiftPressed && !event.isCtrlPressed &&
                                                            !event.isMetaPressed && !event.isAltPressed
                                                        val shiftOnly = event.isShiftPressed && !event.isCtrlPressed &&
                                                            !event.isMetaPressed && !event.isAltPressed
                                                        when {
                                                            event.key == Key.Tab && noMods -> {
                                                                navigateNext()
                                                                true
                                                            }
                                                            event.key == Key.Tab && shiftOnly -> {
                                                                navigatePrevious()
                                                                true
                                                            }
                                                            (event.key == Key.Enter || event.key == Key.NumPadEnter) && shiftOnly -> {
                                                                val start = latest.selection.min.coerceIn(0, latest.text.length)
                                                                val end = latest.selection.max.coerceIn(start, latest.text.length)
                                                                val updated = latest.text.replaceRange(start, end, "\n")
                                                                val nextValue = TextFieldValue(updated, TextRange(start + 1))
                                                                cellValues = cellValues.mapIndexed { r, rowList ->
                                                                    if (r == row) {
                                                                        rowList.mapIndexed { c, value ->
                                                                            if (c == col) nextValue else value
                                                                        }
                                                                    } else {
                                                                        rowList
                                                                    }
                                                                }
                                                                true
                                                            }
                                                            (event.key == Key.Enter || event.key == Key.NumPadEnter) && noMods -> {
                                                                navigateDown()
                                                                true
                                                            }
                                                            else -> false
                                                        }
                                                    },
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

private fun computeEditorColumnWidths(
    model: TableModel,
    availableWidth: Dp,
    tablet: Boolean,
): List<Dp> {
    if (model.columnCount <= 0) return emptyList()
    val minCol = if (tablet) 128.dp else 112.dp
    val maxCol = if (tablet) 260.dp else 220.dp
    val rawWidths = List(model.columnCount) { col ->
        var maxUnits = 8
        for (row in model.rows) {
            val units = TableModel.sourceWidth(row.getOrNull(col).orEmpty())
            if (units > maxUnits) maxUnits = units
        }
        (maxUnits * 9.5f + 24f).dp.coerceIn(minCol, maxCol)
    }
    val innerWidth = (availableWidth - 20.dp).coerceAtLeast(minCol)
    val rawSum = rawWidths.fold(0.dp) { acc, item -> acc + item }
    return if (rawSum < innerWidth) {
        val extraPerCol = (innerWidth - rawSum) / model.columnCount
        rawWidths.map { it + extraPerCol }
    } else {
        rawWidths
    }
}

@Composable
private fun TableActionBar(
    tablet: Boolean,
    canInsertRowAbove: Boolean,
    canInsertRowBelow: Boolean,
    canDeleteRow: Boolean,
    canInsertColLeft: Boolean,
    canInsertColRight: Boolean,
    canDeleteCol: Boolean,
    currentAlignment: TableColumnAlignment,
    palette: ReaderPalette,
    enabled: Boolean,
    onRowAbove: () -> Unit,
    onRowBelow: () -> Unit,
    onRowDelete: () -> Unit,
    onColLeft: () -> Unit,
    onColRight: () -> Unit,
    onColDelete: () -> Unit,
    onAlign: (TableColumnAlignment) -> Unit,
    onSource: () -> Unit,
    onCancel: () -> Unit,
    onDone: () -> Unit,
) {
    // 手机端（411 dp 竖屏）收窄图标槽宽与操作胶囊内边距，保证 9 枚行列/对齐图标在水平滚动容器
    // 内完整可见并留出到右侧分割线的安全余量；Source 仍可滚动触达。平板保持原有宽松尺寸。
    val glyphSize = if (tablet) 28.dp else 26.dp
    val glyphDividerPadding = if (tablet) 1.dp else 0.dp
    val rightDividerPadding = if (tablet) 2.dp else 1.dp
    val primaryPillPadding = if (tablet) 10.dp else 8.dp
    val secondaryPillPadding = if (tablet) 7.dp else 5.dp
    val pillSpacing = if (tablet) 2.dp else 1.dp
    val sourcePadding = if (tablet) 7.dp else 6.dp
    Row(
        Modifier
            .fillMaxWidth()
            .height(44.dp)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier
                .weight(1f)
                .horizontalScroll(rememberScrollState()),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(0.dp),
        ) {
            TableGlyphButton(TableGlyph.ROW_ABOVE, glyphSize, R.string.editor_table_row_above, canInsertRowAbove, false, Role.Button, palette, onRowAbove)
            TableGlyphButton(TableGlyph.ROW_BELOW, glyphSize, R.string.editor_table_row_below, canInsertRowBelow, false, Role.Button, palette, onRowBelow)
            TableGlyphButton(TableGlyph.ROW_DELETE, glyphSize, R.string.editor_table_row_delete, canDeleteRow, false, Role.Button, palette, onRowDelete)
            VerticalDivider(Modifier.height(18.dp).padding(horizontal = glyphDividerPadding), color = palette.rule)
            TableGlyphButton(TableGlyph.COL_LEFT, glyphSize, R.string.editor_table_col_left, canInsertColLeft, false, Role.Button, palette, onColLeft)
            TableGlyphButton(TableGlyph.COL_RIGHT, glyphSize, R.string.editor_table_col_right, canInsertColRight, false, Role.Button, palette, onColRight)
            TableGlyphButton(TableGlyph.COL_DELETE, glyphSize, R.string.editor_table_col_delete, canDeleteCol, false, Role.Button, palette, onColDelete)
            VerticalDivider(Modifier.height(18.dp).padding(horizontal = glyphDividerPadding), color = palette.rule)
            // 三枚对齐按钮构成互斥选择组，使用 Role.Tab 让语义 selected 直接映射到无障碍 isSelected（与设置页分段选择一致）。
            TableGlyphButton(
                TableGlyph.ALIGN_LEFT,
                glyphSize,
                R.string.editor_table_align_left,
                enabled,
                currentAlignment == TableColumnAlignment.LEFT,
                Role.Tab,
                palette,
            ) { onAlign(TableColumnAlignment.LEFT) }
            TableGlyphButton(
                TableGlyph.ALIGN_CENTER,
                glyphSize,
                R.string.editor_table_align_center,
                enabled,
                currentAlignment == TableColumnAlignment.CENTER,
                Role.Tab,
                palette,
            ) { onAlign(TableColumnAlignment.CENTER) }
            TableGlyphButton(
                TableGlyph.ALIGN_RIGHT,
                glyphSize,
                R.string.editor_table_align_right,
                enabled,
                currentAlignment == TableColumnAlignment.RIGHT,
                Role.Tab,
                palette,
            ) { onAlign(TableColumnAlignment.RIGHT) }
            VerticalDivider(Modifier.height(18.dp).padding(horizontal = glyphDividerPadding), color = palette.rule)
            TableSourceButton(enabled = enabled, padding = sourcePadding, palette = palette, onClick = onSource)
        }
        VerticalDivider(Modifier.height(20.dp).padding(horizontal = rightDividerPadding), color = palette.rule)
        TableActionPill(R.string.reader_cancel, enabled = enabled, primary = false, horizontalPadding = secondaryPillPadding, palette = palette, onClick = onCancel)
        Spacer(Modifier.width(pillSpacing))
        TableActionPill(R.string.editor_done, enabled = enabled, primary = true, horizontalPadding = primaryPillPadding, palette = palette, onClick = onDone)
    }
}

@Composable
private fun TableSourceButton(
    enabled: Boolean,
    padding: Dp,
    palette: ReaderPalette,
    onClick: () -> Unit,
) {
    val label = stringResource(R.string.editor_table_source)
    val tint = if (enabled) palette.muted else palette.muted.copy(alpha = 0.34f)
    Row(
        Modifier
            .height(32.dp)
            .clip(RoundedCornerShape(8.dp))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = padding)
            .semantics { contentDescription = label },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        WorkspaceIcon(WorkspaceGlyph.CODE, Modifier.size(15.dp), tint)
        Text(
            label,
            color = tint,
            style = MaterialTheme.typography.labelMedium,
            maxLines = 1,
        )
    }
}

@Composable
private fun TableActionPill(
    labelRes: Int,
    enabled: Boolean,
    primary: Boolean,
    horizontalPadding: Dp,
    palette: ReaderPalette,
    onClick: () -> Unit,
) {
    val label = stringResource(labelRes)
    val scheme = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(8.dp)
    val bg = when {
        primary && enabled -> scheme.primary
        primary -> scheme.primary.copy(alpha = 0.38f)
        else -> Color.Transparent
    }
    val fg = when {
        primary -> scheme.onPrimary
        enabled -> palette.muted
        else -> palette.muted.copy(alpha = 0.34f)
    }
    Box(
        Modifier
            .height(30.dp)
            .clip(shape)
            .background(bg)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = horizontalPadding)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            color = fg,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
        )
    }
}

@Composable
private fun TableGlyphButton(
    glyph: TableGlyph,
    slotSize: Dp,
    labelRes: Int,
    enabled: Boolean,
    active: Boolean,
    role: Role,
    palette: ReaderPalette,
    onClick: () -> Unit,
) {
    val label = stringResource(labelRes)
    val tint = when {
        !enabled -> palette.muted.copy(alpha = 0.34f)
        active -> palette.accent
        else -> palette.muted
    }
    val bg = if (active) MaterialTheme.colorScheme.primaryContainer else Color.Transparent
    Box(
        Modifier
            .size(slotSize)
            .clip(RoundedCornerShape(8.dp))
            .background(bg)
            .semantics {
                contentDescription = label
                if (active) selected = true
            }
            .clickable(enabled = enabled, role = role, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.size(16.dp)) {
            scale(size.width / 24f, size.height / 24f, pivot = Offset.Zero) {
                fun line(x1: Float, y1: Float, x2: Float, y2: Float, stroke: Float = 1.65f) {
                    drawLine(tint, Offset(x1, y1), Offset(x2, y2), stroke, StrokeCap.Round)
                }
                when (glyph) {
                    TableGlyph.ROW_ABOVE -> {
                        line(4f, 15f, 20f, 15f)
                        line(4f, 19f, 20f, 19f)
                        line(12f, 4f, 12f, 11f)
                        line(8.5f, 7.5f, 15.5f, 7.5f)
                    }
                    TableGlyph.ROW_BELOW -> {
                        line(4f, 5f, 20f, 5f)
                        line(4f, 9f, 20f, 9f)
                        line(12f, 13f, 12f, 20f)
                        line(8.5f, 16.5f, 15.5f, 16.5f)
                    }
                    TableGlyph.ROW_DELETE -> {
                        line(4f, 6f, 20f, 6f)
                        line(4f, 18f, 20f, 18f)
                        line(9f, 12f, 15f, 12f)
                    }
                    TableGlyph.COL_LEFT -> {
                        line(15f, 4f, 15f, 20f)
                        line(19f, 4f, 19f, 20f)
                        line(4f, 12f, 11f, 12f)
                        line(7.5f, 8.5f, 7.5f, 15.5f)
                    }
                    TableGlyph.COL_RIGHT -> {
                        line(5f, 4f, 5f, 20f)
                        line(9f, 4f, 9f, 20f)
                        line(13f, 12f, 20f, 12f)
                        line(16.5f, 8.5f, 16.5f, 15.5f)
                    }
                    TableGlyph.COL_DELETE -> {
                        line(6f, 4f, 6f, 20f)
                        line(18f, 4f, 18f, 20f)
                        line(12f, 9f, 12f, 15f)
                    }
                    TableGlyph.ALIGN_LEFT -> {
                        line(4f, 6f, 20f, 6f)
                        line(4f, 12f, 14f, 12f)
                        line(4f, 18f, 18f, 18f)
                    }
                    TableGlyph.ALIGN_CENTER -> {
                        line(4f, 6f, 20f, 6f)
                        line(7f, 12f, 17f, 12f)
                        line(5f, 18f, 19f, 18f)
                    }
                    TableGlyph.ALIGN_RIGHT -> {
                        line(4f, 6f, 20f, 6f)
                        line(10f, 12f, 20f, 12f)
                        line(6f, 18f, 20f, 18f)
                    }
                }
            }
        }
    }
}
