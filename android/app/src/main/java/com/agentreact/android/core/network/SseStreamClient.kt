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
 * 单条已解析的 SSE 帧（以空行定界，支持多行 data: 拼接）。
 */
data class SseFrame(
    val event: String,
    val data: String,
)

/**
 * 统一 SSE 流客户端：
 * - 收口 `event:` / `data:` 帧解析、多行 data 拼接、协程取消绑定与指数退避断线重连；
 * - 供聊天流式接口（/chat/stream、/chat/resume）、异步合规流（/chat/events）与版本发布流（/app/android-release/events）复用。
 */
class SseStreamClient(
    private val transport: AuthorizedHttpTransport,
) {
    /**
     * 消费一次性 SSE 响应流（不自动重连），异常向外抛出；取消协程时自动取消底层 OkHttp Call。
     */
    fun streamOnce(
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
                buildRequest = buildRequest,
            ).use { resp ->
                if (!resp.isSuccessful) {
                    val raw = resp.body?.string().orEmpty().take(240)
                    throw IOException("HTTP ${resp.code}: $raw")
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
     * 长期订阅 SSE 事件流，支持指数退避自动重连；连接成功建立后自动重置退避窗口。
     */
    fun subscribeWithBackoff(
        initialBackoffMs: Long = 2_000L,
        maxBackoffMs: Long = 30_000L,
        buildRequest: () -> Request,
    ): Flow<SseFrame> = flow {
        var backoffMs = initialBackoffMs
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
                    buildRequest = buildRequest,
                ).use { resp ->
                    if (!resp.isSuccessful) {
                        throw IOException("HTTP ${resp.code}")
                    }
                    backoffMs = initialBackoffMs
                    val source = resp.body?.source() ?: return@use
                    readSseFrames(source) { frame ->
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
                delay(backoffMs)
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
        onFrame: suspend (SseFrame) -> Unit,
    ) {
        var eventType = ""
        val dataLines = StringBuilder()

        while (currentCoroutineContext().isActive && !source.exhausted()) {
            val line = source.readUtf8Line() ?: break
            when {
                line.startsWith(":") -> {
                    // SSE 注释/心跳帧，忽略
                }
                line.startsWith("event:") -> {
                    eventType = line.removePrefix("event:").trim()
                }
                line.startsWith("data:") -> {
                    val value = line.removePrefix("data:").let {
                        if (it.startsWith(" ")) it.substring(1) else it
                    }
                    if (dataLines.isNotEmpty()) dataLines.append('\n')
                    dataLines.append(value)
                }
                line.isBlank() -> {
                    if (dataLines.isNotEmpty()) {
                        onFrame(SseFrame(event = eventType.ifBlank { "message" }, data = dataLines.toString()))
                    }
                    eventType = ""
                    dataLines.setLength(0)
                }
            }
        }
        if (currentCoroutineContext().isActive && dataLines.isNotEmpty()) {
            onFrame(SseFrame(event = eventType.ifBlank { "message" }, data = dataLines.toString()))
        }
    }
}
