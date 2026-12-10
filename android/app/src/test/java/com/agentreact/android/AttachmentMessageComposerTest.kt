package com.agentreact.android.core.media

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AttachmentMessageComposerTest {

    @Test
    fun `empty attachments returns trimmed text`() {
        val result = AttachmentMessageComposer.composeOutgoingMessage(
            userText = "  你好，帮我看一下  ",
            attachments = emptyList(),
            readTextPrefix = { _, _ -> null },
        )
        assertEquals("你好，帮我看一下", result)
    }

    @Test
    fun `mixed image text and binary attachments format cleanly`() {
        val img = AttachmentDescriptor("photo.jpg", "image/jpeg", 2048L, isImage = true)
        val txt = AttachmentDescriptor("notes.md", "text/markdown", 120L, isImage = false)
        val bin = AttachmentDescriptor("archive.zip", "application/zip", 3 * 1024 * 1024L, isImage = false)

        val result = AttachmentMessageComposer.composeOutgoingMessage(
            userText = "请分析这些附件",
            attachments = listOf(img, txt, bin),
            readTextPrefix = { att, _ ->
                if (att.displayName == "notes.md") "# 标题\n正文内容" else null
            },
        )

        assertTrue(result.startsWith("请分析这些附件"))
        assertTrue(result.contains("【已附加图片：photo.jpg (2.0 KB)】"))
        assertTrue(result.contains("【附件文件：notes.md (120 B)】\n```\n# 标题\n正文内容\n```"))
        assertTrue(result.contains("【已附加文件：archive.zip (3.0 MB)】"))
    }

    @Test
    fun `text attachment exceeding 12KB budget is truncated with marker`() {
        val bigText = AttachmentDescriptor("dump.log", "text/plain", 50_000L, isImage = false)
        val secondText = AttachmentDescriptor("extra.txt", "text/plain", 500L, isImage = false)
        val oversized = "A".repeat(15_000)

        val result = AttachmentMessageComposer.composeOutgoingMessage(
            userText = "分析日志",
            attachments = listOf(bigText, secondText),
            readTextPrefix = { att, maxChars ->
                if (att.displayName == "dump.log") oversized.take(maxChars) else "second file"
            },
        )

        assertTrue(result.contains("…（文件内容已截断）"))
        // 预算耗尽后第二个文本附件退化为文件名占位，不再内联正文
        assertTrue(result.contains("【已附加文件：extra.txt (500 B)】"))
        assertFalse(result.contains("second file"))
        assertTrue(result.length <= AttachmentMessageComposer.MAX_MESSAGE_LENGTH)
    }

    @Test
    fun `overall outgoing message obeys 15800 hard cap`() {
        val att = AttachmentDescriptor("code.kt", "text/plain", 20_000L, isImage = false)
        val longPrompt = "P".repeat(10_000)

        val result = AttachmentMessageComposer.composeOutgoingMessage(
            userText = longPrompt,
            attachments = listOf(att),
            readTextPrefix = { _, maxChars -> "C".repeat(maxChars) },
        )

        assertEquals(AttachmentMessageComposer.MAX_MESSAGE_LENGTH, result.length)
    }

    @Test
    fun `formatFileSize handles zero bytes kb and mb`() {
        assertEquals("", AttachmentMessageComposer.formatFileSize(0L))
        assertEquals("-", AttachmentMessageComposer.formatFileSize(0L, emptyLabel = "-"))
        assertEquals("512 B", AttachmentMessageComposer.formatFileSize(512L))
        assertEquals("1.5 KB", AttachmentMessageComposer.formatFileSize(1536L))
        assertEquals("2.0 MB", AttachmentMessageComposer.formatFileSize(2L * 1024L * 1024L))
    }
}
