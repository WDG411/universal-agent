package com.agentreact.android.core.network

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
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
import okhttp3.Dns
import okhttp3.Headers
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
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

data class LoginSessionResult(
    val response: LoginResponse,
    val refreshToken: String,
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

class AgentApiClient(
    private val baseUrlProvider: () -> String,
    private val tokenProvider: () -> String,
    private val refreshTokenProvider: () -> String,
    private val onTokensRefreshed: (accessToken: String, refreshToken: String) -> Unit,
    private val onSessionExpired: () -> Unit,
) {
    val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    val httpClient: OkHttpClient = OkHttpClient.Builder()
        .dns(Ipv6PreferDns)
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .writeTimeout(30, TimeUnit.SECONDS)
        .build()

    val streamClient: OkHttpClient = httpClient.newBuilder()
        .readTimeout(0, TimeUnit.SECONDS) // 专供 WebSocket / SSE 长连接
        .pingInterval(20, TimeUnit.SECONDS) // WebSocket 心跳保活
        .build()

    private val jsonMedia = "application/json; charset=utf-8".toMediaType()
    private val wavMedia = "audio/wav".toMediaType()
    private val refreshLock = Any()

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

    fun buildAuthorizedGetRequest(path: String, accept: String? = null): Request {
        val builder = Request.Builder()
            .url(apiUrl(path))
            .withAuth()
            .get()
        if (!accept.isNullOrBlank()) {
            builder.header("Accept", accept)
        }
        return builder.build()
    }

    private fun extractRefreshCookie(headers: Headers): String {
        for (raw in headers.values("Set-Cookie")) {
            val firstPair = raw.substringBefore(';').trim()
            if (firstPair.startsWith("agent_refresh=")) {
                return firstPair.removePrefix("agent_refresh=").trim()
            }
        }
        return ""
    }

    /**
     * 使用持久化的 agent_refresh Cookie 静默轮换双令牌（并发 401 时合并为单次刷新）。
     */
    fun refreshSessionBlocking(failedAccessToken: String = tokenProvider()): Boolean {
        synchronized(refreshLock) {
            val latestToken = tokenProvider()
            if (latestToken.isNotBlank() && latestToken != failedAccessToken) {
                return true
            }
            val currentRefresh = refreshTokenProvider()
            if (currentRefresh.isBlank()) {
                return false
            }
            val req = Request.Builder()
                .url(apiUrl("/auth/refresh"))
                .header("Cookie", "agent_refresh=$currentRefresh")
                .post("".toRequestBody(jsonMedia))
                .build()
            return runCatching {
                httpClient.newCall(req).execute().use { resp ->
                    if (!resp.isSuccessful) return@use false
                    val raw = resp.body?.string().orEmpty()
                    val parsed = json.decodeFromString<LoginResponse>(raw)
                    val rotatedRefresh = extractRefreshCookie(resp.headers).ifBlank { currentRefresh }
                    onTokensRefreshed(parsed.accessToken, rotatedRefresh)
                    true
                }
            }.getOrDefault(false)
        }
    }

    fun notifySessionExpired() {
        onSessionExpired()
    }

    fun buildVoiceWebSocketRequest(): Request {
        val base = baseUrlProvider().trimEnd('/')
        val wsBase = when {
            base.startsWith("https://") -> "wss://" + base.removePrefix("https://")
            base.startsWith("http://") -> "ws://" + base.removePrefix("http://")
            else -> "wss://$base"
        }
        return Request.Builder()
            .url("$wsBase/api/voice/ws")
            .withAuth()
            .build()
    }

    /**
     * 执行带鉴权自动续期的请求：
     * - 收到 HTTP 401 时尝试用 agent_refresh 静默刷新并重试一次；
     * - 若刷新失败则触发 onSessionExpired()，自动跳回登录页。
     */
    fun executeAuthorized(
        onCallCreated: ((Call) -> Unit)? = null,
        streaming: Boolean = false,
        buildRequest: () -> Request,
    ): Response {
        val targetClient = if (streaming) streamClient else httpClient
        val tokenBefore = tokenProvider()
        val firstCall = targetClient.newCall(buildRequest())
        onCallCreated?.invoke(firstCall)
        val firstResp = firstCall.execute()
        if (firstResp.code != 401) {
            return firstResp
        }
        firstResp.close()

        val refreshed = refreshSessionBlocking(tokenBefore)
        if (!refreshed) {
            onSessionExpired()
            throw IOException("登录状态已过期，请重新登录")
        }

        val retryCall = targetClient.newCall(buildRequest())
        onCallCreated?.invoke(retryCall)
        val retryResp = retryCall.execute()
        if (retryResp.code == 401) {
            retryResp.close()
            onSessionExpired()
            throw IOException("登录状态已过期，请重新登录")
        }
        return retryResp
    }

    suspend fun login(username: String, password: String): LoginSessionResult = withContext(Dispatchers.IO) {
        val body = json.encodeToString(LoginRequest(username, password)).toRequestBody(jsonMedia)
        val req = Request.Builder().url(apiUrl("/auth/login")).post(body).build()
        httpClient.newCall(req).execute().use { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            val parsed = json.decodeFromString<LoginResponse>(raw)
            val refreshToken = extractRefreshCookie(resp.headers)
            LoginSessionResult(response = parsed, refreshToken = refreshToken)
        }
    }

    suspend fun fetchMe(): UserInfo = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/auth/me")).withAuth().get().build()
        }
    }

    suspend fun listThreads(): List<ChatThreadItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/chat-thread/list")).withAuth().get().build()
        }
    }

    suspend fun createThread(title: String? = null): ChatThreadItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(CreateThreadRequest(title))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/chat-thread/create"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun renameThread(threadId: String, title: String): ChatThreadItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(RenameThreadRequest(threadId, title))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/chat-thread/rename"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun pinThread(threadId: String, pinned: Boolean): ChatThreadItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(PinThreadRequest(threadId, pinned))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/chat-thread/pin"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun deleteThread(threadId: String) = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(DeleteThreadRequest(threadId))
        executeAuthorized {
            Request.Builder()
                .url(apiUrl("/chat-thread/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }.use { resp ->
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${resp.body?.string().orEmpty().take(200)}")
            }
        }
    }

    suspend fun fetchThreadMessages(threadId: String): ThreadMessagesResponse = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/chat-thread/messages?thread_id=$threadId")).withAuth().get().build()
        }
    }

    suspend fun listKnowledgeBases(): List<KnowledgeBaseItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/knowledge/list")).withAuth().get().build()
        }
    }

    suspend fun createKnowledgeBase(name: String, description: String = ""): KnowledgeBaseItem =
        withContext(Dispatchers.IO) {
            val payload = json.encodeToString(CreateKnowledgeBaseRequest(name = name, description = description))
            executeAuthorizedJson {
                Request.Builder()
                    .url(apiUrl("/knowledge/create"))
                    .withAuth()
                    .post(payload.toRequestBody(jsonMedia))
                    .build()
            }
        }

    suspend fun updateKnowledgeBase(kbId: String, name: String, description: String = ""): KnowledgeBaseItem =
        withContext(Dispatchers.IO) {
            val payload = json.encodeToString(
                UpdateKnowledgeBaseRequest(kbId = kbId, name = name, description = description),
            )
            executeAuthorizedJson {
                Request.Builder()
                    .url(apiUrl("/knowledge/update"))
                    .withAuth()
                    .post(payload.toRequestBody(jsonMedia))
                    .build()
            }
        }

    suspend fun updateKnowledgeConfig(
        kbId: String,
        config: KnowledgeRetrievalConfig,
    ): KnowledgeBaseItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(
            UpdateKnowledgeConfigRequest(kbId = kbId, config = config),
        )
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/knowledge/update-config"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun deleteKnowledgeBase(kbId: String): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(DeleteKnowledgeBaseRequest(kbId = kbId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/knowledge/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun uploadKnowledgeDocument(
        kbId: String,
        fileName: String,
        mimeType: String,
        bytes: ByteArray,
    ): KnowledgeDocumentItem = withContext(Dispatchers.IO) {
        val media = mimeType.toMediaTypeOrNull() ?: "application/octet-stream".toMediaType()
        executeAuthorizedJson {
            val multipart = MultipartBody.Builder()
                .setType(MultipartBody.FORM)
                .addFormDataPart("kb_id", kbId)
                .addFormDataPart("file", fileName, bytes.toRequestBody(media))
                .build()
            Request.Builder()
                .url(apiUrl("/knowledge/document-upload"))
                .withAuth()
                .post(multipart)
                .build()
        }
    }

    suspend fun ingestKnowledgeDocument(docId: String): KnowledgeDocumentItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(IngestDocumentRequest(docId = docId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/knowledge/document-ingest"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun retryKnowledgeDocument(docId: String): KnowledgeDocumentItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(RetryDocumentRequest(docId = docId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/knowledge/document-retry"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun toggleKnowledgeDocument(docId: String, enabled: Boolean): KnowledgeDocumentItem =
        withContext(Dispatchers.IO) {
            val payload = json.encodeToString(ToggleDocumentRequest(docId = docId, enabled = enabled))
            executeAuthorizedJson {
                Request.Builder()
                    .url(apiUrl("/knowledge/document-toggle"))
                    .withAuth()
                    .post(payload.toRequestBody(jsonMedia))
                    .build()
            }
        }

    suspend fun deleteKnowledgeDocument(docId: String): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(DeleteDocumentRequest(docId = docId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/knowledge/document-delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun retrieveKnowledgePreview(
        query: String,
        kbIds: List<String>,
        topK: Int? = null,
    ): List<RetrievedChunkItem> = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(RetrievePreviewRequest(query = query, kbIds = kbIds, topK = topK))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/knowledge/retrieve"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun fetchModelCatalog(): ModelMetaResponse = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/meta/models")).withAuth().get().build()
        }
    }

    // ==================== 模型配置控制台接口 ====================

    suspend fun fetchModelConsole(): ModelConsoleResponse = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/list?include_secrets=false"))
                .withAuth()
                .get()
                .build()
        }
    }

    suspend fun createPlatform(
        name: String,
        provider: String,
        baseUrl: String?,
        apiKey: String?,
    ): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(
            PlatformCreateRequest(
                name = name.trim(),
                provider = provider,
                baseUrl = baseUrl?.trim()?.ifBlank { null },
                apiKey = apiKey?.trim()?.ifBlank { null },
            ),
        )
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/platforms/create"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun updatePlatform(
        id: String,
        name: String,
        provider: String,
        baseUrl: String?,
        apiKey: String?,
        clearApiKey: Boolean = false,
    ): ModelSaveResponse = withContext(Dispatchers.IO) {
        val bodyObj = buildJsonObject {
            put("id", JsonPrimitive(id))
            put("name", JsonPrimitive(name.trim()))
            put("provider", JsonPrimitive(provider))
            val trimmedUrl = baseUrl?.trim().orEmpty()
            if (trimmedUrl.isNotEmpty()) {
                put("base_url", JsonPrimitive(trimmedUrl))
            } else {
                put("base_url", JsonNull)
            }
            if (clearApiKey) {
                put("api_key", JsonNull)
            } else {
                val trimmedKey = apiKey?.trim().orEmpty()
                if (trimmedKey.isNotEmpty()) {
                    put("api_key", JsonPrimitive(trimmedKey))
                }
            }
        }
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/platforms/update"))
                .withAuth()
                .post(bodyObj.toString().toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun deletePlatform(id: String, force: Boolean = false): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(PlatformDeleteRequest(id = id, force = force))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/platforms/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun importBailianModels(platformId: String): ImportBailianResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(PlatformKeyRequest(id = platformId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/platforms/import-bailian"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun createModel(request: ModelCreateRequest): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(request)
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/create"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun updateModel(request: ModelUpdateRequest): ModelSaveResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(request)
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/update"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun deleteModel(id: String, force: Boolean = false): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(ModelDeleteRequest(id = id, force = force))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun setDefaultModelRole(role: String, modelId: String): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(RoleUpdateRequest(role = role, modelId = modelId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/models/set-role"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    // ==================== 系统管理控制台接口 ====================

    suspend fun fetchConsoleAnalytics(days: Int = 7, forceRefresh: Boolean = false): AnalyticsOverviewResponse =
        withContext(Dispatchers.IO) {
            val suffix = if (forceRefresh) "&force_refresh=true" else ""
            executeAuthorizedJson {
                Request.Builder()
                    .url(apiUrl("/console/analytics/overview?days=$days$suffix"))
                    .withAuth()
                    .get()
                    .build()
            }
        }

    suspend fun fetchConsoleUsers(): List<ConsoleUserItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/console/users")).withAuth().get().build()
        }
    }

    suspend fun setConsoleUserStatus(userId: Int, status: String): ConsoleUserItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(SetUserStatusRequest(userId = userId, status = status))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/users/set-status"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun revokeConsoleUserSessions(userId: Int): RevokeSessionsResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(RevokeUserSessionsRequest(userId = userId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/users/revoke-sessions"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun deleteConsoleUser(userId: Int): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(DeleteUserRequest(userId = userId))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/users/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun fetchConsoleRoles(): List<ConsoleRoleItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/console/roles")).withAuth().get().build()
        }
    }

    suspend fun deleteConsoleRole(code: String): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(DeleteRoleRequest(code = code))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/roles/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun fetchConsoleApis(): List<ManagedApiItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/console/apis")).withAuth().get().build()
        }
    }

    suspend fun toggleConsoleApi(key: String, enabled: Boolean): ManagedApiItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(ToggleManagedApiRequest(key = key, enabled = enabled))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/apis/toggle"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun fetchConsolePrompts(): List<SystemPromptItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/console/prompts")).withAuth().get().build()
        }
    }

    suspend fun updateConsolePrompt(key: String, content: String): SystemPromptItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(UpdateSystemPromptRequest(key = key, content = content))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/prompts/update"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun resetConsolePrompt(key: String): SystemPromptItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(ResetSystemPromptRequest(key = key))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/prompts/reset"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun fetchConsoleMailAccounts(): List<MailAccountItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/console/mail-accounts")).withAuth().get().build()
        }
    }

    suspend fun toggleConsoleMailAccount(id: String, enabled: Boolean): MailAccountItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(ToggleMailAccountRequest(id = id, enabled = enabled))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/mail-accounts/toggle"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun testConsoleMailAccount(id: String, toEmail: String): MailAccountItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(TestMailAccountRequest(id = id, toEmail = toEmail))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/mail-accounts/test"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun deleteConsoleMailAccount(id: String): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(DeleteMailAccountRequest(id = id))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/mail-accounts/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun fetchConsoleAnnouncements(): List<AnnouncementItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/console/announcements")).withAuth().get().build()
        }
    }

    suspend fun createConsoleAnnouncement(req: CreateAnnouncementRequest): AnnouncementItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(req)
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/announcements/create"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun updateConsoleAnnouncement(req: UpdateAnnouncementRequest): AnnouncementItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(req)
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/announcements/update"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun toggleConsoleAnnouncement(id: String, published: Boolean): AnnouncementItem = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(ToggleAnnouncementRequest(id = id, published = published))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/announcements/toggle"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun deleteConsoleAnnouncement(id: String): OkResponse = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(DeleteAnnouncementRequest(id = id))
        executeAuthorizedJson {
            Request.Builder()
                .url(apiUrl("/console/announcements/delete"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun fetchActiveAnnouncements(): List<AnnouncementItem> = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/announcements/active")).withAuth().get().build()
        }
    }

    suspend fun fetchVoiceConfig(): VoiceConfiguration = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            Request.Builder().url(apiUrl("/voice/config")).withAuth().get().build()
        }
    }

    suspend fun fetchVoicePreview(
        voiceId: String? = null,
        systemModelId: String? = null,
        speed: Float = 1.0f,
    ): Pair<ByteArray, String> = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(
            VoicePreviewRequest(
                voiceId = voiceId,
                systemModelId = systemModelId,
                speed = speed.coerceIn(0.8f, 1.4f),
            ),
        )
        executeAuthorized {
            Request.Builder()
                .url(apiUrl("/voice/preview"))
                .withAuth()
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }.use { resp ->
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

    /**
     * 订阅用户级异步会话事件流（GET /api/chat/events）：
     * 回复结束后后台异步合规审核若判定违规，立即收到 compliance_violation 并原地替换违规卡片。
     */
    suspend fun subscribeChatEvents(
        onComplianceViolation: (AsyncComplianceViolationEvent) -> Unit,
    ) = withContext(Dispatchers.IO) {
        var backoffMs = 2_000L
        while (currentCoroutineContext().isActive) {
            var activeCall: Call? = null
            val handle = currentCoroutineContext().job.invokeOnCompletion { activeCall?.cancel() }
            try {
                executeAuthorized(
                    onCallCreated = { activeCall = it },
                    streaming = true,
                ) {
                    buildAuthorizedGetRequest("/chat/events", accept = "text/event-stream")
                }.use { resp ->
                    if (!resp.isSuccessful) {
                        throw IOException("HTTP ${resp.code}")
                    }
                    backoffMs = 2_000L
                    val source = resp.body?.source() ?: return@use
                    var eventType = ""
                    val dataLines = StringBuilder()
                    while (currentCoroutineContext().isActive && !source.exhausted()) {
                        val line = source.readUtf8Line() ?: break
                        when {
                            line.startsWith("event:") -> eventType = line.removePrefix("event:").trim()
                            line.startsWith("data:") -> {
                                if (dataLines.isNotEmpty()) dataLines.append('\n')
                                dataLines.append(line.removePrefix("data:").trim())
                            }
                            line.isBlank() -> {
                                if (eventType == "compliance_violation" && dataLines.isNotEmpty()) {
                                    parseAsyncComplianceEvent(dataLines.toString())?.let(onComplianceViolation)
                                }
                                eventType = ""
                                dataLines.setLength(0)
                            }
                        }
                    }
                }
            } catch (ce: CancellationException) {
                throw ce
            } catch (_: Throwable) {
                if (!currentCoroutineContext().isActive) break
                delay(backoffMs)
                backoffMs = (backoffMs * 2).coerceAtMost(30_000L)
            } finally {
                handle.dispose()
                activeCall = null
            }
        }
    }

    private fun parseAsyncComplianceEvent(rawJson: String): AsyncComplianceViolationEvent? {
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

    suspend fun streamChat(
        request: ChatStreamRequest,
        onCallCreated: (Call) -> Unit,
        onEvent: (ChatSseEvent) -> Unit,
    ) = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(request)
        consumeChatSse(
            onCallCreated = onCallCreated,
            onEvent = onEvent,
        ) {
            Request.Builder()
                .url(apiUrl("/chat/stream"))
                .withAuth()
                .header("Accept", "text/event-stream")
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    suspend fun resumeChat(
        request: ChatResumeRequest,
        onCallCreated: (Call) -> Unit,
        onEvent: (ChatSseEvent) -> Unit,
    ) = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(request)
        consumeChatSse(
            onCallCreated = onCallCreated,
            onEvent = onEvent,
        ) {
            Request.Builder()
                .url(apiUrl("/chat/resume"))
                .withAuth()
                .header("Accept", "text/event-stream")
                .post(payload.toRequestBody(jsonMedia))
                .build()
        }
    }

    private fun consumeChatSse(
        onCallCreated: (Call) -> Unit,
        onEvent: (ChatSseEvent) -> Unit,
        buildRequest: () -> Request,
    ) {
        executeAuthorized(onCallCreated = onCallCreated, streaming = true, buildRequest = buildRequest).use { resp ->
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
                            parseSseEvent(eventType, dataLines.toString())?.let(onEvent)
                        }
                        eventType = ""
                        dataLines.setLength(0)
                    }
                }
            }
        }
    }

    private fun parseSseEvent(eventType: String, rawJson: String): ChatSseEvent? {
        val obj = runCatching { json.parseToJsonElement(rawJson).jsonObject }.getOrNull() ?: return null
        return when (eventType) {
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

    suspend fun evaluateBargeIn(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse = withContext(Dispatchers.IO) {
        executeAuthorizedJson {
            val multipart = MultipartBody.Builder()
                .setType(MultipartBody.FORM)
                .addFormDataPart("asr_model_id", asrModelId)
                .addFormDataPart("speaking_context", speakingContext)
                .addFormDataPart("models", "{}")
                .addFormDataPart("audio", "barge-in.wav", wavBytes.toRequestBody(wavMedia))
                .build()
            Request.Builder().url(apiUrl("/voice/barge-in")).withAuth().post(multipart).build()
        }
    }

    private inline fun <reified T> executeAuthorizedJson(noinline buildRequest: () -> Request): T {
        executeAuthorized(buildRequest = buildRequest).use { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            return json.decodeFromString(raw)
        }
    }
}
