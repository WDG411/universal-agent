package com.agentreact.android.core.network

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.Request
import okio.BufferedSource
import java.io.IOException

/**
 * 单条已解析的 SSE 帧（以空行定界，支持 `id:`、`event:`、`retry:` 与多行 `data:` 拼接）。
 */
data class SseFrame(
    val event: String,
    val data: String,
    val id: String? = null,
    val retryMs: Long? = null,
)

/**
 * 不可重试的 SSE HTTP 状态异常（如 400/401/403/404/422）。
 */
class SseHttpException(
    val statusCode: Int,
    message: String,
) : IOException(message)

/**
 * 统一 SSE 流客户端：
 * - 收口 `id:` / `event:` / `data:` / `retry:` 帧解析、多行 data 拼接、协程取消绑定与指数退避断线重连；
 * - 记录服务端下发的 `id:` 字段并在断线重连时自动附带 `Last-Event-ID` 请求头，支持 Redis Streams 不丢帧续传；
 * - 供聊天流式接口（/chat/stream、/chat/resume）、异步合规流（/chat/events）与版本发布流（/app/android-release/events）复用。
 */
class SseStreamClient(
    private val transport: AuthorizedHttpTransport,
) {
    companion object {
        const val HEADER_LAST_EVENT_ID = "Last-Event-ID"

        private fun isRetryableHttpStatus(code: Int): Boolean =
            code == 408 || code == 429 || code >= 500

        private fun Request.withLastEventIdIfMissing(lastEventId: String?): Request {
            if (lastEventId.isNullOrBlank()) return this
            if (!header(HEADER_LAST_EVENT_ID).isNullOrBlank()) return this
            return newBuilder()
                .header(HEADER_LAST_EVENT_ID, lastEventId)
                .build()
        }
    }

    /**
     * 消费一次性 SSE 响应流（不自动重连），异常向外抛出；取消协程时自动取消底层 OkHttp Call。
     */
    fun streamOnce(
        lastEventId: String? = null,
        onCallCreated: ((Call) -> Unit)? = null,
        buildRequest: () -> Request,
    ): Flow<SseFrame> = flow {
        var activeCall: Call? = null
        val cancelHandle = currentCoroutineContext().job.invokeOnCompletion {
            activeCall?.cancel()
        }
        try {
            transport.executeAuthorized(
                onCallCreated = { call ->
                    activeCall = call
                    onCallCreated?.invoke(call)
                },
                streaming = true,
                buildRequest = { buildRequest().withLastEventIdIfMissing(lastEventId) },
            ).use { resp ->
                if (!resp.isSuccessful) {
                    val raw = resp.body?.string().orEmpty().take(240)
                    throw SseHttpException(resp.code, "HTTP ${resp.code}: $raw")
                }
                val source = resp.body?.source() ?: throw IOException("空响应流")
                readSseFrames(source) { frame ->
                    emit(frame)
                }
            }
        } finally {
            cancelHandle.dispose()
            activeCall = null
        }
    }.flowOn(Dispatchers.IO)

    /**
     * 可断线续传的有限 SSE 流（适用于 `/chat/stream` 与 `/chat/resume`）：
     * - 记录每条帧携带的 `id:`，发生网络抖动或 408/429/5xx 时按退避窗口重连并自动附带 `Last-Event-ID`；
     * - 流正常 EOF 后立即结束；遇到不可重试的 4xx 状态或超过 [maxRetries] 时抛出异常。
     */
    fun streamResumable(
        initialLastEventId: String? = null,
        maxRetries: Int = 3,
        initialBackoffMs: Long = 300L,
        maxBackoffMs: Long = 5_000L,
        onCallCreated: ((Call) -> Unit)? = null,
        onReconnect: ((attempt: Int, lastEventId: String?, delayMs: Long) -> Unit)? = null,
        buildRequest: () -> Request,
    ): Flow<SseFrame> = flow {
        var lastEventId: String? = initialLastEventId
        var retryOverrideMs: Long? = null
        var attempt = 0

        while (currentCoroutineContext().isActive) {
            var activeCall: Call? = null
            val cancelHandle = currentCoroutineContext().job.invokeOnCompletion {
                activeCall?.cancel()
            }
            try {
                transport.executeAuthorized(
                    onCallCreated = { call ->
                        activeCall = call
                        onCallCreated?.invoke(call)
                    },
                    streaming = true,
                    buildRequest = { buildRequest().withLastEventIdIfMissing(lastEventId) },
                ).use { resp ->
                    if (!resp.isSuccessful) {
                        val raw = resp.body?.string().orEmpty().take(240)
                        if (!isRetryableHttpStatus(resp.code)) {
                            throw SseHttpException(resp.code, "HTTP ${resp.code}: $raw")
                        }
                        throw IOException("HTTP ${resp.code}: $raw")
                    }
                    attempt = 0
                    val source = resp.body?.source() ?: throw IOException("空响应流")
                    readSseFrames(
                        source = source,
                        onEventId = { id -> lastEventId = id },
                        onRetryMs = { retryMs -> retryOverrideMs = retryMs },
                    ) { frame ->
                        emit(frame)
                    }
                }
                return@flow
            } catch (ce: CancellationException) {
                activeCall?.cancel()
                throw ce
            } catch (nonRetryable: SseHttpException) {
                throw nonRetryable
            } catch (err: IOException) {
                if (!currentCoroutineContext().isActive) throw err
                attempt += 1
                if (attempt > maxRetries) {
                    throw err
                }
                val delayMs = retryOverrideMs ?: computeBackoffMs(attempt, initialBackoffMs, maxBackoffMs)
                onReconnect?.invoke(attempt, lastEventId, delayMs)
                delay(delayMs)
            } finally {
                cancelHandle.dispose()
                activeCall = null
            }
        }
    }.flowOn(Dispatchers.IO)

    /**
     * 长期订阅 SSE 事件流，支持指数退避自动重连并附带 `Last-Event-ID`；连接成功建立后自动重置退避窗口。
     */
    fun subscribeWithBackoff(
        initialBackoffMs: Long = 2_000L,
        maxBackoffMs: Long = 30_000L,
        initialLastEventId: String? = null,
        buildRequest: () -> Request,
    ): Flow<SseFrame> = flow {
        var backoffMs = initialBackoffMs
        var lastEventId: String? = initialLastEventId
        var retryOverrideMs: Long? = null

        while (currentCoroutineContext().isActive) {
            var activeCall: Call? = null
            val cancelHandle = currentCoroutineContext().job.invokeOnCompletion {
                activeCall?.cancel()
            }
            var shouldDelay = true
            try {
                transport.executeAuthorized(
                    onCallCreated = { activeCall = it },
                    streaming = true,
                    buildRequest = { buildRequest().withLastEventIdIfMissing(lastEventId) },
                ).use { resp ->
                    if (!resp.isSuccessful) {
                        throw IOException("HTTP ${resp.code}")
                    }
                    backoffMs = initialBackoffMs
                    val source = resp.body?.source() ?: return@use
                    readSseFrames(
                        source = source,
                        onEventId = { id -> lastEventId = id },
                        onRetryMs = { retryMs -> retryOverrideMs = retryMs },
                    ) { frame ->
                        emit(frame)
                    }
                }
            } catch (ce: CancellationException) {
                activeCall?.cancel()
                shouldDelay = false
                throw ce
            } catch (_: Exception) {
                if (!currentCoroutineContext().isActive) {
                    shouldDelay = false
                }
            } finally {
                cancelHandle.dispose()
                activeCall = null
            }
            if (shouldDelay && currentCoroutineContext().isActive) {
                val waitMs = retryOverrideMs ?: backoffMs
                delay(waitMs)
                backoffMs = (backoffMs * 2).coerceAtMost(maxBackoffMs)
            }
        }
    }.flowOn(Dispatchers.IO)

    /**
     * 回调式消费一次性 SSE 流（便于在需要直接暴露 Call 句柄的场景调用）。
     */
    suspend fun consumeOnce(
        onCallCreated: ((Call) -> Unit)? = null,
        buildRequest: () -> Request,
        onFrame: suspend (SseFrame) -> Unit,
    ) = withContext(Dispatchers.IO) {
        streamOnce(onCallCreated = onCallCreated, buildRequest = buildRequest).collect { frame ->
            onFrame(frame)
        }
    }

    internal suspend fun readSseFrames(
        source: BufferedSource,
        onEventId: ((String) -> Unit)? = null,
        onRetryMs: ((Long) -> Unit)? = null,
        onFrame: suspend (SseFrame) -> Unit,
    ) {
        var eventType = ""
        var eventId: String? = null
        var retryMs: Long? = null
        val dataLines = StringBuilder()

        while (currentCoroutineContext().isActive && !source.exhausted()) {
            val line = source.readUtf8Line() ?: break
            when {
                line.startsWith(":") -> {
                    // SSE 注释/心跳帧，忽略
                }
                line.startsWith("id:") -> {
                    val value = stripSingleLeadingSpace(line.removePrefix("id:"))
                    if (!value.contains('\u0000')) {
                        eventId = value
                        onEventId?.invoke(value)
                    }
                }
                line.startsWith("retry:") -> {
                    val parsed = stripSingleLeadingSpace(line.removePrefix("retry:")).toLongOrNull()
                    if (parsed != null && parsed >= 0L) {
                        retryMs = parsed
                        onRetryMs?.invoke(parsed)
                    }
                }
                line.startsWith("event:") -> {
                    eventType = line.removePrefix("event:").trim()
                }
                line.startsWith("data:") -> {
                    val value = stripSingleLeadingSpace(line.removePrefix("data:"))
                    if (dataLines.isNotEmpty()) dataLines.append('\n')
                    dataLines.append(value)
                }
                line.isBlank() -> {
                    if (dataLines.isNotEmpty()) {
                        onFrame(
                            SseFrame(
                                event = eventType.ifBlank { "message" },
                                data = dataLines.toString(),
                                id = eventId,
                                retryMs = retryMs,
                            ),
                        )
                    }
                    eventType = ""
                    eventId = null
                    retryMs = null
                    dataLines.setLength(0)
                }
            }
        }
        if (currentCoroutineContext().isActive && dataLines.isNotEmpty()) {
            onFrame(
                SseFrame(
                    event = eventType.ifBlank { "message" },
                    data = dataLines.toString(),
                    id = eventId,
                    retryMs = retryMs,
                ),
            )
        }
    }

    private fun stripSingleLeadingSpace(raw: String): String =
        if (raw.startsWith(" ")) raw.substring(1) else raw

    private fun computeBackoffMs(attempt: Int, initialBackoffMs: Long, maxBackoffMs: Long): Long {
        val shift = (attempt - 1).coerceIn(0, 16)
        val scaled = initialBackoffMs * (1L shl shift)
        return scaled.coerceAtMost(maxBackoffMs)
    }
}
