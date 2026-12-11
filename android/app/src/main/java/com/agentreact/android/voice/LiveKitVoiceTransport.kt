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
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 基于 LiveKit Android SDK（libwebrtc）的全双工实时语音传输层：
 * - 通过 `POST /api/voice/webrtc/session` 获取房间令牌并加入自托管 LiveKit SFU；
 * - 启用 libwebrtc 原生 3A（AEC3 回声消除 / NS 降噪 / AGC 自动增益）+ Opus 全双工音频轨；
 * - 通过可靠 DataChannel 复用 [VoiceSignalingCodec] 与 [VoiceTurnGate]，与 `/api/voice/ws` 保持一致的信令协议与串帧门控。
 */
class LiveKitVoiceTransport(
    private val appContext: Context,
    private val transport: AuthorizedHttpTransport,
    private val clientTtsEnabled: (AppPreferences) -> Boolean = { false },
) : VoiceTransport {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val closedByUser = AtomicBoolean(true)
    private val turnGate = VoiceTurnGate()

    @Volatile
    private var room: Room? = null

    @Volatile
    private var eventCallback: ((VoiceTransportEvent) -> Unit)? = null

    @Volatile
    private var lastThreadId: String? = null

    @Volatile
    private var lastPrefs: AppPreferences? = null

    @Volatile
    private var isMuted: Boolean = false

    @Volatile
    private var localSpeaking: Boolean = false

    @Volatile
    private var remoteSpeaking: Boolean = false

    private var connectJob: Job? = null
    private var eventsJob: Job? = null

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
        turnGate.reset()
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
            } catch (err: CancellationException) {
                throw err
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
                // 此处仅在未收到服务端 vad_state 时作为弱视觉辅助。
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

    private fun handleDataJson(text: String) {
        val msg = VoiceSignalingCodec.decodeDownstream(
            rawJson = text,
            json = transport.json,
            defaultErrorMessage = "服务端语音处理失败",
        ) ?: return

        if (msg is VoiceSignalingMessage.VadState) {
            if (!isMuted || !msg.speaking) {
                localSpeaking = msg.speaking
                eventCallback?.invoke(
                    VoiceTransportEvent.LocalAudioState(
                        speaking = msg.speaking,
                        amplitude = if (msg.speaking) 0.65f else 0.0f,
                    ),
                )
            }
            return
        }

        if (msg is VoiceSignalingMessage.TurnStart) {
            if (turnGate.onTurnStart(msg.turnId) && localSpeaking) {
                localSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.LocalAudioState(speaking = false, amplitude = 0f))
            }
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
            is VoiceSignalingMessage.AudioAbort -> {
                remoteSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(false))
                eventCallback?.invoke(VoiceTransportEvent.AudioAbort)
            }
            is VoiceSignalingMessage.Error -> {
                eventCallback?.invoke(VoiceTransportEvent.Error(msg.message))
            }
            is VoiceSignalingMessage.Done -> {
                turnGate.onDone(msg.turnId)
                remoteSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(false))
                eventCallback?.invoke(VoiceTransportEvent.Done)
            }
            is VoiceSignalingMessage.AudioMeta,
            is VoiceSignalingMessage.VadState,
            is VoiceSignalingMessage.TurnStart,
            -> Unit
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
        val payload = VoiceSignalingCodec.encodeSessionStart(
            threadId = tid,
            prefs = prefs,
            clientTts = clientTtsEnabled(prefs),
            streamPcm = false,
        )
        publishJson(payload)
    }

    override fun setMuted(muted: Boolean) {
        isMuted = muted
        if (muted) {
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
        turnGate.beginNewTurn()
        publishJson(VoiceSignalingCodec.encodeSpeechEnd())
    }

    override fun sendTextTurn(text: String) {
        val cleaned = text.trim()
        if (cleaned.isEmpty()) return
        turnGate.beginNewTurn()
        publishJson(VoiceSignalingCodec.encodeTextTurn(cleaned))
    }

    override fun sendInterrupt() {
        turnGate.interrupt()
        publishJson(VoiceSignalingCodec.encodeInterrupt())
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
        scope.coroutineContext.cancelChildren()
        cleanupRoom(room)
        room = null
        eventCallback = null
        turnGate.reset()
        localSpeaking = false
        remoteSpeaking = false
    }
}
