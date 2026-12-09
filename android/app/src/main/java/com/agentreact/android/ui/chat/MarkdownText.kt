package com.agentreact.android.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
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
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private sealed interface MdBlock {
    data class Code(val language: String, val content: String) : MdBlock
    data class TextBlock(val lines: List<String>) : MdBlock
}

@Composable
fun MarkdownText(
    markdown: String,
    modifier: Modifier = Modifier,
    textColor: Color = MaterialTheme.colorScheme.onSurface,
) {
    val blocks = remember(markdown) { parseBlocks(markdown) }
    val clipboard = LocalClipboardManager.current
    val codeBg = MaterialTheme.colorScheme.surfaceContainerHigh
    val inlineCodeBg = MaterialTheme.colorScheme.surfaceContainerHighest

    SelectionContainer(modifier = modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            blocks.forEach { block ->
                when (block) {
                    is MdBlock.Code -> {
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
                                        onClick = { clipboard.setText(AnnotatedString(block.content)) },
                                        modifier = Modifier.size(28.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Rounded.ContentCopy,
                                            contentDescription = "复制代码",
                                            modifier = Modifier.size(15.dp),
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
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

                    is MdBlock.TextBlock -> {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            block.lines.forEach { rawLine ->
                                val line = rawLine.trimEnd()
                                when {
                                    line.isBlank() -> Spacer(modifier = Modifier.height(2.dp))
                                    line.startsWith("### ") -> Text(
                                        text = renderInline(line.removePrefix("### "), inlineCodeBg),
                                        style = MaterialTheme.typography.titleSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = textColor,
                                    )
                                    line.startsWith("## ") -> Text(
                                        text = renderInline(line.removePrefix("## "), inlineCodeBg),
                                        style = MaterialTheme.typography.titleMedium,
                                        fontWeight = FontWeight.Bold,
                                        color = textColor,
                                    )
                                    line.startsWith("# ") -> Text(
                                        text = renderInline(line.removePrefix("# "), inlineCodeBg),
                                        style = MaterialTheme.typography.titleLarge,
                                        fontWeight = FontWeight.Bold,
                                        color = textColor,
                                    )
                                    line.startsWith("- ") || line.startsWith("* ") -> {
                                        Row(modifier = Modifier.fillMaxWidth()) {
                                            Text(
                                                text = "•  ",
                                                style = MaterialTheme.typography.bodyLarge,
                                                color = MaterialTheme.colorScheme.primary,
                                            )
                                            Text(
                                                text = renderInline(line.drop(2), inlineCodeBg),
                                                style = MaterialTheme.typography.bodyLarge.copy(lineHeight = 24.sp),
                                                color = textColor,
                                                modifier = Modifier.weight(1f),
                                            )
                                        }
                                    }
                                    else -> Text(
                                        text = renderInline(line, inlineCodeBg),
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

    for (line in lines) {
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
        } else if (inCode) {
            codeBuf.add(line)
        } else {
            textBuf.add(line)
        }
    }
    if (inCode && codeBuf.isNotEmpty()) {
        result.add(MdBlock.Code(codeLang, codeBuf.joinToString("\n")))
    }
    flushText()
    return result
}

private fun renderInline(text: String, inlineCodeBg: Color): AnnotatedString {
    // Strip markdown citation anchors like [来源](#source-xxx) into compact [来源]
    val cleaned = text.replace(Regex("""\[([^\]]+)]\(#source-[^)]+\)"""), " [$1] ")
    return buildAnnotatedString {
        var i = 0
        val n = cleaned.length
        while (i < n) {
            when {
                cleaned.startsWith("**", i) -> {
                    val end = cleaned.indexOf("**", i + 2)
                    if (end > i + 2) {
                        withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) {
                            append(cleaned.substring(i + 2, end))
                        }
                        i = end + 2
                    } else {
                        append(cleaned[i])
                        i++
                    }
                }
                cleaned[i] == '`' -> {
                    val end = cleaned.indexOf('`', i + 1)
                    if (end > i + 1) {
                        withStyle(
                            SpanStyle(
                                fontFamily = FontFamily.Monospace,
                                background = inlineCodeBg,
                                fontSize = 13.sp,
                            ),
                        ) {
                            append(" ${cleaned.substring(i + 1, end)} ")
                        }
                        i = end + 1
                    } else {
                        append(cleaned[i])
                        i++
                    }
                }
                cleaned[i] == '*' && i + 1 < n && cleaned[i + 1] != ' ' -> {
                    val end = cleaned.indexOf('*', i + 1)
                    if (end > i + 1) {
                        withStyle(SpanStyle(fontStyle = FontStyle.Italic)) {
                            append(cleaned.substring(i + 1, end))
                        }
                        i = end + 1
                    } else {
                        append(cleaned[i])
                        i++
                    }
                }
                else -> {
                    append(cleaned[i])
                    i++
                }
            }
        }
    }
}
