package com.agentreact.android.core.network

import kotlinx.coroutines.Dispatchers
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

object Ipv6PreferDns : Dns {
    override fun lookup(hostname: String): List<InetAddress> {
        val addresses = Dns.SYSTEM.lookup(hostname)
        val ipv6 = addresses.filterIsInstance<Inet6Address>()
        val others = addresses.filter { it !is Inet6Address }
        return ipv6 + others
    }
}

/**
 * 统一鉴权 HTTP 传输层：
 * - 持有可注入的 OkHttpClient（普通请求 + 长连接流）、Json 编解码器与 IPv6 优先 DNS；
 * - 内置单飞（single-flight）401 双令牌静默刷新锁与一次自动重试；
 * - 刷新失败时通过 [sessionExpiredEvents] 广播会话过期事件，消除外部回调槽竞态。
 */
class AuthorizedHttpTransport(
    private val baseUrlProvider: () -> String,
    private val tokenProvider: () -> String,
    private val refreshTokenProvider: () -> String,
    private val onTokensRefreshed: (accessToken: String, refreshToken: String) -> Unit,
    val json: Json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    },
    val httpClient: OkHttpClient = defaultHttpClient(),
    val streamClient: OkHttpClient = defaultStreamClient(httpClient),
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

    fun Request.Builder.withAuth(): Request.Builder {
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

    fun buildAuthorizedPostRequest(
        path: String,
        jsonPayload: String,
        accept: String? = null,
    ): Request {
        val builder = Request.Builder()
            .url(apiUrl(path))
            .withAuth()
            .post(jsonPayload.toRequestBody(JSON_MEDIA))
        if (!accept.isNullOrBlank()) {
            builder.header("Accept", accept)
        }
        return builder.build()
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
                .post("".toRequestBody(JSON_MEDIA))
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

        val refreshed = refreshSessionBlocking(tokenBefore)
        if (!refreshed) {
            notifySessionExpired()
            throw IOException("登录状态已过期，请重新登录")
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

    suspend inline fun <reified Resp> getJson(path: String): Resp = withContext(Dispatchers.IO) {
        executeAuthorized {
            buildAuthorizedGetRequest(path)
        }.use { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            json.decodeFromString(raw)
        }
    }

    suspend inline fun <reified Req, reified Resp> postJson(path: String, body: Req): Resp =
        withContext(Dispatchers.IO) {
            val payload = json.encodeToString(body)
            postRawJson(path, payload)
        }

    suspend inline fun <reified Resp> postRawJson(path: String, rawJson: String): Resp =
        withContext(Dispatchers.IO) {
            executeAuthorized {
                buildAuthorizedPostRequest(path, rawJson)
            }.use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
                }
                json.decodeFromString(raw)
            }
        }

    suspend inline fun <reified Req> postNoContent(path: String, body: Req) = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(body)
        executeAuthorized {
            buildAuthorizedPostRequest(path, payload)
        }.use { resp ->
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${resp.body?.string().orEmpty().take(200)}")
            }
        }
    }

    suspend inline fun <reified Resp> postMultipartJson(
        path: String,
        noinline buildBody: () -> MultipartBody,
    ): Resp = withContext(Dispatchers.IO) {
        executeAuthorized {
            Request.Builder()
                .url(apiUrl(path))
                .withAuth()
                .post(buildBody())
                .build()
        }.use { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw IOException("HTTP ${resp.code}: ${raw.take(200)}")
            }
            json.decodeFromString(raw)
        }
    }

    suspend fun <Req> postForBytes(
        path: String,
        body: Req,
        serializer: KSerializer<Req>,
        defaultMediaType: String = "application/octet-stream",
    ): Pair<ByteArray, String> = withContext(Dispatchers.IO) {
        val payload = json.encodeToString(serializer, body)
        executeAuthorized {
            buildAuthorizedPostRequest(path, payload)
        }.use { resp ->
            if (!resp.isSuccessful) {
                val raw = resp.body?.string().orEmpty().take(200)
                throw IOException("HTTP ${resp.code}: $raw")
            }
            val bytes = resp.body?.bytes() ?: throw IOException("未返回二进制数据")
            if (bytes.isEmpty()) throw IOException("返回内容为空")
            val mediaType = resp.header("Content-Type") ?: defaultMediaType
            bytes to mediaType
        }
    }
}
