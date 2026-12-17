package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AsyncComplianceViolationEvent
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ChatResumeRequest
import com.agentreact.android.core.network.ChatSseEvent
import com.agentreact.android.core.network.ChatStreamRequest
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.core.network.ConversationStreamBody
import com.agentreact.android.core.network.CreateThreadRequest
import com.agentreact.android.core.network.InterruptPayload
import com.agentreact.android.core.network.KnowledgeSourceItem
import com.agentreact.android.core.network.SseFrame
import com.agentreact.android.core.network.SseStreamClient
import com.agentreact.android.core.network.ThreadMessageItem
import com.agentreact.android.core.network.ThreadMessagesResponse
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.withContext
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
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
 * - 统一对接 Rust 网关 RESTful 会话路由（`/conversations`、`/conversations/{id}`、`/conversations/{id}/messages:stream`）
 *   与 HITL 恢复流接口（`/chat/resume`）；
 * - 兼容规范 SSE 帧（`run_start` / `token` / `tool_call` / `tool_result` / `interrupt` / `thread_title` / `done` / `error`）与历史事件帧；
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

    private fun encodeSegment(value: String): String =
        URLEncoder.encode(value, Charsets.UTF_8.name()).replace("+", "%20")

    suspend fun listThreads(): List<ChatThreadItem> = transport.getJson("/conversations")

    suspend fun createThread(title: String? = null): ChatThreadItem =
        transport.postJson("/conversations", CreateThreadRequest(title))

    suspend fun renameThread(threadId: String, title: String): ChatThreadItem {
        val body = buildJsonObject {
            put("title", JsonPrimitive(title.trim()))
        }.toString()
        return transport.patchRawJson("/conversations/${encodeSegment(threadId)}", body)
    }

    suspend fun pinThread(threadId: String, pinned: Boolean): ChatThreadItem {
        val body = buildJsonObject {
            put("pinned", JsonPrimitive(pinned))
        }.toString()
        return transport.patchRawJson("/conversations/${encodeSegment(threadId)}", body)
    }

    suspend fun deleteThread(threadId: String) {
        transport.deleteNoContent("/conversations/${encodeSegment(threadId)}")
    }

    suspend fun fetchThreadMessages(threadId: String): ThreadMessagesResponse {
        val element: JsonElement = transport.getJson("/conversations/${encodeSegment(threadId)}/messages")
        return when (element) {
            is JsonArray -> ThreadMessagesResponse(
                threadId = threadId,
                messages = json.decodeFromJsonElement(ListSerializer(ThreadMessageItem.serializer()), element),
            )
            else -> json.decodeFromJsonElement(ThreadMessagesResponse.serializer(), element)
        }
    }

    suspend fun fetchThreadStateJson(threadId: String): String {
        val element: JsonElement = transport.getJson("/chat-thread/state?thread_id=${encodeSegment(threadId)}")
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
        val selectedModel = request.models["normal"]?.takeIf { it.isNotBlank() }
            ?: request.models["chat"]?.takeIf { it.isNotBlank() }
            ?: request.models["chitchat"]?.takeIf { it.isNotBlank() }
            ?: request.models["default"]?.takeIf { it.isNotBlank() }
            ?: request.models.values.firstOrNull { it.isNotBlank() }
        val payload = json.encodeToString(
            ConversationStreamBody(
                content = request.message,
                modelId = selectedModel,
                kbIds = request.kbIds,
                models = request.models.takeIf { it.isNotEmpty() },
            ),
        )
        val path = "/conversations/${encodeSegment(request.threadId)}/messages:stream"
        return sseClient.streamResumable(
            initialLastEventId = initialLastEventId,
            onCallCreated = onCallCreated,
            buildRequest = {
                transport.buildAuthorizedPostRequest(
                    path = path,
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
        val payload = json.encodeToString(ChatResumeRequest.serializer(), request)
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
     * 订阅用户级会话异步合规事件流（GET /api/chat/events）。
     */
    fun subscribeComplianceEvents(): Flow<AsyncComplianceViolationEvent> =
        sseClient.subscribeWithBackoff(
            initialBackoffMs = 5_000L,
            maxBackoffMs = 60_000L,
            buildRequest = {
                transport.buildAuthorizedGetRequest("/chat/events", accept = "text/event-stream")
            },
        ).mapNotNull { frame ->
            if (frame.event != "compliance_violation") return@mapNotNull null
            decodeAsyncComplianceEvent(frame.data)
        }.flowOn(Dispatchers.IO)

    internal fun decodeAsyncComplianceEvent(rawJson: String): AsyncComplianceViolationEvent? {
        val obj = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull() ?: return null
        val threadId = obj.str("thread_id").ifBlank { obj.str("conversation_id") }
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
            "run_start", "run_started" -> ChatSseEvent.RunStart(
                runId = obj.str("run_id"),
                threadId = obj.str("thread_id").ifBlank { obj.str("conversation_id") },
            )
            "thread_title" -> ChatSseEvent.ThreadTitle(
                threadId = obj.str("thread_id").ifBlank { obj.str("conversation_id") },
                title = obj.str("title"),
            )
            "token" -> ChatSseEvent.Token(
                messageId = obj.str("message_id"),
                content = obj.str("content").ifEmpty { obj.str("text") },
                reasoning = obj["reasoning"]?.jsonPrimitive?.contentOrNull,
            )
            "delta" -> ChatSseEvent.Token(
                messageId = obj.str("message_id"),
                content = obj.str("text").ifEmpty { obj.str("content") },
                reasoning = null,
            )
            "reasoning" -> ChatSseEvent.Token(
                messageId = obj.str("message_id"),
                content = "",
                reasoning = obj.str("text").ifEmpty { obj.str("reasoning") },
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
            "interrupt", "approval_required" -> ChatSseEvent.Interrupt(
                InterruptPayload(
                    interruptId = obj.str("interrupt_id").ifBlank { obj.str("approval_id") },
                    kind = obj.str("kind").ifBlank { "approval" },
                    title = obj.str("title").ifBlank { obj.str("tool_name") },
                    description = obj["description"]?.jsonPrimitive?.contentOrNull,
                    payload = obj["payload"] as? JsonObject,
                ),
            )
            "error" -> ChatSseEvent.Error(
                message = obj.str("message").ifBlank { "服务端返回流式错误" },
            )
            "done" -> ChatSseEvent.Done(
                status = obj.str("status").ifBlank { obj.str("finish_reason") },
                durationMs = obj["duration_ms"]?.jsonPrimitive?.longOrNull,
            )
            else -> null
        }
    }

    private fun JsonObject.str(key: String): String =
        this[key]?.jsonPrimitive?.contentOrNull ?: ""
}
