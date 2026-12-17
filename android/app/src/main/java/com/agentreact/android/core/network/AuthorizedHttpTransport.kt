package com.agentreact.android.core.network

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.withContext
import kotlinx.serialization.KSerializer
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import okhttp3.Call
import okhttp3.Dns
import okhttp3.Headers
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import java.io.IOException
import java.net.Inet6Address
import java.net.InetAddress
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

object Ipv6PreferDns : Dns {
    override fun lookup(hostname: String): List<InetAddress> {
        val addresses = Dns.SYSTEM.lookup(hostname)
        val ipv6 = addresses.filterIsInstance<Inet6Address>()
        val others = addresses.filter { it !is Inet6Address }
        return ipv6 + others
    }
}

enum class RefreshResult {
    Refreshed,
    Unauthorized,
    NetworkError,
}

/**
 * 统一鉴权 HTTP 传输层：
 * - 持有可注入的 OkHttpClient（普通请求 + 长连接流）、Json 编解码器、SEC-02 混合信封密钥管理器与 IPv6 优先 DNS；
 * - 内置单飞（single-flight）401 双令牌静默刷新锁与一次自动重试；
 * - 支持在敏感凭据接口按需附带 `X-Client-Pubkey` 请求头并严格 Fail-Closed 解密 `enc:v1:...` 密文；
 * - 仅在服务端明确返回 401/403 时通过 [sessionExpiredEvents] 广播会话过期事件，网络抖动不触发强制登出。
 */
class AuthorizedHttpTransport(
    private val baseUrlProvider: () -> String,
    private val tokenProvider: () -> String,
    private val refreshTokenProvider: () -> String,
    private val onTokensRefreshed: (accessToken: String, refreshToken: String) -> Unit,
    val json: Json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
        encodeDefaults = true
    },
    val httpClient: OkHttpClient = defaultHttpClient(),
    val streamClient: OkHttpClient = defaultStreamClient(httpClient),
    val secretTransport: SecretTransportManager = SecretTransportManager(json),
) {
    companion object {
        val JSON_MEDIA = "application/json; charset=utf-8".toMediaType()

        fun defaultHttpClient(): OkHttpClient = OkHttpClient.Builder()
            .dns(Ipv6PreferDns)
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .writeTimeout(30, TimeUnit.SECONDS)
            .build()

        fun defaultStreamClient(base: OkHttpClient): OkHttpClient = base.newBuilder()
            .readTimeout(0, TimeUnit.SECONDS)
            .pingInterval(20, TimeUnit.SECONDS)
            .build()
    }

    private val refreshLock = Any()

    private val _sessionExpiredEvents = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
    val sessionExpiredEvents: SharedFlow<Unit> = _sessionExpiredEvents.asSharedFlow()

    fun apiUrl(path: String): String {
        val base = baseUrlProvider().trimEnd('/')
        return "$base/api$path"
    }

    fun decryptSecretEnvelope(envelope: String): String =
        secretTransport.decryptEnvelope(envelope)

    fun Request.Builder.withAuth(): Request.Builder {
        val token = tokenProvider()
        if (token.isNotBlank()) {
            header("Authorization", "Bearer $token")
        }
        return this
    }

    fun Request.Builder.withClientPubkey(enabled: Boolean): Request.Builder {
        if (enabled) {
            header(SecretTransportManager.HEADER_CLIENT_PUBKEY, secretTransport.getClientPubkeyHeader())
        }
        return this
    }

    fun buildAuthorizedGetRequest(
        path: String,
        accept: String? = null,
        withClientPubkey: Boolean = false,
    ): Request {
        val builder = Request.Builder()
            .url(apiUrl(path))
            .withAuth()
            .withClientPubkey(withClientPubkey)
            .get()
        if (!accept.isNullOrBlank()) {
            builder.header("Accept", accept)
        }
        return builder.build()
    }

    fun buildAuthorizedPostRequest(
        path: String,
        jsonPayload: String,
        accept: String? = null,
        withClientPubkey: Boolean = false,
    ): Request {
        val builder = Request.Builder()
            .url(apiUrl(path))
            .withAuth()
            .withClientPubkey(withClientPubkey)
            .post(jsonPayload.toRequestBody(JSON_MEDIA))
        if (!accept.isNullOrBlank()) {
            builder.header("Accept", accept)
        }
        return builder.build()
    }

    fun buildAuthorizedPatchRequest(
        path: String,
        jsonPayload: String,
        accept: String? = null,
        withClientPubkey: Boolean = false,
    ): Request {
        val builder = Request.Builder()
            .url(apiUrl(path))
            .withAuth()
            .withClientPubkey(withClientPubkey)
            .patch(jsonPayload.toRequestBody(JSON_MEDIA))
        if (!accept.isNullOrBlank()) {
            builder.header("Accept", accept)
        }
        return builder.build()
    }

    fun buildAuthorizedDeleteRequest(
        path: String,
        accept: String? = null,
        withClientPubkey: Boolean = false,
    ): Request {
        val builder = Request.Builder()
            .url(apiUrl(path))
            .withAuth()
            .withClientPubkey(withClientPubkey)
            .delete()
        if (!accept.isNullOrBlank()) {
            builder.header("Accept", accept)
        }
        return builder.build()
    }

    fun extractRefreshCookie(headers: Headers): String {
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
     * 区分 401/403（[RefreshResult.Unauthorized]）与瞬时网络/5xx 故障（[RefreshResult.NetworkError]）。
     */
    fun refreshSessionBlocking(failedAccessToken: String = tokenProvider()): RefreshResult {
        synchronized(refreshLock) {
            val latestToken = tokenProvider()
            if (latestToken.isNotBlank() && latestToken != failedAccessToken) {
                return RefreshResult.Refreshed
            }
            val currentRefresh = refreshTokenProvider()
            if (currentRefresh.isBlank()) {
                return RefreshResult.Unauthorized
            }
            val req = Request.Builder()
                .url(apiUrl("/auth/refresh"))
                .header("Cookie", "agent_refresh=$currentRefresh")
                .post("".toRequestBody(JSON_MEDIA))
                .build()
            return try {
                httpClient.newCall(req).execute().use { resp ->
                    if (resp.code == 401 || resp.code == 403) {
                        return@use RefreshResult.Unauthorized
                    }
                    if (!resp.isSuccessful) {
                        return@use RefreshResult.NetworkError
                    }
                    val raw = resp.body?.string().orEmpty()
                    val parsed = json.decodeFromString<LoginResponse>(raw)
                    val rotatedRefresh = extractRefreshCookie(resp.headers).ifBlank { currentRefresh }
                    onTokensRefreshed(parsed.accessToken, rotatedRefresh)
                    RefreshResult.Refreshed
                }
            } catch (_: Exception) {
                RefreshResult.NetworkError
            }
        }
    }

    fun notifySessionExpired() {
        _sessionExpiredEvents.tryEmit(Unit)
    }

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

        when (refreshSessionBlocking(tokenBefore)) {
            RefreshResult.Refreshed -> Unit
            RefreshResult.Unauthorized -> {
                notifySessionExpired()
                throw IOException("登录状态已过期，请重新登录")
            }
            RefreshResult.NetworkError -> {
                throw IOException("网络异常，暂时无法刷新登录状态，请稍后重试")
            }
        }

        val retryCall = targetClient.newCall(buildRequest())
        onCallCreated?.invoke(retryCall)
        val retryResp = retryCall.execute()
        if (retryResp.code == 401) {
            retryResp.close()
            notifySessionExpired()
            throw IOException("登录状态已过期，请重新登录")
        }
        return retryResp
    }

    @PublishedApi
    internal suspend fun <T> executeAuthorizedCancellable(
        buildRequest: () -> Request,
        handleResponse: (Response) -> T,
    ): T = withContext(Dispatchers.IO) {
        val activeCall = AtomicReference<Call?>(null)
        val job = currentCoroutineContext()[Job]
        val cancelHandle = job?.invokeOnCompletion { cause ->
            if (cause != null) {
                activeCall.get()?.cancel()
            }
        }
        try {
            executeAuthorized(
                onCallCreated = { call ->
                    activeCall.set(call)
                    if (job?.isCancelled == true) {
                        call.cancel()
                    }
                },
                buildRequest = buildRequest,
            ).use(handleResponse)
        } finally {
            cancelHandle?.dispose()
            activeCall.set(null)
        }
    }

    suspend inline fun <reified Resp> getJson(
        path: String,
        withClientPubkey: Boolean = false,
    ): Resp =
        executeAuthorizedCancellable(
            buildRequest = { buildAuthorizedGetRequest(path, withClientPubkey = withClientPubkey) },
        ) { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            json.decodeFromString(raw)
        }

    suspend inline fun <reified Req, reified Resp> postJson(
        path: String,
        body: Req,
        withClientPubkey: Boolean = false,
    ): Resp {
        val payload = json.encodeToString(body)
        return postRawJson(path, payload, withClientPubkey = withClientPubkey)
    }

    suspend inline fun <reified Resp> postRawJson(
        path: String,
        rawJson: String,
        withClientPubkey: Boolean = false,
    ): Resp =
        executeAuthorizedCancellable(
            buildRequest = { buildAuthorizedPostRequest(path, rawJson, withClientPubkey = withClientPubkey) },
        ) { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            json.decodeFromString(raw)
        }

    suspend inline fun <reified Req> postNoContent(path: String, body: Req) {
        val payload = json.encodeToString(body)
        executeAuthorizedCancellable(
            buildRequest = { buildAuthorizedPostRequest(path, payload) },
        ) { resp ->
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${resp.body?.string().orEmpty().take(200)}")
            }
        }
    }

    suspend inline fun <reified Req, reified Resp> patchJson(
        path: String,
        body: Req,
        withClientPubkey: Boolean = false,
    ): Resp {
        val payload = json.encodeToString(body)
        return patchRawJson(path, payload, withClientPubkey = withClientPubkey)
    }

    suspend inline fun <reified Resp> patchRawJson(
        path: String,
        rawJson: String,
        withClientPubkey: Boolean = false,
    ): Resp =
        executeAuthorizedCancellable(
            buildRequest = { buildAuthorizedPatchRequest(path, rawJson, withClientPubkey = withClientPubkey) },
        ) { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            json.decodeFromString(raw)
        }

    suspend inline fun <reified Resp> deleteJson(
        path: String,
        withClientPubkey: Boolean = false,
    ): Resp =
        executeAuthorizedCancellable(
            buildRequest = { buildAuthorizedDeleteRequest(path, withClientPubkey = withClientPubkey) },
        ) { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            json.decodeFromString(raw)
        }

    suspend fun deleteNoContent(path: String) {
        executeAuthorizedCancellable(
            buildRequest = { buildAuthorizedDeleteRequest(path) },
        ) { resp ->
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${resp.body?.string().orEmpty().take(200)}")
            }
        }
    }

    suspend inline fun <reified Resp> postMultipartJson(
        path: String,
        noinline buildBody: () -> MultipartBody,
    ): Resp = executeAuthorizedCancellable(
        buildRequest = {
            Request.Builder()
                .url(apiUrl(path))
                .withAuth()
                .post(buildBody())
                .build()
        },
    ) { resp ->
        val raw = resp.body?.string().orEmpty()
        if (!resp.isSuccessful) {
            throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
        }
        json.decodeFromString(raw)
    }

    suspend fun getBytes(
        path: String,
        defaultMediaType: String = "application/octet-stream",
    ): Pair<ByteArray, String> = executeAuthorizedCancellable(
        buildRequest = { buildAuthorizedGetRequest(path) },
    ) { resp ->
        val mediaType = resp.header("Content-Type") ?: defaultMediaType
        val isExpectedBinaryStatus = resp.code == 200 || resp.code == 206
        val looksLikeErrorBody = mediaType.contains("json", ignoreCase = true) ||
            mediaType.startsWith("text/", ignoreCase = true)
        if (!isExpectedBinaryStatus || looksLikeErrorBody) {
            val raw = resp.body?.string().orEmpty().take(240)
            throw IOException("HTTP ${resp.code}: $raw")
        }
        val bytes = resp.body?.bytes() ?: throw IOException("未返回二进制数据")
        if (bytes.isEmpty()) throw IOException("返回内容为空")
        bytes to mediaType
    }

    suspend fun <Req> postForBytes(
        path: String,
        body: Req,
        serializer: KSerializer<Req>,
        defaultMediaType: String = "application/octet-stream",
    ): Pair<ByteArray, String> {
        val payload = json.encodeToString(serializer, body)
        return executeAuthorizedCancellable(
            buildRequest = { buildAuthorizedPostRequest(path, payload) },
        ) { resp ->
            val mediaType = resp.header("Content-Type") ?: defaultMediaType
            val isExpectedBinaryStatus = resp.code == 200 || resp.code == 206
            val looksLikeErrorBody = mediaType.contains("json", ignoreCase = true) ||
                mediaType.startsWith("text/", ignoreCase = true)
            if (!isExpectedBinaryStatus || looksLikeErrorBody) {
                val raw = resp.body?.string().orEmpty().take(240)
                throw IOException("HTTP ${resp.code}: $raw")
            }
            val bytes = resp.body?.bytes() ?: throw IOException("未返回二进制数据")
            if (bytes.isEmpty()) throw IOException("返回内容为空")
            bytes to mediaType
        }
    }
}
