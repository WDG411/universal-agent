package com.agentreact.android.ui.chat

import com.agentreact.android.core.network.ThreadMessageItem

/**
 * 将会话消息按展示视角分类，避免代打电话历史记录中把「对方说的话」误按用户气泡渲染在右侧。
 *
 * 规则（纯 JVM，零 Android 依赖）：
 * - 遇到 `📞 【发起 AI 代打电话】` 进入代打通话段；遇到 `📋 【代打电话归档】` 退出代打通话段。
 * - 代打通话段内：`role == "user"` 实际为电话对端 ASR 转写 -> 左侧「对方」气泡；
 *   `role == "assistant"` 实际为 AI 第一人称分身发言 -> 右侧「我（分身）」气泡。
 * - 通话段外（包含普通聊天及归档后追问）保持标准用户 / 助手渲染。
 */
enum class ChatMessageRenderKind {
    NORMAL_USER,
    NORMAL_ASSISTANT,
    PSTN_KICKOFF_CARD,
    PSTN_ARCHIVE_CARD,
    PSTN_REMOTE_SPEECH,
    PSTN_SELF_CLONE,
}

data class ClassifiedChatMessage(
    val message: ThreadMessageItem,
    val kind: ChatMessageRenderKind,
    val remoteLabel: String = PstnTranscriptClassifier.DEFAULT_REMOTE_LABEL,
)

object PstnTranscriptClassifier {
    const val KICKOFF_PREFIX = "📞 【发起 AI 代打电话】"
    const val ARCHIVE_PREFIX = "📋 【代打电话归档】"
    const val PSTN_TITLE_PREFIX = "📞 代打电话"
    const val DEFAULT_REMOTE_LABEL = "对方"

    fun classify(
        threadTitle: String?,
        messages: List<ThreadMessageItem>,
    ): List<ClassifiedChatMessage> {
        if (messages.isEmpty()) return emptyList()

        val hasExplicitKickoff = messages.any { it.content.trimStart().startsWith(KICKOFF_PREFIX) }
        val isDedicatedPstnThread = threadTitle?.trim()?.startsWith(PSTN_TITLE_PREFIX) == true
        var inPstnCall = !hasExplicitKickoff && isDedicatedPstnThread
        var activeRemoteLabel = extractContactFromTitle(threadTitle)

        return messages.map { msg ->
            val trimmed = msg.content.trimStart()
            when {
                trimmed.startsWith(KICKOFF_PREFIX) -> {
                    inPstnCall = true
                    extractContactFromKickoff(trimmed)?.let { activeRemoteLabel = it }
                    ClassifiedChatMessage(
                        message = msg,
                        kind = ChatMessageRenderKind.PSTN_KICKOFF_CARD,
                        remoteLabel = activeRemoteLabel,
                    )
                }

                trimmed.startsWith(ARCHIVE_PREFIX) -> {
                    val label = activeRemoteLabel
                    inPstnCall = false
                    ClassifiedChatMessage(
                        message = msg,
                        kind = ChatMessageRenderKind.PSTN_ARCHIVE_CARD,
                        remoteLabel = label,
                    )
                }

                inPstnCall -> {
                    val kind = if (msg.role == "user") {
                        ChatMessageRenderKind.PSTN_REMOTE_SPEECH
                    } else {
                        ChatMessageRenderKind.PSTN_SELF_CLONE
                    }
                    ClassifiedChatMessage(
                        message = msg,
                        kind = kind,
                        remoteLabel = activeRemoteLabel,
                    )
                }

                else -> {
                    val kind = if (msg.role == "user") {
                        ChatMessageRenderKind.NORMAL_USER
                    } else {
                        ChatMessageRenderKind.NORMAL_ASSISTANT
                    }
                    ClassifiedChatMessage(
                        message = msg,
                        kind = kind,
                    )
                }
            }
        }
    }

    internal fun extractContactFromTitle(title: String?): String {
        val raw = title?.trim().orEmpty()
        if (!raw.startsWith(PSTN_TITLE_PREFIX)) return DEFAULT_REMOTE_LABEL
        val afterDot = raw.substringAfter('·', "").trim()
        return afterDot.ifBlank { DEFAULT_REMOTE_LABEL }
    }

    internal fun extractContactFromKickoff(content: String): String? {
        for (line in content.lineSequence()) {
            val trimmed = line.trim()
            if (trimmed.startsWith("- 联系人：")) {
                val raw = trimmed.removePrefix("- 联系人：").trim()
                val nameOnly = raw.substringBefore('（').substringBefore('(').trim()
                if (nameOnly.isNotBlank()) return nameOnly
            }
            if (trimmed.startsWith("- 号码：")) {
                val phone = trimmed.removePrefix("- 号码：").trim()
                if (phone.isNotBlank()) return phone
            }
        }
        return null
    }
}
