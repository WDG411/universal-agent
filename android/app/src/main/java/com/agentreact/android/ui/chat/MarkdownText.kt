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

@Composable
fun MarkdownText(
    markdown: String,
    modifier: Modifier = Modifier,
    textColor: Color = MaterialTheme.colorScheme.onSurface,
    sourceNumbers: Map<String, Int> = emptyMap(),
) {
    val blocks = remember(markdown) { parseBlocks(markdown) }
    val clipboard = LocalClipboardManager.current
    val codeBg = MaterialTheme.colorScheme.surfaceContainerHigh
    val inlineCodeBg = MaterialTheme.colorScheme.surfaceContainerHighest
    val primaryColor = MaterialTheme.colorScheme.primary
    val citationBg = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.72f)
    val citationFg = MaterialTheme.colorScheme.onPrimaryContainer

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
                            inlineCodeBg = inlineCodeBg,
                            primaryColor = primaryColor,
                            citationBg = citationBg,
                            citationFg = citationFg,
                            sourceNumbers = sourceNumbers,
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
                                        text = renderInline(line.removePrefix("### "), inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
                                        style = MaterialTheme.typography.titleSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = textColor,
                                    )
                                    line.startsWith("## ") -> Text(
                                        text = renderInline(line.removePrefix("## "), inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
                                        style = MaterialTheme.typography.titleMedium,
                                        fontWeight = FontWeight.Bold,
                                        color = textColor,
                                    )
                                    line.startsWith("# ") -> Text(
                                        text = renderInline(line.removePrefix("# "), inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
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
                                                text = renderInline(line.removePrefix("> "), inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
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
                                                text = renderInline(orderedMatch.groupValues[2], inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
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
                                                text = renderInline(line.drop(2), inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
                                                style = MaterialTheme.typography.bodyLarge.copy(lineHeight = 24.sp),
                                                color = textColor,
                                                modifier = Modifier.weight(1f),
                                            )
                                        }
                                    }
                                    else -> Text(
                                        text = renderInline(line, inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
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
    inlineCodeBg: Color,
    primaryColor: Color,
    citationBg: Color,
    citationFg: Color,
    sourceNumbers: Map<String, Int>,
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
                            text = renderInline(header, inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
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
                                text = renderInline(cellText, inlineCodeBg, primaryColor, citationBg, citationFg, sourceNumbers),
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
