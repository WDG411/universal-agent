package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.RefreshResult
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

/**
 * 全双工二进制 WebSocket 语音传输层（对接 WS /api/voice/ws，实现 [VoiceTransport]）：
 * - 通话期间复用单条长连接，边说话边推送 20ms PCM 二进制帧；
 * - 协商开启 stream_pcm=true，服务端边合成边下推 24kHz 原始 PCM 分片（零整句等待与零 Base64 开销）；
 * - 支持通话中免断线热更新音色、知识库与 client_tts 协商状态；
 * - 使用 [connectionGen] 代际号消除 OkHttp 快回调导致的新连接误判 stale 竞态；
 * - 复用 [VoiceSignalingCodec] 与 [VoiceTurnGate] 完成 JSON 信令编解码与 turn_id 串帧门控。
 */
class WsVoiceTransport(
    private val transport: AuthorizedHttpTransport,
    private val clientTtsEnabled: (AppPreferences) -> Boolean = { false },
) : VoiceTransport {
    companion object {
        private const val MAX_RECONNECT_ATTEMPTS = 3
        private const val INITIAL_RECONNECT_DELAY_MS = 1_000L
        private const val CODE_SESSION_REVOKED = "SESSION_REVOKED"
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val retriedAuth = AtomicBoolean(false)
    private val closedByUser = AtomicBoolean(true)
    private val reconnectAttempts = AtomicInteger(0)
    private val connectionGen = AtomicLong(0L)
    private val turnGate = VoiceTurnGate()

    @Volatile
    private var webSocket: WebSocket? = null

    @Volatile
    private var isOpen: Boolean = false

    @Volatile
    private var pendingAudioSeq: Int = 0

    @Volatile
    private var pendingAudioMediaType: String = "audio/mpeg"

    @Volatile
    private var pendingAudioTurnId: String? = null

    @Volatile
    private var eventCallback: ((VoiceTransportEvent) -> Unit)? = null

    @Volatile
    private var lastThreadId: String? = null

    @Volatile
    private var lastPrefs: AppPreferences? = null

    override fun connect(
        threadId: String,
        prefs: AppPreferences,
        onEvent: (VoiceTransportEvent) -> Unit,
    ) {
        close()
        closedByUser.set(false)
        lastThreadId = threadId
        lastPrefs = prefs
        eventCallback = onEvent
        retriedAuth.set(false)
        reconnectAttempts.set(0)
        turnGate.reset()
        pendingAudioTurnId = null
        openSocket(threadId, prefs)
    }

    override fun updateSessionConfig(prefs: AppPreferences) {
        lastPrefs = prefs
        val ws = webSocket
        val tid = lastThreadId
        if (isOpen && ws != null && !tid.isNullOrBlank()) {
            sendSessionStart(ws, tid, prefs)
        }
    }

    private fun openSocket(threadId: String, prefs: AppPreferences) {
        val req = transport.buildVoiceWebSocketRequest()
        val gen = connectionGen.incrementAndGet()
        val createdWs = transport.streamClient.newWebSocket(
            req,
            object : WebSocketListener() {
                override fun onOpen(ws: WebSocket, response: Response) {
                    if (connectionGen.get() != gen) {
                        ws.close(1000, "stale")
                        return
                    }
                    webSocket = ws
                    isOpen = true
                    retriedAuth.set(false)
                    reconnectAttempts.set(0)
                    sendSessionStart(ws, threadId, lastPrefs ?: prefs)
                    eventCallback?.invoke(VoiceTransportEvent.Connected)
                }

                override fun onMessage(ws: WebSocket, text: String) {
                    if (connectionGen.get() != gen) return
                    val msg = VoiceSignalingCodec.decodeDownstream(
                        rawJson = text,
                        json = transport.json,
                        defaultErrorMessage = "语音处理失败",
                    ) ?: return

                    if (msg is VoiceSignalingMessage.TurnStart) {
                        turnGate.onTurnStart(msg.turnId)
                        return
                    }

                    // 无 turn_id 的全局错误（以及 SESSION_REVOKED）绕过 turnGate 门控，避免打断后被静默吞掉
                    if (msg is VoiceSignalingMessage.Error && (msg.code == CODE_SESSION_REVOKED || msg.turnId.isNullOrBlank())) {
                        handleSignalingError(msg)
                        return
                    }

                    if (!turnGate.acceptIncoming(msg.turnId)) return

                    when (msg) {
                        is VoiceSignalingMessage.Transcript -> {
                            if (msg.text.isNotBlank()) {
                                eventCallback?.invoke(VoiceTransportEvent.Transcript(msg.text))
                            }
                        }
                        is VoiceSignalingMessage.Token -> {
                            if (msg.content.isNotEmpty()) {
                                eventCallback?.invoke(VoiceTransportEvent.AssistantToken(msg.content))
                            }
                        }
                        is VoiceSignalingMessage.AudioMeta -> {
                            pendingAudioSeq = msg.seq
                            pendingAudioMediaType = msg.mediaType
                            pendingAudioTurnId = msg.turnId
                        }
                        is VoiceSignalingMessage.AudioAbort -> {
                            eventCallback?.invoke(VoiceTransportEvent.AudioAbort)
                        }
                        is VoiceSignalingMessage.Error -> {
                            handleSignalingError(msg)
                        }
                        is VoiceSignalingMessage.Done -> {
                            turnGate.onDone(msg.turnId)
                            eventCallback?.invoke(VoiceTransportEvent.Done)
                        }
                        is VoiceSignalingMessage.VadState,
                        is VoiceSignalingMessage.TurnStart,
                        -> Unit
                    }
                }

                override fun onMessage(ws: WebSocket, bytes: ByteString) {
                    if (connectionGen.get() != gen) return
                    if (turnGate.shouldDrop(pendingAudioTurnId)) return
                    val raw = bytes.toByteArray()
                    if (raw.isNotEmpty()) {
                        eventCallback?.invoke(
                            VoiceTransportEvent.AudioChunk(
                                seq = pendingAudioSeq,
                                bytes = raw,
                                mediaType = pendingAudioMediaType,
                            ),
                        )
                    }
                }

                override fun onClosing(ws: WebSocket, code: Int, reason: String) {
                    if (connectionGen.get() != gen) return
                    isOpen = false
                    ws.close(1000, null)
                    if (closedByUser.get()) return
                    if (code == 4401 || code == 1008) {
                        handleAuthFailure(gen)
                    } else if (code != 1000 && code != 1001) {
                        scheduleReconnect(gen, "语音通道意外断开（code $code）")
                    }
                }

                override fun onFailure(ws: WebSocket, t: Throwable, response: Response?) {
                    if (connectionGen.get() != gen) return
                    isOpen = false
                    if (closedByUser.get()) return
                    val code = response?.code
                    if (code == 401 || code == 403) {
                        handleAuthFailure(gen)
                        return
                    }
                    if (code == 404) {
                        eventCallback?.invoke(
                            VoiceTransportEvent.Error("语音通道连接失败（HTTP 404），请确认服务端已部署最新 /api/voice/ws"),
                        )
                        eventCallback?.invoke(VoiceTransportEvent.Done)
                        return
                    }
                    val detail = when (code) {
                        null -> t.message ?: "语音通道连接失败"
                        else -> "语音通道连接失败（HTTP $code）"
                    }
                    scheduleReconnect(gen, detail)
                }
            },
        )
        if (connectionGen.get() == gen) {
            webSocket = createdWs
        } else {
            createdWs.close(1000, "stale")
        }
    }

    private fun handleSignalingError(msg: VoiceSignalingMessage.Error) {
        if (msg.code == CODE_SESSION_REVOKED) {
            val callback = eventCallback
            close()
            transport.notifySessionExpired()
            callback?.invoke(VoiceTransportEvent.Error(msg.message))
            callback?.invoke(VoiceTransportEvent.Done)
        } else {
            eventCallback?.invoke(VoiceTransportEvent.Error(msg.message))
        }
    }

    private fun scheduleReconnect(failedGen: Long, errorDetail: String) {
        val attempt = reconnectAttempts.incrementAndGet()
        if (attempt > MAX_RECONNECT_ATTEMPTS) {
            eventCallback?.invoke(VoiceTransportEvent.Error(errorDetail))
            eventCallback?.invoke(VoiceTransportEvent.Done)
            return
        }
        val backoffMs = INITIAL_RECONNECT_DELAY_MS shl (attempt - 1)
        scope.launch {
            delay(backoffMs)
            if (closedByUser.get() || connectionGen.get() != failedGen) return@launch
            val tid = lastThreadId
            val p = lastPrefs
            if (tid != null && p != null) {
                openSocket(tid, p)
            }
        }
    }

    private fun handleAuthFailure(failedGen: Long) {
        if (retriedAuth.compareAndSet(false, true)) {
            scope.launch {
                val refreshResult = transport.refreshSessionBlocking()
                if (closedByUser.get() || connectionGen.get() != failedGen) return@launch
                val tid = lastThreadId
                val p = lastPrefs
                when (refreshResult) {
                    RefreshResult.Refreshed -> {
                        if (tid != null && p != null) {
                            openSocket(tid, p)
                        } else {
                            eventCallback?.invoke(VoiceTransportEvent.Error("会话状态异常，请重新发起通话"))
                            eventCallback?.invoke(VoiceTransportEvent.Done)
                        }
                    }
                    RefreshResult.Unauthorized -> {
                        transport.notifySessionExpired()
                        eventCallback?.invoke(VoiceTransportEvent.Error("登录状态已过期，请重新登录"))
                        eventCallback?.invoke(VoiceTransportEvent.Done)
                    }
                    RefreshResult.NetworkError -> {
                        eventCallback?.invoke(VoiceTransportEvent.Error("网络波动，暂时无法刷新登录状态"))
                        eventCallback?.invoke(VoiceTransportEvent.Done)
                    }
                }
            }
            return
        }
        transport.notifySessionExpired()
        eventCallback?.invoke(VoiceTransportEvent.Error("登录状态已过期，请重新登录"))
        eventCallback?.invoke(VoiceTransportEvent.Done)
    }

    private fun sendSessionStart(ws: WebSocket, threadId: String, prefs: AppPreferences) {
        val payload = VoiceSignalingCodec.encodeSessionStart(
            threadId = threadId,
            prefs = prefs,
            clientTts = clientTtsEnabled(prefs),
            streamPcm = true,
        )
        ws.send(payload.toString())
    }

    override fun sendPcmFrame(pcmBytes: ByteArray) {
        if (!isOpen || pcmBytes.isEmpty()) return
        webSocket?.send(pcmBytes.toByteString(0, pcmBytes.size))
    }

    override fun commitSpeech() {
        if (!isOpen) return
        turnGate.beginNewTurn()
        pendingAudioTurnId = null
        webSocket?.send(VoiceSignalingCodec.encodeSpeechEnd().toString())
    }

    override fun sendTextTurn(text: String) {
        if (!isOpen || text.isBlank()) return
        turnGate.beginNewTurn()
        pendingAudioTurnId = null
        webSocket?.send(VoiceSignalingCodec.encodeTextTurn(text).toString())
    }

    override fun sendInterrupt() {
        turnGate.interrupt()
        pendingAudioTurnId = null
        if (!isOpen) return
        webSocket?.send(VoiceSignalingCodec.encodeInterrupt().toString())
    }

    override fun close() {
        closedByUser.set(true)
        connectionGen.incrementAndGet()
        scope.coroutineContext.cancelChildren()
        isOpen = false
        retriedAuth.set(false)
        reconnectAttempts.set(0)
        turnGate.reset()
        pendingAudioTurnId = null
        val ws = webSocket
        webSocket = null
        eventCallback = null
        ws?.close(1000, "hangup")
    }
}
