package com.agentreact.android.core.network

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import okhttp3.Call
import okhttp3.Dns
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.IOException
import java.net.Inet6Address
import java.net.InetAddress
import java.util.concurrent.TimeUnit

private object Ipv6PreferDns : Dns {
    override fun lookup(hostname: String): List<InetAddress> {
        val addresses = Dns.SYSTEM.lookup(hostname)
        val ipv6 = addresses.filterIsInstance<Inet6Address>()
        val others = addresses.filter { it !is Inet6Address }
        return ipv6 + others
    }
}

sealed interface ChatSseEvent {
    data class RunStart(val runId: String, val threadId: String) : ChatSseEvent
    data class ThreadTitle(val threadId: String, val title: String) : ChatSseEvent
    data class Token(val messageId: String, val content: String, val reasoning: String?) : ChatSseEvent
    data class Answer(val messageId: String, val content: String) : ChatSseEvent
    data class Progress(val messageId: String, val progressId: String, val text: String) : ChatSseEvent
    data class ToolCall(val toolCallId: String, val name: String) : ChatSseEvent
    data class ToolResult(val toolCallId: String, val name: String, val output: String, val isError: Boolean) : ChatSseEvent
    data class ComplianceViolation(val notice: String, val violatedRules: List<String>) : ChatSseEvent
    data class Interrupt(val interrupt: InterruptPayload) : ChatSseEvent
    data class Error(val message: String) : ChatSseEvent
    data class Done(val status: String, val durationMs: Long?) : ChatSseEvent
}

class AgentApiClient(
    private val baseUrlProvider: () -> String,
    private val tokenProvider: () -> String,
) {
    val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    val httpClient: OkHttpClient = OkHttpClient.Builder()
        .dns(Ipv6PreferDns)
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.SECONDS) // 支持长连接 SSE 流式读取
        .writeTimeout(30, TimeUnit.SECONDS)
        .build()

    private val jsonMedia = "application/json; charset=utf-8".toMediaType()
    private val wavMedia = "audio/wav".toMediaType()

    private fun apiUrl(path: String): String {
        val base = baseUrlProvider().trimEnd('/')
        return "$base/api$path"
    }

    private fun Request.Builder.withAuth(): Request.Builder {
        val token = tokenProvider()
        if (token.isNotBlank()) {
            header("Authorization", "Bearer $token")
        }
        return this
    }

    suspend fun login(username: String, password: String): LoginResponse = withContext(Dispatchers.IO) {
        val body = json.encodeToString(LoginRequest(username, password)).toRequestBody(jsonMedia)
        val req = Request.Builder().url(apiUrl("/auth/login")).post(body).build()
        executeJson(req)
    }

    suspend fun fetchMe(): UserInfo = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/auth/me")).withAuth().get().build()
        executeJson(req)
    }

    suspend fun listThreads(): List<ChatThreadItem> = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/chat-thread/list")).withAuth().get().build()
        executeJson(req)
    }

    suspend fun createThread(title: String? = null): ChatThreadItem = withContext(Dispatchers.IO) {
        val body = json.encodeToString(CreateThreadRequest(title)).toRequestBody(jsonMedia)
        val req = Request.Builder().url(apiUrl("/chat-thread/create")).withAuth().post(body).build()
        executeJson(req)
    }

    suspend fun renameThread(threadId: String, title: String): ChatThreadItem = withContext(Dispatchers.IO) {
        val body = json.encodeToString(RenameThreadRequest(threadId, title)).toRequestBody(jsonMedia)
        val req = Request.Builder().url(apiUrl("/chat-thread/rename")).withAuth().post(body).build()
        executeJson(req)
    }

    suspend fun pinThread(threadId: String, pinned: Boolean): ChatThreadItem = withContext(Dispatchers.IO) {
        val body = json.encodeToString(PinThreadRequest(threadId, pinned)).toRequestBody(jsonMedia)
        val req = Request.Builder().url(apiUrl("/chat-thread/pin")).withAuth().post(body).build()
        executeJson(req)
    }

    suspend fun deleteThread(threadId: String) = withContext(Dispatchers.IO) {
        val body = json.encodeToString(DeleteThreadRequest(threadId)).toRequestBody(jsonMedia)
        val req = Request.Builder().url(apiUrl("/chat-thread/delete")).withAuth().post(body).build()
        httpClient.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${resp.body?.string().orEmpty().take(200)}")
            }
        }
    }

    suspend fun fetchThreadMessages(threadId: String): ThreadMessagesResponse = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/chat-thread/messages?thread_id=$threadId")).withAuth().get().build()
        executeJson(req)
    }

    suspend fun listKnowledgeBases(): List<KnowledgeBaseItem> = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/knowledge/list")).withAuth().get().build()
        executeJson(req)
    }

    suspend fun fetchVoiceConfig(): VoiceConfiguration = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/voice/config")).withAuth().get().build()
        executeJson(req)
    }

    suspend fun fetchVoicePreview(
        voiceId: String? = null,
        systemModelId: String? = null,
        speed: Float = 1.0f,
    ): Pair<ByteArray, String> = withContext(Dispatchers.IO) {
        val payload = VoicePreviewRequest(
            voiceId = voiceId,
            systemModelId = systemModelId,
            speed = speed.coerceIn(0.8f, 1.4f),
        )
        val body = json.encodeToString(payload).toRequestBody(jsonMedia)
        val req = Request.Builder().url(apiUrl("/voice/preview")).withAuth().post(body).build()
        httpClient.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) {
                val raw = resp.body?.string().orEmpty().take(200)
                throw IOException("HTTP ${resp.code}: $raw")
            }
            val bytes = resp.body?.bytes() ?: throw IOException("未返回试听音频")
            if (bytes.isEmpty()) throw IOException("试听音频为空")
            val mediaType = resp.header("Content-Type") ?: "audio/mpeg"
            bytes to mediaType
        }
    }

    suspend fun streamChat(
        request: ChatStreamRequest,
        onCallCreated: (Call) -> Unit,
        onEvent: (ChatSseEvent) -> Unit,
    ) = withContext(Dispatchers.IO) {
        val body = json.encodeToString(request).toRequestBody(jsonMedia)
        val httpReq = Request.Builder()
            .url(apiUrl("/chat/stream"))
            .withAuth()
            .header("Accept", "text/event-stream")
            .post(body)
            .build()
        consumeChatSse(httpReq, onCallCreated, onEvent)
    }

    suspend fun resumeChat(
        request: ChatResumeRequest,
        onCallCreated: (Call) -> Unit,
        onEvent: (ChatSseEvent) -> Unit,
    ) = withContext(Dispatchers.IO) {
        val body = json.encodeToString(request).toRequestBody(jsonMedia)
        val httpReq = Request.Builder()
            .url(apiUrl("/chat/resume"))
            .withAuth()
            .header("Accept", "text/event-stream")
            .post(body)
            .build()
        consumeChatSse(httpReq, onCallCreated, onEvent)
    }

    private fun consumeChatSse(
        request: Request,
        onCallCreated: (Call) -> Unit,
        onEvent: (ChatSseEvent) -> Unit,
    ) {
        val call = httpClient.newCall(request)
        onCallCreated(call)
        call.execute().use { resp ->
            if (!resp.isSuccessful) {
                val raw = resp.body?.string().orEmpty().take(240)
                throw IOException("HTTP ${resp.code}: $raw")
            }
            val source = resp.body?.source() ?: throw IOException("空响应流")
            var eventType = ""
            val dataLines = StringBuilder()

            while (!source.exhausted()) {
                val line = source.readUtf8Line() ?: break
                when {
                    line.startsWith("event:") -> eventType = line.removePrefix("event:").trim()
                    line.startsWith("data:") -> {
                        if (dataLines.isNotEmpty()) dataLines.append('\n')
                        dataLines.append(line.removePrefix("data:").trim())
                    }
                    line.isBlank() -> {
                        if (eventType.isNotEmpty() && dataLines.isNotEmpty()) {
                            decodeChatSseEvent(eventType, dataLines.toString())?.let(onEvent)
                        }
                        eventType = ""
                        dataLines.setLength(0)
                    }
                }
            }
            if (eventType.isNotEmpty() && dataLines.isNotEmpty()) {
                decodeChatSseEvent(eventType, dataLines.toString())?.let(onEvent)
            }
        }
    }

    private fun decodeChatSseEvent(event: String, rawJson: String): ChatSseEvent? {
        val obj = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull() ?: return null
        return when (event) {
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
            "progress" -> ChatSseEvent.Progress(
                messageId = obj.str("message_id"),
                progressId = obj.str("progress_id"),
                text = obj.str("text"),
            )
            "tool_call" -> ChatSseEvent.ToolCall(
                toolCallId = obj.str("tool_call_id"),
                name = obj.str("name"),
            )
            "tool_result" -> ChatSseEvent.ToolResult(
                toolCallId = obj.str("tool_call_id"),
                name = obj.str("name"),
                output = obj.str("output"),
                isError = obj["is_error"]?.jsonPrimitive?.booleanOrNull ?: false,
            )
            "compliance_violation" -> ChatSseEvent.ComplianceViolation(
                notice = obj.str("notice"),
                violatedRules = obj["violated_rules"]?.jsonArray?.mapNotNull { it.jsonPrimitive.contentOrNull }.orEmpty(),
            )
            "interrupt" -> ChatSseEvent.Interrupt(
                interrupt = InterruptPayload(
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

    suspend fun evaluateBargeIn(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse = withContext(Dispatchers.IO) {
        val multipart = MultipartBody.Builder()
            .setType(MultipartBody.FORM)
            .addFormDataPart("asr_model_id", asrModelId)
            .addFormDataPart("speaking_context", speakingContext)
            .addFormDataPart("models", "{}")
            .addFormDataPart("audio", "barge-in.wav", wavBytes.toRequestBody(wavMedia))
            .build()
        val req = Request.Builder().url(apiUrl("/voice/barge-in")).withAuth().post(multipart).build()
        executeJson(req)
    }

    fun buildVoiceChatStreamRequest(
        threadId: String,
        asrModelId: String,
        voiceId: String?,
        systemModelId: String?,
        speed: Float,
        kbIds: Set<String>,
        wavBytes: ByteArray? = null,
        text: String? = null,
    ): Request {
        val builder = MultipartBody.Builder()
            .setType(MultipartBody.FORM)
            .addFormDataPart("thread_id", threadId)
            .addFormDataPart("asr_model_id", asrModelId)
            .addFormDataPart("speed", speed.toString())
            .addFormDataPart("kb_ids", json.encodeToString(kbIds.toList()))
            .addFormDataPart("models", "{}")
        if (!voiceId.isNullOrBlank()) builder.addFormDataPart("voice_id", voiceId)
        if (!systemModelId.isNullOrBlank()) builder.addFormDataPart("system_model_id", systemModelId)
        if (!text.isNullOrBlank()) {
            builder.addFormDataPart("text", text)
        } else if (wavBytes != null) {
            builder.addFormDataPart("audio", "speech.wav", wavBytes.toRequestBody(wavMedia))
        }
        return Request.Builder()
            .url(apiUrl("/voice/chat/stream"))
            .withAuth()
            .header("Accept", "text/event-stream")
            .post(builder.build())
            .build()
    }

    private inline fun <reified T> executeJson(request: Request): T {
        httpClient.newCall(request).execute().use { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            return json.decodeFromString(raw)
        }
    }
}
