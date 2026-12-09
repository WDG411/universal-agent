package com.agentreact.android.core.network

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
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

    suspend fun listMessages(threadId: String): List<ThreadMessageItem> = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/chat-thread/messages?thread_id=$threadId")).withAuth().get().build()
        executeJson<ThreadMessagesResponse>(req).messages
    }

    suspend fun listKnowledgeBases(): List<KnowledgeBaseItem> = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/knowledge/list")).withAuth().get().build()
        executeJson(req)
    }

    suspend fun fetchVoiceConfig(): VoiceConfiguration = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(apiUrl("/voice/config")).withAuth().get().build()
        executeJson(req)
    }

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
