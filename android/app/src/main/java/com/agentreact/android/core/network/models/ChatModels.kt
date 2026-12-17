@file:OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)

package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonNames
import kotlinx.serialization.json.JsonObject

@Serializable
data class ChatThreadItem(
    @SerialName("thread_id")
    @JsonNames("id", "thread_id")
    val threadId: String = "",
    val title: String = "新对话",
    @SerialName("is_pinned")
    @JsonNames("pinned", "is_pinned")
    val isPinned: Boolean = false,
    @SerialName("updated_at") val updatedAt: String = "",
)

@Serializable
data class CreateThreadRequest(
    val title: String? = null,
)

@Serializable
data class RenameThreadRequest(
    @SerialName("thread_id") val threadId: String,
    val title: String,
)

@Serializable
data class PatchConversationRequest(
    val title: String? = null,
    val pinned: Boolean? = null,
)

@Serializable
data class PinThreadRequest(
    @SerialName("thread_id") val threadId: String,
    val pinned: Boolean,
)

@Serializable
data class DeleteThreadRequest(
    @SerialName("thread_id") val threadId: String,
)

@Serializable
data class KnowledgeSourceItem(
    @SerialName("parent_id") val parentId: String = "",
    @SerialName("kb_id") val kbId: String = "",
    @SerialName("doc_id") val docId: String = "",
    @SerialName("file_name") val fileName: String = "",
    @SerialName("section_path") val sectionPath: List<String> = emptyList(),
    val content: String = "",
)

@Serializable
data class ToolCallItem(
    @SerialName("tool_call_id") val toolCallId: String = "",
    val name: String = "",
    val output: String? = null,
    @SerialName("is_error") val isError: Boolean = false,
    val sources: List<KnowledgeSourceItem> = emptyList(),
)

@Serializable
data class ProgressItem(
    @SerialName("progress_id") val progressId: String = "",
    val text: String = "",
)

@Serializable
data class ComplianceViolationItem(
    @SerialName("violated_rules") val violatedRules: List<String> = emptyList(),
    val notice: String = "",
)

data class AsyncComplianceViolationEvent(
    val threadId: String,
    val messageId: String,
    val notice: String,
    val violatedRules: List<String>,
)

@Serializable
data class ThreadMessageItem(
    val id: String = "",
    val role: String = "assistant",
    val content: String = "",
    val reasoning: String? = null,
    @SerialName("tool_calls") val toolCalls: List<ToolCallItem> = emptyList(),
    val progress: List<ProgressItem> = emptyList(),
    @SerialName("compliance_violation") val complianceViolation: ComplianceViolationItem? = null,
    @SerialName("duration_ms") val durationMs: Long? = null,
)

@Serializable
data class InterruptPayload(
    @SerialName("interrupt_id")
    @JsonNames("approval_id", "interrupt_id")
    val interruptId: String = "",
    val kind: String = "approval",
    val title: String = "",
    val description: String? = null,
    val payload: JsonObject? = null,
)

@Serializable
data class ThreadMessagesResponse(
    @SerialName("thread_id")
    @JsonNames("conversation_id", "thread_id")
    val threadId: String = "",
    val messages: List<ThreadMessageItem> = emptyList(),
    @SerialName("pending_interrupt") val pendingInterrupt: InterruptPayload? = null,
)

@Serializable
data class ChatStreamRequest(
    @SerialName("thread_id") val threadId: String,
    val message: String,
    @SerialName("kb_ids") val kbIds: List<String> = emptyList(),
    val models: Map<String, String> = emptyMap(),
    @SerialName("voice_mode") val voiceMode: Boolean = false,
)

@Serializable
data class ConversationStreamBody(
    val content: String,
    @SerialName("model_id") val modelId: String? = null,
    @SerialName("kb_ids") val kbIds: List<String> = emptyList(),
    val models: Map<String, String>? = null,
)

@Serializable
data class ApprovalDecisionBody(
    val decision: String,
    val reason: String? = null,
)

@Serializable
data class ResumeDecisionPayload(
    val action: String,
    val data: Map<String, String> = emptyMap(),
    val reason: String? = null,
)

@Serializable
data class ChatResumeRequest(
    @SerialName("thread_id") val threadId: String,
    @SerialName("interrupt_id") val interruptId: String,
    val decision: ResumeDecisionPayload,
)

sealed interface ChatSseEvent {
    data class RunStart(val runId: String, val threadId: String) : ChatSseEvent
    data class ThreadTitle(val threadId: String, val title: String) : ChatSseEvent
    data class Token(val messageId: String, val content: String, val reasoning: String?) : ChatSseEvent
    data class Answer(val messageId: String, val content: String) : ChatSseEvent
    data class MessageRemove(val messageId: String) : ChatSseEvent
    data class Progress(val messageId: String, val progressId: String, val text: String) : ChatSseEvent
    data class ToolCall(val toolCallId: String, val name: String) : ChatSseEvent
    data class ToolResult(
        val toolCallId: String,
        val name: String,
        val output: String,
        val isError: Boolean,
        val sources: List<KnowledgeSourceItem> = emptyList(),
    ) : ChatSseEvent
    data class ComplianceViolation(val notice: String, val violatedRules: List<String>) : ChatSseEvent
    data class Interrupt(val interrupt: InterruptPayload) : ChatSseEvent
    data class Error(val message: String) : ChatSseEvent
    data class Done(val status: String, val durationMs: Long?) : ChatSseEvent
}
