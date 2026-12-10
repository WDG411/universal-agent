package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * 全双工二进制 WebSocket 语音传输层（对接 WS /api/voice/ws，实现 [VoiceTransport]）：
 * - 通话期间复用单条长连接，边说话边推送 20ms PCM 二进制帧；
 * - 协商开启 stream_pcm=true，服务端边合成边下推 24kHz 原始 PCM 分片（零整句等待与零 Base64 开销）；
 * - 支持通话中免断线热更新音色、知识库与 client_tts 协商状态；
 * - 支持毫秒级同连接 interrupt 打断、turn_id 串帧过滤、401/403/4401 令牌续期重连与网络断线指数退避重连。
 */
class WsVoiceTransport(
    private val transport: AuthorizedHttpTransport,
    private val clientTtsEnabled: (AppPreferences) -> Boolean = { false },
) : VoiceTransport {
    companion object {
        private const val MAX_RECONNECT_ATTEMPTS = 3
        private const val INITIAL_RECONNECT_DELAY_MS = 1_000L
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val retriedAuth = AtomicBoolean(false)
    private val closedByUser = AtomicBoolean(true)
    private val reconnectAttempts = AtomicInteger(0)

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
    private var activeTurnId: String? = null

    @Volatile
    private var suppressStaleUntilNextTurn: Boolean = false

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
        activeTurnId = null
        pendingAudioTurnId = null
        suppressStaleUntilNextTurn = false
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

    private fun shouldDropForTurn(incomingTurnId: String?): Boolean {
        if (suppressStaleUntilNextTurn) return true
        val current = activeTurnId
        if (current != null && !incomingTurnId.isNullOrBlank() && incomingTurnId != current) {
            return true
        }
        return false
    }

    private fun openSocket(threadId: String, prefs: AppPreferences) {
        val req = transport.buildVoiceWebSocketRequest()
        webSocket = transport.streamClient.newWebSocket(
            req,
            object : WebSocketListener() {
                override fun onOpen(ws: WebSocket, response: Response) {
                    if (ws !== webSocket) {
                        ws.close(1000, "stale")
                        return
                    }
                    isOpen = true
                    retriedAuth.set(false)
                    reconnectAttempts.set(0)
                    sendSessionStart(ws, threadId, lastPrefs ?: prefs)
                    eventCallback?.invoke(VoiceTransportEvent.Connected)
                }

                override fun onMessage(ws: WebSocket, text: String) {
                    if (ws !== webSocket) return
                    val obj = runCatching { transport.json.decodeFromString<JsonObject>(text) }.getOrNull() ?: return
                    val type = obj["type"]?.jsonPrimitive?.contentOrNull
                    val incomingTurnId = obj["turn_id"]?.jsonPrimitive?.contentOrNull

                    if (type == "turn_start" || type == "session_ready") {
                        if (!incomingTurnId.isNullOrBlank()) {
                            activeTurnId = incomingTurnId
                            suppressStaleUntilNextTurn = false
                        }
                        return
                    }

                    if (shouldDropForTurn(incomingTurnId)) return
                    if (activeTurnId == null && !incomingTurnId.isNullOrBlank()) {
                        activeTurnId = incomingTurnId
                    }

                    when (type) {
                        "transcript" -> {
                            val t = obj["text"]?.jsonPrimitive?.contentOrNull.orEmpty()
                            if (t.isNotBlank()) eventCallback?.invoke(VoiceTransportEvent.Transcript(t))
                        }
                        "token" -> {
                            val c = obj["content"]?.jsonPrimitive?.contentOrNull.orEmpty()
                            if (c.isNotEmpty()) eventCallback?.invoke(VoiceTransportEvent.AssistantToken(c))
                        }
                        "audio_meta" -> {
                            pendingAudioSeq = obj["seq"]?.jsonPrimitive?.intOrNull ?: 0
                            pendingAudioMediaType = obj["media_type"]?.jsonPrimitive?.contentOrNull ?: "audio/mpeg"
                            pendingAudioTurnId = incomingTurnId
                        }
                        "audio_abort" -> eventCallback?.invoke(VoiceTransportEvent.AudioAbort)
                        "error" -> {
                            val msg = obj["message"]?.jsonPrimitive?.contentOrNull ?: "语音处理失败"
                            eventCallback?.invoke(VoiceTransportEvent.Error(msg))
                        }
                        "done" -> {
                            if (incomingTurnId == null || incomingTurnId == activeTurnId) {
                                activeTurnId = null
                            }
                            eventCallback?.invoke(VoiceTransportEvent.Done)
                        }
                    }
                }

                override fun onMessage(ws: WebSocket, bytes: ByteString) {
                    if (ws !== webSocket) return
                    if (shouldDropForTurn(pendingAudioTurnId)) return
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
                    if (ws !== webSocket) return
                    isOpen = false
                    ws.close(1000, null)
                    if (closedByUser.get()) return
                    if (code == 4401 || code == 1008) {
                        handleAuthFailure(ws)
                    } else if (code != 1000 && code != 1001) {
                        scheduleReconnect(ws, "语音通道意外断开（code $code）")
                    }
                }

                override fun onFailure(ws: WebSocket, t: Throwable, response: Response?) {
                    if (ws !== webSocket) return
                    isOpen = false
                    if (closedByUser.get()) return
                    val code = response?.code
                    if (code == 401 || code == 403) {
                        handleAuthFailure(ws)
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
                    scheduleReconnect(ws, detail)
                }
            },
        )
    }

    private fun scheduleReconnect(failedWs: WebSocket, errorDetail: String) {
        val attempt = reconnectAttempts.incrementAndGet()
        if (attempt > MAX_RECONNECT_ATTEMPTS) {
            eventCallback?.invoke(VoiceTransportEvent.Error(errorDetail))
            eventCallback?.invoke(VoiceTransportEvent.Done)
            return
        }
        val backoffMs = INITIAL_RECONNECT_DELAY_MS shl (attempt - 1)
        scope.launch {
            delay(backoffMs)
            if (closedByUser.get() || webSocket !== failedWs) return@launch
            val tid = lastThreadId
            val p = lastPrefs
            if (tid != null && p != null) {
                openSocket(tid, p)
            }
        }
    }

    private fun handleAuthFailure(failedWs: WebSocket) {
        if (retriedAuth.compareAndSet(false, true)) {
            scope.launch {
                val refreshed = transport.refreshSessionBlocking()
                if (closedByUser.get() || webSocket !== failedWs) return@launch
                val tid = lastThreadId
                val p = lastPrefs
                if (refreshed && tid != null && p != null) {
                    openSocket(tid, p)
                } else {
                    transport.notifySessionExpired()
                    eventCallback?.invoke(VoiceTransportEvent.Error("登录状态已过期，请重新登录"))
                    eventCallback?.invoke(VoiceTransportEvent.Done)
                }
            }
            return
        }
        transport.notifySessionExpired()
        eventCallback?.invoke(VoiceTransportEvent.Error("登录状态已过期，请重新登录"))
        eventCallback?.invoke(VoiceTransportEvent.Done)
    }

    private fun sendSessionStart(ws: WebSocket, threadId: String, prefs: AppPreferences) {
        val payload = buildJsonObject {
            put("type", JsonPrimitive("session_start"))
            put("thread_id", JsonPrimitive(threadId))
            put("asr_model_id", JsonPrimitive(prefs.selectedAsrId))
            if (prefs.selectedVoiceIsSystem) {
                put("system_model_id", JsonPrimitive(prefs.selectedVoiceId))
                put("voice_id", JsonNull)
            } else {
                put("voice_id", JsonPrimitive(prefs.selectedVoiceId))
                put("system_model_id", JsonNull)
            }
            put("speed", JsonPrimitive(prefs.speechSpeed))
            put("stream_pcm", JsonPrimitive(true))
            put("client_tts", JsonPrimitive(clientTtsEnabled(prefs)))
            put(
                "kb_ids",
                buildJsonArray {
                    prefs.mountedKbIds.forEach { add(JsonPrimitive(it)) }
                },
            )
            if (prefs.selectedModels.isNotEmpty()) {
                put(
                    "models",
                    buildJsonObject {
                        prefs.selectedModels.forEach { (role, modelId) ->
                            put(role, JsonPrimitive(modelId))
                        }
                    },
                )
            }
        }
        ws.send(payload.toString())
    }

    override fun sendPcmFrame(pcmBytes: ByteArray) {
        if (!isOpen || pcmBytes.isEmpty()) return
        webSocket?.send(pcmBytes.toByteString(0, pcmBytes.size))
    }

    override fun commitSpeech() {
        if (!isOpen) return
        activeTurnId = null
        pendingAudioTurnId = null
        suppressStaleUntilNextTurn = false
        webSocket?.send("""{"type":"speech_end"}""")
    }

    override fun sendTextTurn(text: String) {
        if (!isOpen || text.isBlank()) return
        activeTurnId = null
        pendingAudioTurnId = null
        suppressStaleUntilNextTurn = false
        val payload = buildJsonObject {
            put("type", JsonPrimitive("text_turn"))
            put("text", JsonPrimitive(text))
        }
        webSocket?.send(payload.toString())
    }

    override fun sendInterrupt() {
        activeTurnId = null
        pendingAudioTurnId = null
        suppressStaleUntilNextTurn = true
        if (!isOpen) return
        webSocket?.send("""{"type":"interrupt"}""")
    }

    override fun close() {
        closedByUser.set(true)
        scope.coroutineContext.cancelChildren()
        isOpen = false
        retriedAuth.set(false)
        reconnectAttempts.set(0)
        activeTurnId = null
        pendingAudioTurnId = null
        suppressStaleUntilNextTurn = false
        val ws = webSocket
        webSocket = null
        eventCallback = null
        ws?.close(1000, "hangup")
    }
}
