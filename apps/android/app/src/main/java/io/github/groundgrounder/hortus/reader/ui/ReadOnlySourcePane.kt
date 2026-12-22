// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import android.graphics.Typeface
import android.text.SpannableString
import android.text.Spanned
import android.util.TypedValue
import android.view.Gravity
import android.view.ViewGroup
import android.widget.ScrollView
import android.widget.TextView
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.doOnPreDraw
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.DocumentSession
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.reader.editor.EditorAnalysis
import io.github.groundgrounder.hortus.reader.editor.EditorAnalyzer
import io.github.groundgrounder.hortus.reader.editor.EditorTextSpan
import io.github.groundgrounder.hortus.reader.editor.TextLineSpacingSpan
import io.github.groundgrounder.hortus.reader.editor.isValidParagraphBoundary
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel
import io.github.groundgrounder.hortus.ui.applyHortusVerticalScrollbar
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import kotlin.math.ceil

private class ReadOnlySourceViewState {
    var applied: SpannableString? = null
    var restored: Boolean = false
    var scrollbarKey: Pair<Int, Float>? = null
}

/**
 * 阅读态 + 源码模式下的只读等宽源码视图：
 * 复用 Rust `sourceStyles` 着色与平板 740 dp 居中列宽，支持文本选择与滚动，
 * 不获取编辑焦点、不弹出软键盘、不显示编辑格式栏，也不触发保存提示。
 */
@Composable
internal fun ReadOnlySourcePane(
    viewModel: ReaderViewModel,
    content: NoteContent,
    bodySize: Float,
    palette: ReaderPalette,
    tablet: Boolean,
    modifier: Modifier = Modifier,
) {
    val settings by viewModel.appSettings.collectAsStateWithLifecycle()
    val density = LocalDensity.current
    val gutter = with(density) { 24.dp.roundToPx() }
    var analysis by remember(content.path, content.vaultPath) { mutableStateOf<EditorAnalysis?>(null) }
    val initialAnchor = remember(content.path, content.vaultPath) {
        viewModel.readOnlySourceAnchor(content.path)
    }
    val viewState = remember(content.path, content.vaultPath) { ReadOnlySourceViewState() }

    Column(modifier) {
        if (content.readOnlyReason != null) {
            ReadOnlyBanner(content)
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            val columnWidth = if (tablet) maxWidth.coerceAtMost(740.dp) else maxWidth
            val width = with(density) { columnWidth.roundToPx() - 2 * gutter }.coerceAtLeast(1)

            LaunchedEffect(width) {
                viewModel.setContentWidth(width)
            }
            LaunchedEffect(content.path, content.vaultPath, content.revision, content.sourceText.hashCode()) {
                var session: DocumentSession? = null
                try {
                    val parsed = withContext(Dispatchers.IO) {
                        val document = viewModel.openEditorDocument(content)
                        session = document
                        EditorAnalyzer(document, content).analyze(
                            next = content.sourceText,
                            width = width,
                            bodySize = bodySize,
                            preview = false,
                        )
                    }
                    analysis = parsed
                } catch (failure: Exception) {
                    if (failure is CancellationException) throw failure
                    analysis = null
                } finally {
                    withContext(NonCancellable + Dispatchers.IO) { session?.close() }
                }
            }

            val styledSource = remember(
                content.sourceText,
                analysis,
                palette,
                bodySize,
                settings.readerSpacing.multiplier,
            ) {
                buildReadOnlySourceSpannable(
                    text = content.sourceText,
                    analysis = analysis?.takeIf { it.text == content.sourceText },
                    palette = palette,
                    bodySize = bodySize,
                    lineSpacing = settings.readerSpacing.multiplier,
                )
            }

            AndroidView(
                factory = { context ->
                    val sourceView = TextView(context).apply {
                        layoutParams = ViewGroup.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.WRAP_CONTENT,
                        )
                        gravity = Gravity.TOP or Gravity.START
                        typeface = Typeface.MONOSPACE
                        setTextIsSelectable(true)
                        isFocusable = false
                        isFocusableInTouchMode = false
                        isVerticalScrollBarEnabled = false
                        setLineSpacing(0f, 1.0f)
                        setBackgroundColor(android.graphics.Color.TRANSPARENT)
                        contentDescription = context.getString(R.string.source_view_body)
                    }
                    ScrollView(context).apply {
                        isFillViewport = true
                        isVerticalScrollBarEnabled = true
                        applyHortusVerticalScrollbar(
                            this,
                            palette.mutedArgb,
                            context.resources.displayMetrics.density,
                        )
                        isFocusable = false
                        isFocusableInTouchMode = false
                        addView(sourceView)
                        setOnScrollChangeListener { _, _, scrollY, _, _ ->
                            val layout = sourceView.layout ?: return@setOnScrollChangeListener
                            val localY = (scrollY - sourceView.totalPaddingTop).coerceAtLeast(0)
                            val line = layout.getLineForVertical(localY)
                            val offset = layout.getLineStart(line)
                            val offsetPx = (scrollY - layout.getLineTop(line)).coerceAtLeast(0)
                            viewModel.updateReadOnlySourceAnchor(content.path, offset, offsetPx)
                        }
                    }
                },
                modifier = Modifier.fillMaxSize().padding(horizontal = (maxWidth - columnWidth) / 2),
                update = { scrollView ->
                    val sourceView = scrollView.getChildAt(0) as TextView
                    val scrollbarKey = palette.mutedArgb to density.density
                    if (viewState.scrollbarKey != scrollbarKey) {
                        applyHortusVerticalScrollbar(scrollView, palette.mutedArgb, density.density)
                        viewState.scrollbarKey = scrollbarKey
                    }
                    sourceView.setTextColor(palette.textArgb)
                    sourceView.highlightColor = palette.accent.copy(alpha = 0.26f).toArgb()
                    if (sourceView.textSize != bodySize) {
                        sourceView.setTextSize(TypedValue.COMPLEX_UNIT_PX, bodySize)
                    }
                    if (sourceView.paddingLeft != gutter) {
                        sourceView.setPadding(gutter, gutter, gutter, gutter / 2)
                    }
                    if (viewState.applied !== styledSource) {
                        val shouldRestore = !viewState.restored
                        val savedOffset = if (shouldRestore) {
                            initialAnchor
                        } else {
                            val layout = sourceView.layout
                            if (layout != null) {
                                val line = layout.getLineForVertical(
                                    (scrollView.scrollY - sourceView.totalPaddingTop).coerceAtLeast(0),
                                )
                                layout.getLineStart(line) to (scrollView.scrollY - layout.getLineTop(line)).coerceAtLeast(0)
                            } else {
                                null
                            }
                        }
                        viewState.applied = styledSource
                        sourceView.setText(styledSource, TextView.BufferType.SPANNABLE)
                        if (savedOffset != null) {
                            viewState.restored = true
                            scrollView.doOnPreDraw {
                                val layout = sourceView.layout ?: return@doOnPreDraw
                                val targetOffset = savedOffset.first.coerceIn(0, sourceView.length())
                                val line = layout.getLineForOffset(targetOffset)
                                val maximum = (sourceView.height - scrollView.height).coerceAtLeast(0)
                                scrollView.scrollTo(
                                    0,
                                    (layout.getLineTop(line) + savedOffset.second).coerceIn(0, maximum),
                                )
                            }
                        }
                    }
                },
            )
        }
    }
}

private fun buildReadOnlySourceSpannable(
    text: String,
    analysis: EditorAnalysis?,
    palette: ReaderPalette,
    bodySize: Float,
    lineSpacing: Float,
): SpannableString {
    val result = SpannableString(text)
    val maxSpacingRefHeightPx = ceil(bodySize * 2.1f).toInt().coerceAtLeast(1)
    if (lineSpacing > 1.0f && text.isNotEmpty()) {
        val flags = if (isValidParagraphBoundary(text, 0, text.length)) {
            Spanned.SPAN_PARAGRAPH
        } else {
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE
        }
        result.setSpan(TextLineSpacingSpan(lineSpacing, maxSpacingRefHeightPx), 0, text.length, flags)
    }
    if (analysis != null) {
        val projection = analysis.projection
        for (line in 0 until projection.lineCount) {
            for (run in projection.lineRuns(line)) {
                if (run.mask != 0 && run.range.length > 0 && run.range.end <= text.length) {
                    result.setSpan(
                        EditorTextSpan(run.mask, palette, sourceMode = true),
                        run.range.start,
                        run.range.end,
                        Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
                    )
                }
            }
        }
    }
    return result
}
