package com.agentreact.android.ui.chat

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay

private sealed interface MdBlock {
    data class Code(val language: String, val content: String) : MdBlock
    data class Table(
        val headers: List<String>,
        val alignments: List<TextAlign>,
        val rows: List<List<String>>,
    ) : MdBlock
    data class TextBlock(val lines: List<String>) : MdBlock
}

private val ORDERED_LIST_RE = Regex("""^(\d+)\.\s+(.*)$""")
private val MD_LINK_RE = Regex("""\[([^\]]+)]\((https?://[^)]+)\)""")
private val SOURCE_LINK_RE = Regex("""\[([^\]]+)]\(#source-([a-zA-Z0-9_-]+)\)""")
private val TABLE_SEP_RE = Regex("""^\|?(\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?$""")

/**
 * 增量 Markdown 块解析缓存：
 * 流式输出期间文本按尾部单调追加，已闭合的顶层段落/代码块/表格（位于代码围栏外的最后一个空行边界之前）直接复用，
 * 仅增量解析尾部未闭合分段，将流式解析复杂度从 O(N²) 降为 O(1)/token。
 */
private class IncrementalMarkdownBlockCache {
    private var lastNormalized: String = ""
    private var stablePrefixLen: Int = 0
    private var stableBlocks: List<MdBlock> = emptyList()
    private var lastResult: List<MdBlock> = emptyList()

    fun parse(markdown: String): List<MdBlock> {
        val normalized = if (markdown.indexOf('\r') >= 0) markdown.replace("\r\n", "\n") else markdown
        if (normalized == lastNormalized) return lastResult

        val canReuseStable = stablePrefixLen > 0 &&
            normalized.length >= stablePrefixLen &&
            normalized.regionMatches(0, lastNormalized, 0, stablePrefixLen)

        val baseOffset = if (canReuseStable) stablePrefixLen else 0
        val baseBlocks = if (canReuseStable) stableBlocks else emptyList()

        val tailSplitOffset = findLastClosedBoundaryOffset(normalized, baseOffset)
        val combined = if (tailSplitOffset > baseOffset) {
            val newlyClosed = parseBlocks(normalized.substring(baseOffset, tailSplitOffset))
            val nextStableBlocks = if (baseBlocks.isEmpty()) newlyClosed else baseBlocks + newlyClosed
            stablePrefixLen = tailSplitOffset
            stableBlocks = nextStableBlocks
            val tail = normalized.substring(tailSplitOffset)
            if (tail.isEmpty()) nextStableBlocks else nextStableBlocks + parseBlocks(tail)
        } else {
            val tail = normalized.substring(baseOffset)
            if (baseBlocks.isEmpty()) {
                parseBlocks(tail)
            } else if (tail.isEmpty()) {
                baseBlocks
            } else {
                baseBlocks + parseBlocks(tail)
            }
        }

        if (!canReuseStable && tailSplitOffset <= 0) {
            stablePrefixLen = 0
            stableBlocks = emptyList()
        }
        lastNormalized = normalized
        lastResult = combined
        return combined
    }

    /**
     * 查找从 [startOffset] 开始、位于非代码围栏区的最后一个空行结束位置（即下一个独立顶层块的起始偏移）。
     */
    private fun findLastClosedBoundaryOffset(text: String, startOffset: Int): Int {
        var inCode = false
        var lineStart = startOffset
        var lastBoundary = startOffset
        val n = text.length
        while (lineStart < n) {
            val nl = text.indexOf('\n', lineStart)
            val lineEnd = if (nl >= 0) nl else n
            val nextLineStart = if (nl >= 0) nl + 1 else n

            var trimStart = lineStart
            while (trimStart < lineEnd && (text[trimStart] == ' ' || text[trimStart] == '\t')) {
                trimStart++
            }
            val isFence = lineEnd - trimStart >= 3 &&
                text[trimStart] == '`' &&
                text[trimStart + 1] == '`' &&
                text[trimStart + 2] == '`'

            if (isFence) {
                inCode = !inCode
            } else if (!inCode && trimStart == lineEnd && nl >= 0) {
                // 非围栏区的完整空行（带换行符），其之前的所有块已闭合，不受后续追加影响
                lastBoundary = nextLineStart
            }
            lineStart = nextLineStart
        }
        return lastBoundary
    }
}

private class InlineMarkdownCache(
    private val inlineCodeBg: Color,
    private val primaryColor: Color,
    private val citationBg: Color,
    private val citationFg: Color,
    private val sourceNumbers: Map<String, Int>,
    private val maxEntries: Int = 256,
) {
    private val cache = object : LinkedHashMap<String, AnnotatedString>(64, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, AnnotatedString>?): Boolean =
            size > maxEntries
    }

    fun render(text: String): AnnotatedString {
        if (text.isEmpty()) return AnnotatedString("")
        return cache.getOrPut(text) {
            renderInline(text, inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers)
        }
    }
}

@Composable
fun MarkdownText(
    markdown: String,
    modifier: Modifier = Modifier,
    textColor: Color = MaterialTheme.colorScheme.onSurface,
    sourceNumbers: Map<String, Int> = emptyMap(),
) {
    val blockCache = remember { IncrementalMarkdownBlockCache() }
    val blocks = remember(markdown) { blockCache.parse(markdown) }
    val clipboard = LocalClipboardManager.current
    val codeBg = MaterialTheme.colorScheme.surfaceContainerHigh
    val inlineCodeBg = MaterialTheme.colorScheme.surfaceContainerHighest
    val primaryColor = MaterialTheme.colorScheme.primary
    val citationBg = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.72f)
    val citationFg = MaterialTheme.colorScheme.onPrimaryContainer
    val inlineCache = remember(inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers) {
        InlineMarkdownCache(
            inlineCodeBg = inlineCodeBg,
            primaryColor = primaryColor,
            citationBg = citationBg,
            citationFg = citationFg,
            sourceNumbers = sourceNumbers,
        )
    }

    SelectionContainer(modifier = modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            blocks.forEach { block ->
                when (block) {
                    is MdBlock.Code -> {
                        var copied by remember(block.content) { mutableStateOf(false) }
                        LaunchedEffect(copied) {
                            if (copied) {
                                delay(1500)
                                copied = false
                            }
                        }
                        Surface(
                            shape = RoundedCornerShape(14.dp),
                            color = codeBg,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.6f))
                                        .padding(horizontal = 12.dp, vertical = 4.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = block.language.ifBlank { "code" },
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    IconButton(
                                        onClick = {
                                            clipboard.setText(AnnotatedString(block.content))
                                            copied = true
                                        },
                                        modifier = Modifier.size(28.dp),
                                    ) {
                                        Icon(
                                            imageVector = if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                                            contentDescription = if (copied) "已复制" else "复制代码",
                                            modifier = Modifier.size(15.dp),
                                            tint = if (copied) primaryColor else MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                }
                                Text(
                                    text = block.content,
                                    style = MaterialTheme.typography.bodySmall.copy(
                                        fontFamily = FontFamily.Monospace,
                                        lineHeight = 19.sp,
                                    ),
                                    color = textColor,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .horizontalScroll(rememberScrollState())
                                        .padding(12.dp),
                                )
                            }
                        }
                    }

                    is MdBlock.Table -> {
                        MarkdownTableBlock(
                            table = block,
                            textColor = textColor,
                            inlineCache = inlineCache,
                        )
                    }

                    is MdBlock.TextBlock -> {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            block.lines.forEach { rawLine ->
                                val line = rawLine.trimEnd()
                                val orderedMatch = ORDERED_LIST_RE.matchEntire(line)
                                when {
                                    line.isBlank() -> Spacer(modifier = Modifier.height(2.dp))
                                    line == "---" || line == "***" -> HorizontalDivider(
                                        modifier = Modifier.padding(vertical = 4.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                    )
                                    line.startsWith("### ") -> Text(
                                        text = inlineCache.render(line.removePrefix("### ")),
                                        style = MaterialTheme.typography.titleSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = textColor,
                                    )
                                    line.startsWith("## ") -> Text(
                                        text = inlineCache.render(line.removePrefix("## ")),
                                        style = MaterialTheme.typography.titleMedium,
                                        fontWeight = FontWeight.Bold,
                                        color = textColor,
                                    )
                                    line.startsWith("# ") -> Text(
                                        text = inlineCache.render(line.removePrefix("# ")),
                                        style = MaterialTheme.typography.titleLarge,
                                        fontWeight = FontWeight.Bold,
                                        color = textColor,
                                    )
                                    line.startsWith("> ") -> {
                                        Row(
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .height(IntrinsicSize.Min)
                                                .padding(vertical = 2.dp),
                                        ) {
                                            Box(
                                                modifier = Modifier
                                                    .width(3.dp)
                                                    .fillMaxHeight()
                                                    .background(primaryColor.copy(alpha = 0.55f), RoundedCornerShape(2.dp)),
                                            )
                                            Spacer(modifier = Modifier.width(10.dp))
                                            Text(
                                                text = inlineCache.render(line.removePrefix("> ")),
                                                style = MaterialTheme.typography.bodyMedium.copy(lineHeight = 22.sp),
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                modifier = Modifier.weight(1f),
                                            )
                                        }
                                    }
                                    orderedMatch != null -> {
                                        Row(modifier = Modifier.fillMaxWidth()) {
                                            Text(
                                                text = "${orderedMatch.groupValues[1]}. ",
                                                style = MaterialTheme.typography.bodyLarge,
                                                fontWeight = FontWeight.Medium,
                                                color = primaryColor,
                                            )
                                            Text(
                                                text = inlineCache.render(orderedMatch.groupValues[2]),
                                                style = MaterialTheme.typography.bodyLarge.copy(lineHeight = 24.sp),
                                                color = textColor,
                                                modifier = Modifier.weight(1f),
                                            )
                                        }
                                    }
                                    line.startsWith("- ") || line.startsWith("* ") -> {
                                        Row(modifier = Modifier.fillMaxWidth()) {
                                            Text(
                                                text = "•  ",
                                                style = MaterialTheme.typography.bodyLarge,
                                                color = primaryColor,
                                            )
                                            Text(
                                                text = inlineCache.render(line.drop(2)),
                                                style = MaterialTheme.typography.bodyLarge.copy(lineHeight = 24.sp),
                                                color = textColor,
                                                modifier = Modifier.weight(1f),
                                            )
                                        }
                                    }
                                    else -> Text(
                                        text = inlineCache.render(line),
                                        style = MaterialTheme.typography.bodyLarge.copy(lineHeight = 24.sp),
                                        color = textColor,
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

@Composable
private fun MarkdownTableBlock(
    table: MdBlock.Table,
    textColor: Color,
    inlineCache: InlineMarkdownCache,
) {
    val colCount = table.headers.size.coerceAtLeast(1)
    val colWidth = when {
        colCount <= 2 -> 160.dp
        colCount == 3 -> 132.dp
        else -> 120.dp
    }
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surface,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
        ) {
            Column {
                Row(
                    modifier = Modifier
                        .background(MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.72f))
                        .padding(vertical = 8.dp, horizontal = 6.dp),
                ) {
                    table.headers.forEachIndexed { idx, header ->
                        Text(
                            text = inlineCache.render(header),
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = textColor,
                            textAlign = table.alignments.getOrElse(idx) { TextAlign.Start },
                            modifier = Modifier
                                .width(colWidth)
                                .padding(horizontal = 8.dp),
                        )
                    }
                }
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                table.rows.forEachIndexed { rowIdx, cells ->
                    Row(
                        modifier = Modifier
                            .background(
                                if (rowIdx % 2 == 1) {
                                    MaterialTheme.colorScheme.surfaceContainerLowest
                                } else {
                                    MaterialTheme.colorScheme.surface
                                },
                            )
                            .padding(vertical = 8.dp, horizontal = 6.dp),
                    ) {
                        for (colIdx in 0 until colCount) {
                            val cellText = cells.getOrElse(colIdx) { "" }
                            Text(
                                text = inlineCache.render(cellText),
                                style = MaterialTheme.typography.bodySmall.copy(lineHeight = 20.sp),
                                color = textColor,
                                textAlign = table.alignments.getOrElse(colIdx) { TextAlign.Start },
                                modifier = Modifier
                                    .width(colWidth)
                                    .padding(horizontal = 8.dp),
                            )
                        }
                    }
                    if (rowIdx < table.rows.lastIndex) {
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.28f))
                    }
                }
            }
        }
    }
}

private fun splitTableRow(line: String): List<String> {
    var s = line.trim()
    if (s.startsWith("|")) s = s.drop(1)
    if (s.endsWith("|")) s = s.dropLast(1)
    return s.split("|").map { it.trim() }
}

private fun parseTableAlignments(sepLine: String, colCount: Int): List<TextAlign> {
    val cells = splitTableRow(sepLine)
    return List(colCount) { idx ->
        val token = cells.getOrElse(idx) { "---" }.trim()
        when {
            token.startsWith(":") && token.endsWith(":") -> TextAlign.Center
            token.endsWith(":") -> TextAlign.End
            else -> TextAlign.Start
        }
    }
}

private fun parseBlocks(markdown: String): List<MdBlock> {
    val lines = markdown.replace("\r\n", "\n").split("\n")
    val result = mutableListOf<MdBlock>()
    val textBuf = mutableListOf<String>()
    var inCode = false
    var codeLang = ""
    val codeBuf = mutableListOf<String>()

    fun flushText() {
        if (textBuf.isNotEmpty()) {
            result.add(MdBlock.TextBlock(textBuf.toList()))
            textBuf.clear()
        }
    }

    var i = 0
    while (i < lines.size) {
        val line = lines[i]
        val trimmed = line.trimStart()
        if (trimmed.startsWith("```")) {
            if (!inCode) {
                flushText()
                inCode = true
                codeLang = trimmed.removePrefix("```").trim()
                codeBuf.clear()
            } else {
                result.add(MdBlock.Code(codeLang, codeBuf.joinToString("\n")))
                codeBuf.clear()
                inCode = false
                codeLang = ""
            }
            i++
        } else if (inCode) {
            codeBuf.add(line)
            i++
        } else if (
            i + 1 < lines.size &&
            line.contains("|") &&
            TABLE_SEP_RE.matches(lines[i + 1].trim())
        ) {
            val headers = splitTableRow(line)
            val alignments = parseTableAlignments(lines[i + 1], headers.size)
            val bodyRows = mutableListOf<List<String>>()
            var j = i + 2
            while (j < lines.size && lines[j].trim().isNotEmpty() && lines[j].contains("|")) {
                bodyRows.add(splitTableRow(lines[j]))
                j++
            }
            flushText()
            result.add(MdBlock.Table(headers = headers, alignments = alignments, rows = bodyRows))
            i = j
        } else {
            textBuf.add(line)
            i++
        }
    }
    if (inCode && codeBuf.isNotEmpty()) {
        result.add(MdBlock.Code(codeLang, codeBuf.joinToString("\n")))
    }
    flushText()
    return result
}

private fun renderInline(
    text: String,
    inlineCodeBg: Color,
    primaryColor: Color,
    citationBg: Color,
    citationFg: Color,
    sourceNumbers: Map<String, Int>,
): AnnotatedString {
    return buildAnnotatedString {
        var i = 0
        val n = text.length
        while (i < n) {
            val sourceMatch = if (text[i] == '[') SOURCE_LINK_RE.matchAt(text, i) else null
            val linkMatch = if (sourceMatch == null && text[i] == '[') MD_LINK_RE.matchAt(text, i) else null
            when {
                sourceMatch != null -> {
                    val label = sourceMatch.groupValues[1]
                    val parentId = sourceMatch.groupValues[2]
                    val badgeNum = sourceNumbers[parentId]
                    val displayText = if (badgeNum != null) " [$badgeNum] " else " [$label] "
                    withStyle(
                        SpanStyle(
                            color = citationFg,
                            background = citationBg,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 12.sp,
                        ),
                    ) {
                        append(displayText)
                    }
                    i = sourceMatch.range.last + 1
                }
                linkMatch != null -> {
                    withStyle(
                        SpanStyle(
                            color = primaryColor,
                            textDecoration = TextDecoration.Underline,
                        ),
                    ) {
                        append(linkMatch.groupValues[1])
                    }
                    i = linkMatch.range.last + 1
                }
                text.startsWith("**", i) -> {
                    val end = text.indexOf("**", i + 2)
                    if (end > i + 2) {
                        withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) {
                            append(text.substring(i + 2, end))
                        }
                        i = end + 2
                    } else {
                        append(text[i])
                        i++
                    }
                }
                text[i] == '`' -> {
                    val end = text.indexOf('`', i + 1)
                    if (end > i + 1) {
                        withStyle(
                            SpanStyle(
                                fontFamily = FontFamily.Monospace,
                                background = inlineCodeBg,
                                fontSize = 13.sp,
                            ),
                        ) {
                            append(" ${text.substring(i + 1, end)} ")
                        }
                        i = end + 1
                    } else {
                        append(text[i])
                        i++
                    }
                }
                text[i] == '*' && i + 1 < n && text[i + 1] != ' ' -> {
                    val end = text.indexOf('*', i + 1)
                    if (end > i + 1) {
                        withStyle(SpanStyle(fontStyle = FontStyle.Italic)) {
                            append(text.substring(i + 1, end))
                        }
                        i = end + 1
                    } else {
                        append(text[i])
                        i++
                    }
                }
                else -> {
                    append(text[i])
                    i++
                }
            }
        }
    }
}
