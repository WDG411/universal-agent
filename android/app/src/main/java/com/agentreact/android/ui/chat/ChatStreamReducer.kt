package com.agentreact.android.ui.chat

import com.agentreact.android.core.network.AsyncComplianceViolationEvent
import com.agentreact.android.core.network.ChatSseEvent
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.core.network.ComplianceViolationItem
import com.agentreact.android.core.network.InterruptPayload
import com.agentreact.android.core.network.ProgressItem
import com.agentreact.android.core.network.ThreadMessageItem
import com.agentreact.android.core.network.ToolCallItem

data class ChatUiState(
    val threads: List<ChatThreadItem> = emptyList(),
    val activeThreadId: String? = null,
    val messages: List<ThreadMessageItem> = emptyList(),
    val isLoadingMessages: Boolean = false,
    val isStreaming: Boolean = false,
    val streamError: String? = null,
    val pendingInterrupt: InterruptPayload? = null,
    val diagnosticTurnsByThread: Map<String, List<DiagnosticTurn>> = emptyMap(),
    val liveStateJsonByThread: Map<String, String> = emptyMap(),
    val isLoadingThreadState: Boolean = false,
) {
    val activeThread: ChatThreadItem?
        get() = threads.find { it.threadId == activeThreadId }

    val activeDiagnosticTurns: List<DiagnosticTurn>
        get() = activeThreadId?.let { diagnosticTurnsByThread[it] }.orEmpty()

    val activeThreadStateJson: String?
        get() = activeThreadId?.let { liveStateJsonByThread[it] }
}

/**
 * 零副作用纯函数聊天流归约器（零 Android / Compose 依赖，纯 JVM 可测）：
 * - 收口全部 12 种 [ChatSseEvent] 的状态演进，包括乱序 `tool_result` 兜底补全；
 * - 收口异步合规审核事件（[AsyncComplianceViolationEvent]）的原地违规卡片替换逻辑。
 */
object ChatStreamReducer {

    fun reduce(
        state: ChatUiState,
        assistantId: String,
        event: ChatSseEvent,
    ): ChatUiState = when (event) {
        is ChatSseEvent.RunStart -> state

        is ChatSseEvent.ThreadTitle -> state.copy(
            threads = state.threads.map { thread ->
                if (thread.threadId == event.threadId) {
                    thread.copy(title = event.title)
                } else {
                    thread
                }
            },
        )

        is ChatSseEvent.Token -> state.copy(
            messages = state.messages.map { msg ->
                if (msg.id == assistantId) {
                    msg.copy(
                        content = msg.content + event.content,
                        reasoning = if (!event.reasoning.isNullOrEmpty()) {
                            (msg.reasoning ?: "") + event.reasoning
                        } else {
                            msg.reasoning
                        },
                    )
                } else {
                    msg
                }
            },
        )

        is ChatSseEvent.Answer -> {
            if (event.content.isBlank()) {
                state
            } else {
                state.copy(
                    messages = state.messages.map { msg ->
                        if (msg.id == assistantId) msg.copy(content = event.content) else msg
                    },
                )
            }
        }

        is ChatSseEvent.MessageRemove -> state.copy(
            messages = state.messages.filterNot { it.id == event.messageId },
        )

        is ChatSseEvent.Progress -> state.copy(
            messages = state.messages.map { msg ->
                if (msg.id == assistantId) {
                    msg.copy(progress = msg.progress + ProgressItem(event.progressId, event.text))
                } else {
                    msg
                }
            },
        )

        is ChatSseEvent.ToolCall -> state.copy(
            messages = state.messages.map { msg ->
                if (msg.id == assistantId) {
                    val exists = msg.toolCalls.any { it.toolCallId == event.toolCallId && event.toolCallId.isNotBlank() }
                    val updated = if (exists) {
                        msg.toolCalls.map { tc ->
                            if (tc.toolCallId == event.toolCallId && tc.name.isBlank()) {
                                tc.copy(name = event.name)
                            } else {
                                tc
                            }
                        }
                    } else {
                        msg.toolCalls + ToolCallItem(toolCallId = event.toolCallId, name = event.name)
                    }
                    msg.copy(toolCalls = updated)
                } else {
                    msg
                }
            },
        )

        is ChatSseEvent.ToolResult -> state.copy(
            messages = state.messages.map { msg ->
                if (msg.id == assistantId) {
                    val matched = msg.toolCalls.any { it.toolCallId == event.toolCallId }
                    val updated = if (matched) {
                        msg.toolCalls.map { tc ->
                            if (tc.toolCallId == event.toolCallId) {
                                tc.copy(
                                    name = tc.name.ifBlank { event.name },
                                    output = event.output,
                                    isError = event.isError,
                                    sources = if (event.sources.isNotEmpty()) event.sources else tc.sources,
                                )
                            } else {
                                tc
                            }
                        }
                    } else {
                        // 容错：若 tool_result 先于 tool_call 到达（乱序事件），直接补齐记录不丢结果
                        msg.toolCalls + ToolCallItem(
                            toolCallId = event.toolCallId,
                            name = event.name,
                            output = event.output,
                            isError = event.isError,
                            sources = event.sources,
                        )
                    }
                    msg.copy(toolCalls = updated)
                } else {
                    msg
                }
            },
        )

        is ChatSseEvent.ComplianceViolation -> state.copy(
            messages = state.messages.map { msg ->
                if (msg.id == assistantId) {
                    msg.copy(
                        complianceViolation = ComplianceViolationItem(
                            violatedRules = event.violatedRules,
                            notice = event.notice,
                        ),
                    )
                } else {
                    msg
                }
            },
        )

        is ChatSseEvent.Interrupt -> state.copy(
            pendingInterrupt = event.interrupt,
        )

        is ChatSseEvent.Error -> state.copy(
            streamError = event.message,
        )

        is ChatSseEvent.Done -> {
            if (event.durationMs == null) {
                state
            } else {
                state.copy(
                    messages = state.messages.map { msg ->
                        if (msg.id == assistantId) msg.copy(durationMs = event.durationMs) else msg
                    },
                )
            }
        }
    }

    fun applyAsyncComplianceViolation(
        state: ChatUiState,
        event: AsyncComplianceViolationEvent,
    ): ChatUiState {
        if (event.threadId.isNotBlank() && state.activeThreadId != event.threadId) {
            return state
        }
        val violation = ComplianceViolationItem(
            violatedRules = event.violatedRules,
            notice = event.notice,
        )
        val matchedById = event.messageId.isNotBlank() && state.messages.any { it.id == event.messageId }
        val updatedMessages = if (matchedById) {
            state.messages.map { msg ->
                if (msg.id == event.messageId) msg.copy(complianceViolation = violation) else msg
            }
        } else {
            val targetIdx = state.messages.indexOfLast {
                it.role != "user" && it.complianceViolation == null
            }
            if (targetIdx >= 0) {
                state.messages.mapIndexed { idx, msg ->
                    if (idx == targetIdx) msg.copy(complianceViolation = violation) else msg
                }
            } else {
                state.messages
            }
        }
        return state.copy(messages = updatedMessages)
    }
}
