package com.agentreact.android.voice

import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceBargeInResponse
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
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

/**
 * 全双工二进制 WebSocket 语音传输层（对接 WS /api/voice/ws）：
 * - 通话期间复用单条长连接，边说话边推送 20ms PCM 二进制帧；
 * - 服务端首句逗号快切并直接下推原始音频二进制帧（无 Base64 开销）；
 * - 支持毫秒级同连接 interrupt 打断。
 */
class WsVoiceTransport(
    private val api: AgentApiClient,
) : VoiceTransport {

    override val transportLabel: String = "WebSocket 全双工"

    @Volatile
    private var webSocket: WebSocket? = null

    @Volatile
    private var isOpen: Boolean = false

    @Volatile
    private var pendingAudioSeq: Int = 0

    @Volatile
    private var pendingAudioMediaType: String = "audio/mpeg"

    private var eventCallback: ((VoiceTransportEvent) -> Unit)? = null
    private var lastThreadId: String? = null
    private var lastPrefs: AppPreferences? = null
    private var retriedAuth = false

    fun connect(
        threadId: String,
        prefs: AppPreferences,
        onEvent: (VoiceTransportEvent) -> Unit,
    ) {
        close()
        lastThreadId = threadId
        lastPrefs = prefs
        eventCallback = onEvent
        retriedAuth = false
        openSocket(threadId, prefs)
    }

    private fun openSocket(threadId: String, prefs: AppPreferences) {
        val req = api.buildVoiceWebSocketRequest()
        webSocket = api.httpClient.newWebSocket(
            req,
            object : WebSocketListener() {
                override fun onOpen(ws: WebSocket, response: Response) {
                    isOpen = true
                    sendSessionStart(ws, threadId, prefs)
                }

                override fun onMessage(ws: WebSocket, text: String) {
                    val obj = runCatching { api.json.decodeFromString<JsonObject>(text) }.getOrNull() ?: return
                    when (obj["type"]?.jsonPrimitive?.contentOrNull) {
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
                        }
                        "audio_abort" -> eventCallback?.invoke(VoiceTransportEvent.AudioAbort)
                        "error" -> {
                            val msg = obj["message"]?.jsonPrimitive?.contentOrNull ?: "WebSocket 语音处理失败"
                            eventCallback?.invoke(VoiceTransportEvent.Error(msg))
                        }
                        "done" -> eventCallback?.invoke(VoiceTransportEvent.Done)
                    }
                }

                override fun onMessage(ws: WebSocket, bytes: ByteString) {
                    val raw = bytes.toByteArray()
                    if (raw.isNotEmpty()) {
                        eventCallback?.invoke(
                            VoiceTransportEvent.AudioChunk(
                                seq = pendingAudioSeq,
                                mediaType = pendingAudioMediaType,
                                bytes = raw,
                            ),
                        )
                    }
                }

                override fun onClosed(ws: WebSocket, code: Int, reason: String) {
                    isOpen = false
                    if (code == 4401) {
                        handleUnauthorizedReconnect()
                    }
                }

                override fun onFailure(ws: WebSocket, t: Throwable, response: Response?) {
                    isOpen = false
                    val code = response?.code
                    if (code == 401) {
                        handleUnauthorizedReconnect()
                        return
                    }
                    val hint = when (code) {
                        404, 400, 426 -> "服务端尚未开启 /api/voice/ws（HTTP $code），可先在设置切换 HTTP/2 SSE 或部署当前分支后端"
                        else -> "WebSocket 连接中断：${t.message ?: "请检查网络"}"
                    }
                    eventCallback?.invoke(VoiceTransportEvent.Error(hint))
                    eventCallback?.invoke(VoiceTransportEvent.Done)
                }
            },
        )
    }

    private fun handleUnauthorizedReconnect() {
        if (!retriedAuth) {
            retriedAuth = true
            val refreshed = api.refreshSessionBlocking()
            val tid = lastThreadId
            val p = lastPrefs
            if (refreshed && tid != null && p != null) {
                openSocket(tid, p)
                return
            }
        }
        api.notifySessionExpired()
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
            } else {
                put("voice_id", JsonPrimitive(prefs.selectedVoiceId))
            }
            put("speed", JsonPrimitive(prefs.speechSpeed))
            put(
                "kb_ids",
                buildJsonArray {
                    prefs.mountedKbIds.forEach { add(JsonPrimitive(it)) }
                },
            )
        }
        ws.send(payload.toString())
    }

    fun sendPcmFrame(pcmBytes: ByteArray) {
        if (!isOpen || pcmBytes.isEmpty()) return
        webSocket?.send(pcmBytes.toByteString(0, pcmBytes.size))
    }

    fun commitSpeech() {
        if (!isOpen) return
        webSocket?.send("""{"type":"speech_end"}""")
    }

    fun sendTextTurn(text: String) {
        if (!isOpen || text.isBlank()) return
        val payload = buildJsonObject {
            put("type", JsonPrimitive("text_turn"))
            put("text", JsonPrimitive(text))
        }
        webSocket?.send(payload.toString())
    }

    fun sendInterrupt() {
        if (!isOpen) return
        webSocket?.send("""{"type":"interrupt"}""")
    }

    fun close() {
        isOpen = false
        webSocket?.close(1000, "hangup")
        webSocket = null
        eventCallback = null
    }

    override fun streamTurn(request: VoiceTurnRequest): Flow<VoiceTransportEvent> = emptyFlow()

    override suspend fun evaluateBargeIn(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse {
        return api.evaluateBargeIn(asrModelId, wavBytes, speakingContext)
    }

    override fun cancelActiveTurn() {
        sendInterrupt()
    }
}
