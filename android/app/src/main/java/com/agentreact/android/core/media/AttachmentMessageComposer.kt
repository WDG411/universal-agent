package com.agentreact.android.core.media

/**
 * 纯 JVM 附件元数据描述（不依赖 android.net.Uri，便于纯 JVM 单测）。
 */
data class AttachmentDescriptor(
    val displayName: String,
    val mimeType: String,
    val sizeBytes: Long,
    val isImage: Boolean,
)

/**
 * 纯函数附件消息拼装器（零 Android 依赖）：
 * - 统一 12,000 字符正文预算、15,800 字符整条消息上限截断、文本扩展名白名单与 Markdown 附件块拼装；
 * - 提供统一文件体积格式化工具 [formatFileSize]，供聊天附件与知识库文档列表共享。
 */
object AttachmentMessageComposer {

    const val MAX_TOTAL_TEXT_BUDGET = 12_000
    const val MIN_REMAINING_BUDGET = 256
    const val MAX_MESSAGE_LENGTH = 15_800

    val TEXT_LIKE_EXTENSIONS: Set<String> = setOf(
        "txt", "md", "markdown", "json", "csv", "tsv", "log", "xml", "yaml", "yml",
        "toml", "ini", "conf", "py", "kt", "kts", "java", "js", "jsx", "ts", "tsx",
        "html", "htm", "css", "scss", "sql", "sh", "bash", "c", "cpp", "h", "hpp",
        "go", "rs", "rb", "php", "swift",
    )

    private val TEXT_LIKE_MIME_TYPES: Set<String> = setOf(
        "application/json",
        "application/xml",
        "application/javascript",
    )

    fun formatFileSize(bytes: Long, emptyLabel: String = ""): String {
        if (bytes <= 0L) return emptyLabel
        return when {
            bytes < 1024L -> "$bytes B"
            bytes < 1024L * 1024L -> "${"%.1f".format(bytes / 1024f)} KB"
            else -> "${"%.1f".format(bytes / 1024f / 1024f)} MB"
        }
    }

    fun isTextLikeAttachment(attachment: AttachmentDescriptor): Boolean {
        if (attachment.isImage) return false
        val ext = attachment.displayName.substringAfterLast('.', "").lowercase()
        return attachment.mimeType.startsWith("text/", ignoreCase = true) ||
            attachment.mimeType.lowercase() in TEXT_LIKE_MIME_TYPES ||
            ext in TEXT_LIKE_EXTENSIONS
    }

    fun composeOutgoingMessage(
        userText: String,
        attachments: List<AttachmentDescriptor>,
        readTextPrefix: (attachment: AttachmentDescriptor, maxChars: Int) -> String?,
    ): String {
        if (attachments.isEmpty()) return userText.trim()

        val parts = mutableListOf<String>()
        val trimmed = userText.trim()
        if (trimmed.isNotEmpty()) {
            parts.add(trimmed)
        }

        var remainingBudget = MAX_TOTAL_TEXT_BUDGET
        attachments.forEach { att ->
            val sizeStr = formatFileSize(att.sizeBytes).let { if (it.isNotBlank()) " ($it)" else "" }
            if (isTextLikeAttachment(att) && remainingBudget > MIN_REMAINING_BUDGET) {
                val raw = readTextPrefix(att, remainingBudget).orEmpty()
                val content = if (raw.length > remainingBudget) raw.take(remainingBudget) else raw
                if (content.isNotBlank()) {
                    val truncated = raw.length >= remainingBudget
                    remainingBudget = (remainingBudget - content.length).coerceAtLeast(0)
                    val suffix = if (truncated) "\n…（文件内容已截断）" else ""
                    parts.add("【附件文件：${att.displayName}$sizeStr】\n```\n$content$suffix\n```")
                } else {
                    parts.add("【已附加文件：${att.displayName}$sizeStr】")
                }
            } else if (att.isImage) {
                parts.add("【已附加图片：${att.displayName}$sizeStr】")
            } else {
                parts.add("【已附加文件：${att.displayName}$sizeStr】")
            }
        }

        return parts.joinToString("\n\n").take(MAX_MESSAGE_LENGTH)
    }
}
