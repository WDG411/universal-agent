package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AsyncComplianceViolationEvent
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ChatResumeRequest
import com.agentreact.android.core.network.ChatSseEvent
import com.agentreact.android.core.network.ChatStreamRequest
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.core.network.CreateThreadRequest
import com.agentreact.android.core.network.DeleteThreadRequest
import com.agentreact.android.core.network.InterruptPayload
import com.agentreact.android.core.network.KnowledgeSourceItem
import com.agentreact.android.core.network.PinThreadRequest
import com.agentreact.android.core.network.RenameThreadRequest
import com.agentreact.android.core.network.SseFrame
import com.agentreact.android.core.network.SseStreamClient
import com.agentreact.android.core.network.ThreadMessagesResponse
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import okhttp3.Call
import java.net.URLEncoder

/**
 * 会话与流式对话领域仓储：
 * - 负责会话 CRUD、历史消息加载、服务端图状态拉取、对话 SSE 流式解码（/chat/stream）、HITL 恢复（/chat/resume）与异步合规事件订阅（/chat/events）；
 * - 对话流式接口默认启用 `Last-Event-ID` 断线续传。
 */
class ChatRepository(
    private val transport: AuthorizedHttpTransport,
    private val sseClient: SseStreamClient,
) {
    private val json: Json get() = transport.json
    private val prettyJson = Json {
        prettyPrint = true
        ignoreUnknownKeys = true
    }

    suspend fun listThreads(): List<ChatThreadItem> = transport.getJson("/chat-thread/list")

    suspend fun createThread(title: String? = null): ChatThreadItem =
        transport.postJson("/chat-thread/create", CreateThreadRequest(title))

    suspend fun renameThread(threadId: String, title: String): ChatThreadItem =
        transport.postJson("/chat-thread/rename", RenameThreadRequest(threadId, title))

    suspend fun pinThread(threadId: String, pinned: Boolean): ChatThreadItem =
        transport.postJson("/chat-thread/pin", PinThreadRequest(threadId, pinned))

    suspend fun deleteThread(threadId: String) {
        transport.postNoContent("/chat-thread/delete", DeleteThreadRequest(threadId))
    }

    suspend fun fetchThreadMessages(threadId: String): ThreadMessagesResponse {
        val encoded = URLEncoder.encode(threadId, Charsets.UTF_8.name())
        return transport.getJson("/chat-thread/messages?thread_id=$encoded")
    }

    suspend fun fetchThreadStateJson(threadId: String): String {
        val encoded = URLEncoder.encode(threadId, Charsets.UTF_8.name())
        val element: JsonElement = transport.getJson("/chat-thread/state?thread_id=$encoded")
        return withContext(Dispatchers.Default) {
            prettyJson.encodeToString(JsonElement.serializer(), element)
        }
    }

    fun streamChat(
        request: ChatStreamRequest,
        initialLastEventId: String? = null,
        onCallCreated: ((Call) -> Unit)? = null,
        onRawFrame: ((SseFrame) -> Unit)? = null,
    ): Flow<ChatSseEvent> {
        val payload = json.encodeToString(request)
        return sseClient.streamResumable(
            initialLastEventId = initialLastEventId,
            onCallCreated = onCallCreated,
            buildRequest = {
                transport.buildAuthorizedPostRequest(
                    path = "/chat/stream",
                    jsonPayload = payload,
                    accept = "text/event-stream",
                )
            },
        ).mapNotNull { frame ->
            onRawFrame?.invoke(frame)
            decodeChatSseFrame(frame)
        }.flowOn(Dispatchers.IO)
    }

    fun resumeChat(
        request: ChatResumeRequest,
        initialLastEventId: String? = null,
        onCallCreated: ((Call) -> Unit)? = null,
        onRawFrame: ((SseFrame) -> Unit)? = null,
    ): Flow<ChatSseEvent> {
        val payload = json.encodeToString(request)
        return sseClient.streamResumable(
            initialLastEventId = initialLastEventId,
            onCallCreated = onCallCreated,
            buildRequest = {
                transport.buildAuthorizedPostRequest(
                    path = "/chat/resume",
                    jsonPayload = payload,
                    accept = "text/event-stream",
                )
            },
        ).mapNotNull { frame ->
            onRawFrame?.invoke(frame)
            decodeChatSseFrame(frame)
        }.flowOn(Dispatchers.IO)
    }

    /**
     * 订阅用户级异步会话事件流（GET /api/chat/events），在后台合规审核判定违规时实时发射事件。
     */
    fun subscribeComplianceEvents(): Flow<AsyncComplianceViolationEvent> =
        sseClient.subscribeWithBackoff(
            initialBackoffMs = 2_000L,
            maxBackoffMs = 30_000L,
            buildRequest = {
                transport.buildAuthorizedGetRequest("/chat/events", accept = "text/event-stream")
            },
        ).mapNotNull { frame ->
            if (frame.event != "compliance_violation") return@mapNotNull null
            decodeAsyncComplianceEvent(frame.data)
        }.flowOn(Dispatchers.IO)

    internal fun decodeAsyncComplianceEvent(rawJson: String): AsyncComplianceViolationEvent? {
        val obj = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull() ?: return null
        val threadId = obj.str("thread_id")
        val messageId = obj.str("message_id")
        val notice = obj.str("notice")
        val rules = obj["violated_rules"]?.jsonArray?.mapNotNull { it.jsonPrimitive.contentOrNull }.orEmpty()
        if (threadId.isBlank() && messageId.isBlank()) return null
        return AsyncComplianceViolationEvent(
            threadId = threadId,
            messageId = messageId,
            notice = notice,
            violatedRules = rules,
        )
    }

    internal fun decodeChatSseFrame(frame: SseFrame): ChatSseEvent? {
        if (frame.event.isBlank() || frame.data.isBlank()) return null
        val obj = runCatching { json.parseToJsonElement(frame.data).jsonObject }.getOrNull() ?: return null
        return when (frame.event) {
            "run_start" -> ChatSseEvent.RunStart(
                runId = obj.str("run_id"),
                threadId = obj.str("thread_id"),
            )
            "thread_title" -> ChatSseEvent.ThreadTitle(
                threadId = obj.str("thread_id"),
                title = obj.str("title"),
            )
            "token" -> ChatSseEvent.Token(
                messageId = obj.str("message_id"),
                content = obj.str("content"),
                reasoning = obj["reasoning"]?.jsonPrimitive?.contentOrNull,
            )
            "answer" -> ChatSseEvent.Answer(
                messageId = obj.str("message_id"),
                content = obj.str("content"),
            )
            "message_remove" -> ChatSseEvent.MessageRemove(
                messageId = obj.str("message_id"),
            )
            "progress" -> ChatSseEvent.Progress(
                messageId = obj.str("message_id"),
                progressId = obj.str("progress_id"),
                text = obj.str("text"),
            )
            "tool_call" -> ChatSseEvent.ToolCall(
                toolCallId = obj.str("tool_call_id"),
                name = obj.str("name"),
            )
            "tool_result" -> {
                val sources = obj["sources"]?.jsonArray?.mapNotNull { el ->
                    runCatching { json.decodeFromJsonElement<KnowledgeSourceItem>(el) }.getOrNull()
                }.orEmpty()
                ChatSseEvent.ToolResult(
                    toolCallId = obj.str("tool_call_id"),
                    name = obj.str("name"),
                    output = obj.str("output"),
                    isError = obj["is_error"]?.jsonPrimitive?.booleanOrNull ?: false,
                    sources = sources,
                )
            }
            "compliance_violation" -> {
                val rules = obj["violated_rules"]?.jsonArray?.mapNotNull {
                    it.jsonPrimitive.contentOrNull
                }.orEmpty()
                ChatSseEvent.ComplianceViolation(
                    notice = obj.str("notice"),
                    violatedRules = rules,
                )
            }
            "interrupt" -> ChatSseEvent.Interrupt(
                InterruptPayload(
                    interruptId = obj.str("interrupt_id"),
                    kind = obj.str("kind").ifBlank { "approval" },
                    title = obj.str("title"),
                    description = obj["description"]?.jsonPrimitive?.contentOrNull,
                    payload = obj["payload"] as? JsonObject,
                ),
            )
            "error" -> ChatSseEvent.Error(
                message = obj.str("message").ifBlank { "服务端返回流式错误" },
            )
            "done" -> ChatSseEvent.Done(
                status = obj.str("status"),
                durationMs = obj["duration_ms"]?.jsonPrimitive?.longOrNull,
            )
            else -> null
        }
    }

    private fun JsonObject.str(key: String): String =
        this[key]?.jsonPrimitive?.contentOrNull ?: ""
}
