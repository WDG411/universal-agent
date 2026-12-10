package com.agentreact.android.voice

import android.content.Context
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.VoiceWebRtcSessionRequest
import com.agentreact.android.core.network.VoiceWebRtcSessionResponse
import io.livekit.android.LiveKit
import io.livekit.android.events.RoomEvent
import io.livekit.android.events.collect
import io.livekit.android.room.Room
import io.livekit.android.room.track.DataPublishReliability
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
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
import kotlinx.serialization.json.jsonPrimitive
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 基于 LiveKit Android SDK（libwebrtc）的全双工实时语音传输层：
 * - 通过 `POST /api/voice/webrtc/session` 获取房间令牌并加入自托管 LiveKit SFU；
 * - 启用 libwebrtc 原生 3A（AEC3 回声消除 / NS 降噪 / AGC 自动增益）+ Opus 全双工音频轨；
 * - 通过可靠 DataChannel 复用与 `/api/voice/ws` 一致的 JSON 控制信令（`session_start` / `speech_start` / `speech_end` / `text_turn` / `interrupt`）。
 */
class LiveKitVoiceTransport(
    private val appContext: Context,
    private val transport: AuthorizedHttpTransport,
    private val clientTtsEnabled: (AppPreferences) -> Boolean = { false },
) : VoiceTransport {
    companion object {
        private const val SPEECH_END_SILENCE_MS = 750L
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val closedByUser = AtomicBoolean(true)

    @Volatile
    private var room: Room? = null

    @Volatile
    private var eventCallback: ((VoiceTransportEvent) -> Unit)? = null

    @Volatile
    private var lastThreadId: String? = null

    @Volatile
    private var lastPrefs: AppPreferences? = null

    @Volatile
    private var activeTurnId: String? = null

    @Volatile
    private var suppressStaleUntilNextTurn: Boolean = false

    @Volatile
    private var isMuted: Boolean = false

    @Volatile
    private var localSpeaking: Boolean = false

    @Volatile
    private var remoteSpeaking: Boolean = false

    private var connectJob: Job? = null
    private var eventsJob: Job? = null
    private var speechEndDebounceJob: Job? = null

    override fun prefersNativeAudio(prefs: AppPreferences): Boolean = true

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
        activeTurnId = null
        suppressStaleUntilNextTurn = false
        isMuted = false
        localSpeaking = false
        remoteSpeaking = false

        connectJob = scope.launch {
            try {
                val request = VoiceWebRtcSessionRequest(
                    threadId = threadId,
                    asrModelId = prefs.selectedAsrId,
                    voiceId = if (prefs.selectedVoiceIsSystem) null else prefs.selectedVoiceId,
                    systemModelId = if (prefs.selectedVoiceIsSystem) prefs.selectedVoiceId else null,
                    speed = prefs.speechSpeed,
                    kbIds = prefs.mountedKbIds.toList(),
                    models = prefs.selectedModels.filterValues { it.isNotBlank() },
                    clientTts = clientTtsEnabled(prefs),
                )
                val session = transport.postJson<VoiceWebRtcSessionRequest, VoiceWebRtcSessionResponse>(
                    path = "/voice/webrtc/session",
                    body = request,
                )
                if (closedByUser.get()) return@launch

                val lkRoom = LiveKit.create(appContext = appContext)
                room = lkRoom

                eventsJob = scope.launch {
                    lkRoom.events.collect { event ->
                        handleRoomEvent(lkRoom, event)
                    }
                }

                lkRoom.connect(url = session.url, token = session.token)
                if (closedByUser.get()) {
                    cleanupRoom(lkRoom)
                    return@launch
                }

                lkRoom.localParticipant.setMicrophoneEnabled(!isMuted)
                eventCallback?.invoke(
                    VoiceTransportEvent.TransportModeChanged(
                        label = "WebRTC",
                        managesNativeAudio = true,
                    ),
                )
                eventCallback?.invoke(VoiceTransportEvent.Connected)
            } catch (err: Exception) {
                if (closedByUser.get()) return@launch
                val msg = err.message?.takeIf { it.isNotBlank() } ?: "连接 LiveKit WebRTC 失败"
                cleanupRoom(room)
                room = null
                eventCallback?.invoke(VoiceTransportEvent.Error(msg))
                eventCallback?.invoke(VoiceTransportEvent.Done)
            }
        }
    }

    private fun handleRoomEvent(lkRoom: Room, event: RoomEvent) {
        if (lkRoom !== room || closedByUser.get()) return
        when (event) {
            is RoomEvent.DataReceived -> {
                val text = runCatching { event.data.toString(Charsets.UTF_8) }.getOrNull() ?: return
                handleDataJson(text)
            }
            is RoomEvent.ActiveSpeakersChanged -> {
                val localId = lkRoom.localParticipant.identity?.value
                val nowLocalSpeaking = !isMuted && event.speakers.any { it.identity?.value == localId }
                val nowRemoteSpeaking = event.speakers.any { it.identity?.value != localId }

                if (nowRemoteSpeaking != remoteSpeaking) {
                    remoteSpeaking = nowRemoteSpeaking
                    eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(nowRemoteSpeaking))
                }

                // 语音切分与打断已由服务端 420ms 实时 PCM VAD 直接驱动（零 SFU ActiveSpeakers 滞后），
                // 此处仅在未收到服务端 vad_state 时作为弱视觉辅助，不再延迟 750ms 补发 speech_end。
                if (nowLocalSpeaking && !localSpeaking) {
                    localSpeaking = true
                    eventCallback?.invoke(
                        VoiceTransportEvent.LocalAudioState(
                            speaking = true,
                            amplitude = 0.65f,
                        ),
                    )
                }
            }
            is RoomEvent.Disconnected -> {
                if (!closedByUser.get()) {
                    eventCallback?.invoke(VoiceTransportEvent.Error("LiveKit WebRTC 连接已断开"))
                    eventCallback?.invoke(VoiceTransportEvent.Done)
                }
            }
            else -> Unit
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

    private fun handleDataJson(text: String) {
        val obj = runCatching { transport.json.decodeFromString<JsonObject>(text) }.getOrNull() ?: return
        val type = obj["type"]?.jsonPrimitive?.contentOrNull
        val incomingTurnId = obj["turn_id"]?.jsonPrimitive?.contentOrNull

        if (type == "vad_state") {
            val speaking = obj["speaking"]?.jsonPrimitive?.contentOrNull?.toBooleanStrictOrNull() ?: false
            if (!isMuted || !speaking) {
                localSpeaking = speaking
                eventCallback?.invoke(
                    VoiceTransportEvent.LocalAudioState(
                        speaking = speaking,
                        amplitude = if (speaking) 0.65f else 0.0f,
                    ),
                )
            }
            return
        }

        if (type == "turn_start" || type == "session_ready") {
            if (!incomingTurnId.isNullOrBlank()) {
                activeTurnId = incomingTurnId
                suppressStaleUntilNextTurn = false
                if (localSpeaking) {
                    localSpeaking = false
                    eventCallback?.invoke(VoiceTransportEvent.LocalAudioState(speaking = false, amplitude = 0f))
                }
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
            "audio_abort" -> {
                remoteSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(false))
                eventCallback?.invoke(VoiceTransportEvent.AudioAbort)
            }
            "error" -> {
                val msg = obj["message"]?.jsonPrimitive?.contentOrNull ?: "服务端语音处理失败"
                eventCallback?.invoke(VoiceTransportEvent.Error(msg))
            }
            "done" -> {
                activeTurnId = null
                remoteSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(false))
                eventCallback?.invoke(VoiceTransportEvent.Done)
            }
        }
    }

    private fun publishJson(payload: JsonObject) {
        val currentRoom = room ?: return
        val bytes = payload.toString().toByteArray(Charsets.UTF_8)
        scope.launch {
            runCatching {
                currentRoom.localParticipant.publishData(
                    data = bytes,
                    reliability = DataPublishReliability.RELIABLE,
                )
            }
        }
    }

    override fun updateSessionConfig(prefs: AppPreferences) {
        lastPrefs = prefs
        val tid = lastThreadId ?: return
        val payload = buildJsonObject {
            put("type", JsonPrimitive("session_start"))
            put("thread_id", JsonPrimitive(tid))
            put("asr_model_id", JsonPrimitive(prefs.selectedAsrId))
            if (prefs.selectedVoiceIsSystem) {
                put("system_model_id", JsonPrimitive(prefs.selectedVoiceId))
                put("voice_id", JsonNull)
            } else {
                put("voice_id", JsonPrimitive(prefs.selectedVoiceId))
                put("system_model_id", JsonNull)
            }
            put("speed", JsonPrimitive(prefs.speechSpeed.toDouble()))
            put("kb_ids", buildJsonArray { prefs.mountedKbIds.forEach { add(JsonPrimitive(it)) } })
            put("models", buildJsonObject {
                prefs.selectedModels.forEach { (role, modelId) ->
                    if (modelId.isNotBlank()) put(role, JsonPrimitive(modelId))
                }
            })
            put("client_tts", JsonPrimitive(clientTtsEnabled(prefs)))
        }
        publishJson(payload)
    }

    override fun setMuted(muted: Boolean) {
        isMuted = muted
        if (muted) {
            speechEndDebounceJob?.cancel()
            localSpeaking = false
            eventCallback?.invoke(VoiceTransportEvent.LocalAudioState(speaking = false, amplitude = 0f))
        }
        val currentRoom = room ?: return
        scope.launch {
            runCatching { currentRoom.localParticipant.setMicrophoneEnabled(!muted) }
        }
    }

    override fun sendPcmFrame(pcmBytes: ByteArray) {
        // LiveKit 通过 libwebrtc 原生 Opus 音轨上行，无需通过 DataChannel 推送原始 PCM。
    }

    override fun commitSpeech() {
        suppressStaleUntilNextTurn = false
        publishJson(buildJsonObject { put("type", JsonPrimitive("speech_end")) })
    }

    override fun sendTextTurn(text: String) {
        val cleaned = text.trim()
        if (cleaned.isEmpty()) return
        suppressStaleUntilNextTurn = false
        publishJson(
            buildJsonObject {
                put("type", JsonPrimitive("text_turn"))
                put("text", JsonPrimitive(cleaned))
            },
        )
    }

    override fun sendInterrupt() {
        suppressStaleUntilNextTurn = true
        activeTurnId = null
        publishJson(buildJsonObject { put("type", JsonPrimitive("interrupt")) })
    }

    private fun cleanupRoom(target: Room?) {
        if (target == null) return
        runCatching { target.disconnect() }
        runCatching { target.release() }
    }

    override fun close() {
        closedByUser.set(true)
        connectJob?.cancel()
        connectJob = null
        eventsJob?.cancel()
        eventsJob = null
        speechEndDebounceJob?.cancel()
        speechEndDebounceJob = null
        scope.coroutineContext.cancelChildren()
        cleanupRoom(room)
        room = null
        eventCallback = null
        activeTurnId = null
        suppressStaleUntilNextTurn = false
        localSpeaking = false
        remoteSpeaking = false
    }
}
