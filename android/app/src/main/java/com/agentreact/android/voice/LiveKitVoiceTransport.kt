package com.agentreact.android.voice

import android.content.Context
import android.util.Log
import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.VoiceWebRtcSessionRequest
import com.agentreact.android.core.network.VoiceWebRtcSessionResponse
import io.livekit.android.AudioOptions
import io.livekit.android.LiveKit
import io.livekit.android.LiveKitOverrides
import io.livekit.android.RoomOptions
import io.livekit.android.audio.AudioProcessorInterface
import io.livekit.android.audio.AudioProcessorOptions
import io.livekit.android.audio.AudioSwitchHandler
import io.livekit.android.events.RoomEvent
import io.livekit.android.events.collect
import io.livekit.android.room.Room
import io.livekit.android.room.participant.AudioPresets
import io.livekit.android.room.participant.AudioTrackPublishDefaults
import io.livekit.android.room.participant.ConnectionQuality
import io.livekit.android.room.track.DataPublishReliability
import io.livekit.android.room.track.LocalAudioTrackOptions
import io.livekit.android.room.track.RemoteAudioTrack
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs

/**
 * 基于 LiveKit Android SDK（libwebrtc）的全双工实时语音传输层：
 * - 通过 `POST /api/voice/sessions` 获取房间令牌并加入自托管 LiveKit SFU；
 * - 启用 libwebrtc 原生 3A（AEC3 回声消除 / NS 降噪 / AGC 自动增益）+ Opus SPEECH（dtx = false / RED）全双工音频轨；
 * - 集成 LiveKit [AudioSwitchHandler] 统一管理听筒/扬声器/蓝牙路由；
 * - 通过 [AudioProcessorInterface] 纯粹采集本地麦克风振幅供光球动效渲染，不写 `userSpeaking`、不触发远端 Ducking；
 * - 以服务端权威 `VadState` 作为 `userSpeaking` 唯一真相源；
 * - 通过单消费者 FIFO [Channel] 严格保序发送可靠 DataChannel 信令，并透传全部 11 种标准 DataChannel 事件、重连与网络质量事件。
 */
class LiveKitVoiceTransport(
    private val appContext: Context,
    private val transport: AuthorizedHttpTransport,
) : VoiceTransport {

    companion object {
        private const val TAG = "LiveKitVoiceTransport"
        private const val AMPLITUDE_EMIT_INTERVAL_MS = 50L
        private const val AMPLITUDE_SMOOTHING_ALPHA = 0.35f
        private const val AMPLITUDE_NOISE_FLOOR = 0.015f
        private const val VOLUME_EPSILON = 0.001f
        private const val CODE_SESSION_REVOKED = "SESSION_REVOKED"
        private const val SESSION_START_RETRY_INTERVAL_MS = 1_500L
        private const val SESSION_START_MAX_RETRIES = 4
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val cleanupScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val closedByUser = AtomicBoolean(true)
    private val sessionReadyReceived = AtomicBoolean(false)
    private val turnGate = VoiceTurnGate()

    private val lifecycleLock = Any()
    private val roomRef = AtomicReference<Room?>(null)
    private val pendingCleanupJob = AtomicReference<Job?>(null)

    @Volatile private var eventCallback: ((VoiceTransportEvent) -> Unit)? = null
    @Volatile private var lastThreadId: String? = null
    @Volatile private var lastPrefs: AppPreferences? = null
    @Volatile private var isMuted: Boolean = false
    @Volatile private var localSpeaking: Boolean = false
    @Volatile private var remoteSpeaking: Boolean = false
    @Volatile private var desiredAudioRoute: AudioRoute = AudioRoute.SPEAKER
    @Volatile private var remoteAudioVolume: Float = 1.0f
    @Volatile private var lastLocalAmplitude: Float = 0f
    @Volatile private var smoothedLocalAmplitude: Float = 0f
    @Volatile private var lastAmplitudeEmitMs: Long = 0L

    private var connectJob: Job? = null
    private var eventsJob: Job? = null
    private var outboundJob: Job? = null
    private var handshakeJob: Job? = null
    private var outboundChannel: Channel<JsonObject>? = null
    private var localAmplitudeJob: Job? = null
    private var localAmplitudeChannel: Channel<Float>? = null
    private var muteJob: Job? = null

    private fun publishSmoothedLocalAmplitude(rawAmplitude: Float) {
        val nextSmoothed = smoothedLocalAmplitude * (1f - AMPLITUDE_SMOOTHING_ALPHA) +
            rawAmplitude * AMPLITUDE_SMOOTHING_ALPHA
        val cleanAmplitude = if (nextSmoothed < AMPLITUDE_NOISE_FLOOR) 0f else nextSmoothed.coerceIn(0f, 1f)
        smoothedLocalAmplitude = cleanAmplitude
        lastLocalAmplitude = cleanAmplitude

        val nowMs = System.nanoTime() / 1_000_000L
        if (nowMs - lastAmplitudeEmitMs < AMPLITUDE_EMIT_INTERVAL_MS) return
        lastAmplitudeEmitMs = nowMs

        localAmplitudeChannel?.trySend(cleanAmplitude)
    }

    /**
     * 纯振幅采集器：仅计算麦克风 RMS 并推送给 UI 光球动效，绝不写入 `userSpeaking` 或触发远端 Ducking。
     */
    private inner class LocalAmplitudeProcessor : AudioProcessorInterface {
        override fun isEnabled(): Boolean = true

        override fun getName(): String = "agentreact-local-amplitude"

        override fun initializeAudioProcessing(sampleRateHz: Int, numChannels: Int) {
            smoothedLocalAmplitude = 0f
            lastAmplitudeEmitMs = 0L
        }

        override fun resetAudioProcessing(newRate: Int) {
            smoothedLocalAmplitude = 0f
            lastAmplitudeEmitMs = 0L
        }

        override fun processAudio(numBands: Int, numFrames: Int, buffer: ByteBuffer) {
            if (closedByUser.get() || isMuted || numFrames <= 0) return
            val rawAmplitude = computeNormalizedRms(buffer, numFrames)
            publishSmoothedLocalAmplitude(rawAmplitude)
        }
    }

    override fun connect(
        threadId: String,
        prefs: AppPreferences,
        onEvent: (VoiceTransportEvent) -> Unit,
    ) {
        closeInternal()
        closedByUser.set(false)
        sessionReadyReceived.set(false)
        lastThreadId = threadId
        lastPrefs = prefs
        eventCallback = onEvent
        turnGate.reset()
        isMuted = false
        localSpeaking = false
        remoteSpeaking = false
        lastLocalAmplitude = 0f
        smoothedLocalAmplitude = 0f
        lastAmplitudeEmitMs = 0L

        remoteAudioVolume = 1.0f

        val signalingChannel = Channel<JsonObject>(Channel.BUFFERED)
        outboundChannel = signalingChannel

        val amplitudeChannel = Channel<Float>(Channel.CONFLATED)
        localAmplitudeChannel = amplitudeChannel
        localAmplitudeJob = scope.launch {
            for (amplitude in amplitudeChannel) {
                if (closedByUser.get()) break
                eventCallback?.invoke(VoiceTransportEvent.LocalAmplitudeChanged(amplitude))
            }
        }

        connectJob = scope.launch {
            pendingCleanupJob.getAndSet(null)?.join()
            if (closedByUser.get()) return@launch
            var createdRoom: Room? = null
            try {
                val request = VoiceWebRtcSessionRequest(
                    threadId = threadId,
                    asrModelId = prefs.selectedAsrId,
                    voiceId = if (prefs.selectedVoiceIsSystem) null else prefs.selectedVoiceId,
                    systemModelId = if (prefs.selectedVoiceIsSystem) prefs.selectedVoiceId else null,
                    speed = prefs.speechSpeed,
                    kbIds = prefs.mountedKbIds.toList(),
                    models = prefs.selectedModels.filterValues { it.isNotBlank() },
                )
                val session = transport.postJson<VoiceWebRtcSessionRequest, VoiceWebRtcSessionResponse>(
                    path = "/voice/sessions",
                    body = request,
                )
                if (closedByUser.get()) return@launch

                val audioSwitchHandler = AudioSwitchHandler(appContext).apply {
                    preferredDeviceList = preferredLiveKitDevicesFor(desiredAudioRoute)
                }
                val roomOptions = RoomOptions(
                    audioTrackCaptureDefaults = LocalAudioTrackOptions(
                        noiseSuppression = true,
                        echoCancellation = true,
                        autoGainControl = true,
                        highPassFilter = true,
                        typingNoiseDetection = true,
                    ),
                    audioTrackPublishDefaults = AudioTrackPublishDefaults(
                        audioBitrate = AudioPresets.SPEECH.maxBitrate,
                        dtx = false,
                        red = true,
                    ),
                )
                val overrides = LiveKitOverrides(
                    audioOptions = AudioOptions(
                        audioHandler = audioSwitchHandler,
                        audioProcessorOptions = AudioProcessorOptions(
                            capturePostProcessor = LocalAmplitudeProcessor(),
                            capturePostBypass = false,
                        ),
                    ),
                )
                val lkRoom = LiveKit.create(
                    appContext = appContext,
                    options = roomOptions,
                    overrides = overrides,
                )
                createdRoom = lkRoom
                val replaced = roomRef.getAndSet(lkRoom)
                if (replaced != null && replaced !== lkRoom) {
                    runCatching { replaced.disconnect() }
                    runCatching { replaced.release() }
                }
                if (closedByUser.get()) {
                    cleanupRoom(lkRoom)
                    return@launch
                }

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

                // 先切换系统通信音频路由（Speaker / Earpiece / Bluetooth），再开启麦克风采集，
                // 避免 AudioRecord 已启动后切换路由产生 150-400ms 硬件爆音/重路由丢帧，导致首句误触发或丢字。
                applyAudioRoute(lkRoom, desiredAudioRoute)
                applyRemoteAudioVolume(lkRoom, remoteAudioVolume)
                // 等待 Android 音频 HAL 完成 MODE_IN_COMMUNICATION 与路由切换后再开麦，避免首句开麦瞬间静音或爆音。
                delay(120)
                if (closedByUser.get()) {
                    cleanupRoom(lkRoom)
                    return@launch
                }
                lkRoom.localParticipant.setMicrophoneEnabled(!isMuted)
                startOutboundSignalingLoop(lkRoom, signalingChannel)
                startSessionStartHandshake(lkRoom, threadId, prefs)

                eventCallback?.invoke(
                    VoiceTransportEvent.TransportModeChanged(
                        label = "WebRTC",
                        managesNativeAudio = true,
                    ),
                )
                eventCallback?.invoke(VoiceTransportEvent.Connected)
            } catch (err: CancellationException) {
                withContext(NonCancellable) {
                    cleanupRoom(createdRoom)
                }
                throw err
            } catch (err: Exception) {
                cleanupRoom(createdRoom)
                if (closedByUser.get()) return@launch
                val msg = err.message?.takeIf { it.isNotBlank() } ?: "连接 LiveKit WebRTC 失败"
                eventCallback?.invoke(VoiceTransportEvent.Disconnected(msg))
            }
        }
    }

    private fun startSessionStartHandshake(lkRoom: Room, threadId: String, prefs: AppPreferences) {
        handshakeJob?.cancel()
        val payload = VoiceSignalingCodec.encodeSessionStart(threadId = threadId, prefs = prefs)
        handshakeJob = scope.launch {
            for (attempt in 0..SESSION_START_MAX_RETRIES) {
                if (closedByUser.get() || sessionReadyReceived.get() || lkRoom !== roomRef.get()) break
                publishJson(payload)
                if (attempt < SESSION_START_MAX_RETRIES) delay(SESSION_START_RETRY_INTERVAL_MS)
            }
        }
    }

    private fun startOutboundSignalingLoop(lkRoom: Room, channel: Channel<JsonObject>) {
        outboundJob?.cancel()
        outboundJob = scope.launch {
            for (payload in channel) {
                if (closedByUser.get() || lkRoom !== roomRef.get()) break
                val bytes = payload.toString().toByteArray(Charsets.UTF_8)
                val publishAttempt = runCatching {
                    lkRoom.localParticipant.publishData(
                        data = bytes,
                        reliability = DataPublishReliability.RELIABLE,
                    )
                }
                val failure = publishAttempt.exceptionOrNull()
                    ?: publishAttempt.getOrNull()?.exceptionOrNull()
                if (failure != null) {
                    if (failure is CancellationException) throw failure
                    Log.w(TAG, "Failed to publish LiveKit signaling payload: ${failure.message}", failure)
                    val isInitialHandshake = !sessionReadyReceived.get() &&
                        payload["type"]?.toString() == "\"session_start\""
                    if (!isInitialHandshake && !closedByUser.get() && lkRoom === roomRef.get()) {
                        eventCallback?.invoke(
                            VoiceTransportEvent.Error(
                                failure.message?.takeIf { it.isNotBlank() } ?: "发送语音信令失败",
                            ),
                        )
                    }
                }
            }
        }
    }

    private fun handleRoomEvent(lkRoom: Room, event: RoomEvent) {
        if (lkRoom !== roomRef.get() || closedByUser.get()) return
        when (event) {
            is RoomEvent.DataReceived -> {
                val text = runCatching { event.data.toString(Charsets.UTF_8) }.getOrNull() ?: return
                handleDataJson(text)
            }
            is RoomEvent.TrackSubscribed -> {
                val audioTrack = event.track as? RemoteAudioTrack
                if (audioTrack != null) {
                    runCatching { audioTrack.setVolume(remoteAudioVolume.toDouble()) }
                }
            }
            is RoomEvent.ActiveSpeakersChanged -> {
                val localId = lkRoom.localParticipant.identity?.value
                val nowRemoteSpeaking = event.speakers.any { it.identity?.value != localId }

                if (nowRemoteSpeaking != remoteSpeaking) {
                    remoteSpeaking = nowRemoteSpeaking
                    eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(nowRemoteSpeaking))
                }
            }
            is RoomEvent.Reconnecting -> {
                eventCallback?.invoke(VoiceTransportEvent.Reconnecting)
            }
            is RoomEvent.Reconnected -> {
                applyAudioRoute(lkRoom, desiredAudioRoute)
                applyRemoteAudioVolume(lkRoom, remoteAudioVolume)
                eventCallback?.invoke(VoiceTransportEvent.Reconnected)
            }
            is RoomEvent.ConnectionQualityChanged -> {
                val localId = lkRoom.localParticipant.identity?.value
                val isLocal = event.participant === lkRoom.localParticipant ||
                    (localId != null && event.participant.identity?.value == localId)
                if (isLocal) {
                    eventCallback?.invoke(
                        VoiceTransportEvent.ConnectionQualityChanged(
                            quality = mapConnectionQuality(event.quality),
                        ),
                    )
                }
            }
            is RoomEvent.Disconnected -> {
                if (!closedByUser.get()) {
                    val reason = event.error?.message?.takeIf { it.isNotBlank() }
                        ?: "LiveKit WebRTC 连接已断开"
                    cleanupRoom(lkRoom)
                    eventCallback?.invoke(VoiceTransportEvent.Disconnected(reason))
                }
            }
            else -> Unit
        }
    }

    private fun mapConnectionQuality(quality: ConnectionQuality): String = when (quality) {
        ConnectionQuality.EXCELLENT -> "excellent"
        ConnectionQuality.GOOD -> "good"
        ConnectionQuality.POOR -> "poor"
        ConnectionQuality.LOST -> "lost"
        ConnectionQuality.UNKNOWN -> "unknown"
    }

    private fun handleDataJson(text: String) {
        val msg = VoiceSignalingCodec.decodeDownstream(
            rawJson = text,
            json = transport.json,
            defaultErrorMessage = "服务端语音处理失败",
        ) ?: return

        if (msg is VoiceSignalingMessage.SessionReady) {
            sessionReadyReceived.set(true)
            handshakeJob?.cancel()
            handshakeJob = null
            if (turnGate.onTurnStart(msg.turnId) && localSpeaking) {
                localSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.LocalAudioState(speaking = false, amplitude = 0f))
            }
            eventCallback?.invoke(
                VoiceTransportEvent.SessionReady(
                    sessionId = msg.sessionId,
                    outputSampleRate = msg.outputSampleRate,
                ),
            )
            return
        }

        if (msg is VoiceSignalingMessage.VadState) {
            if (!isMuted || !msg.speaking) {
                localSpeaking = msg.speaking
                val effectiveAmplitude = when {
                    msg.amplitude > 0f -> msg.amplitude.coerceIn(0f, 1f)
                    msg.speaking -> maxOf(lastLocalAmplitude, 0.35f)
                    else -> 0.0f
                }
                eventCallback?.invoke(
                    VoiceTransportEvent.LocalAudioState(
                        speaking = msg.speaking,
                        amplitude = effectiveAmplitude,
                        turnCompleteProb = msg.turnCompleteProb,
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

        // 用户上行语音转写字幕（asr-N）独立于助手下行播报轮次门控（t-N），绝不被 VoiceTurnGate 锁死或吞掉。
        if (msg is VoiceSignalingMessage.TranscriptPartial) {
            if (msg.text.isNotBlank()) {
                eventCallback?.invoke(VoiceTransportEvent.PartialTranscript(msg.text))
            }
            return
        }
        if (msg is VoiceSignalingMessage.TranscriptFinal) {
            if (msg.text.isNotBlank()) {
                eventCallback?.invoke(VoiceTransportEvent.Transcript(msg.text))
            }
            return
        }

        if (msg is VoiceSignalingMessage.Error && (msg.code == CODE_SESSION_REVOKED || msg.turnId.isNullOrBlank())) {
            handleSignalingError(msg)
            return
        }

        if (!turnGate.acceptIncoming(msg.turnId)) return

        when (msg) {
            is VoiceSignalingMessage.SoftPause -> {
                eventCallback?.invoke(
                    VoiceTransportEvent.SoftPause(
                        turnId = msg.turnId,
                        fadeOutMs = msg.fadeOutMs,
                    ),
                )
            }
            is VoiceSignalingMessage.ResumePlayback -> {
                eventCallback?.invoke(
                    VoiceTransportEvent.ResumePlayback(
                        turnId = msg.turnId,
                    ),
                )
            }
            is VoiceSignalingMessage.HardCancel -> {
                turnGate.interrupt()
                remoteSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(false))
                eventCallback?.invoke(
                    VoiceTransportEvent.HardCancel(
                        turnId = msg.turnId,
                        reason = msg.reason,
                    ),
                )
            }
            is VoiceSignalingMessage.AssistantToken -> {
                if (msg.text.isNotEmpty()) {
                    eventCallback?.invoke(VoiceTransportEvent.AssistantToken(msg.text))
                }
            }
            is VoiceSignalingMessage.Error -> {
                handleSignalingError(msg)
            }
            is VoiceSignalingMessage.TurnDone -> {
                turnGate.onDone(msg.turnId)
                remoteSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(false))
                eventCallback?.invoke(
                    VoiceTransportEvent.TurnDone(
                        turnId = msg.turnId,
                        ttfaMs = msg.ttfaMs,
                        e2eMs = msg.e2eMs,
                    ),
                )
            }
            is VoiceSignalingMessage.VadState,
            is VoiceSignalingMessage.TurnStart,
            is VoiceSignalingMessage.SessionReady,
            is VoiceSignalingMessage.TranscriptPartial,
            is VoiceSignalingMessage.TranscriptFinal,
            -> Unit
        }
    }

    private fun publishJson(payload: JsonObject) {
        val channel = outboundChannel ?: return
        val sendResult = channel.trySend(payload)
        if (sendResult.isFailure) {
            Log.w(TAG, "Outbound signaling channel rejected payload: ${sendResult.exceptionOrNull()?.message}")
        }
    }

    private fun applyAudioRoute(targetRoom: Room?, route: AudioRoute) = applyLiveKitAudioRoute(targetRoom, route)
    private fun applyRemoteAudioVolume(targetRoom: Room?, volume: Float) = applyLiveKitRemoteAudioVolume(targetRoom, volume)
    private fun computeNormalizedRms(buffer: ByteBuffer, numFrames: Int): Float = computeLiveKitNormalizedRms(buffer, numFrames)

    override fun updateSessionConfig(prefs: AppPreferences) {
        lastPrefs = prefs
        val tid = lastThreadId ?: return
        val payload = VoiceSignalingCodec.encodeSessionStart(
            threadId = tid,
            prefs = prefs,
        )
        publishJson(payload)
    }

    override fun setMuted(muted: Boolean) {
        isMuted = muted
        if (muted) {
            localSpeaking = false
            lastLocalAmplitude = 0f
            smoothedLocalAmplitude = 0f
            eventCallback?.invoke(VoiceTransportEvent.LocalAudioState(speaking = false, amplitude = 0f))
        }
        val currentRoom = roomRef.get() ?: return
        synchronized(lifecycleLock) {
            val previous = muteJob
            muteJob = scope.launch {
                previous?.cancelAndJoin()
                if (closedByUser.get() || currentRoom !== roomRef.get()) return@launch
                runCatching { currentRoom.localParticipant.setMicrophoneEnabled(!isMuted) }
            }
        }
    }

    override fun setAudioRoute(route: AudioRoute) {
        desiredAudioRoute = route
        applyAudioRoute(roomRef.get(), route)
    }

    override fun setRemoteAudioVolume(volume: Float) {
        val clamped = volume.coerceIn(0f, 1f)
        if (abs(clamped - remoteAudioVolume) <= VOLUME_EPSILON) return
        remoteAudioVolume = clamped
        applyRemoteAudioVolume(roomRef.get(), clamped)
    }

    override fun sendInterrupt() {
        turnGate.interrupt()
        publishJson(VoiceSignalingCodec.encodeInterrupt())
    }

    private fun handleSignalingError(msg: VoiceSignalingMessage.Error) {
        if (msg.code == CODE_SESSION_REVOKED) {
            val callback = eventCallback
            close()
            transport.notifySessionExpired()
            callback?.invoke(VoiceTransportEvent.Disconnected(msg.message))
        } else {
            eventCallback?.invoke(VoiceTransportEvent.Error(msg.message, msg.code))
        }
    }

    private fun cleanupRoom(target: Room? = null) {
        val toRelease = if (target != null) {
            if (roomRef.compareAndSet(target, null)) target else null
        } else {
            roomRef.getAndSet(null)
        } ?: return
        scheduleRoomRelease(prevConnect = null, roomToRelease = toRelease)
    }

    private fun scheduleRoomRelease(prevConnect: Job?, roomToRelease: Room?) {
        if (prevConnect == null && roomToRelease == null) return
        synchronized(lifecycleLock) {
            val prevPending = pendingCleanupJob.getAndSet(null)
            val job = cleanupScope.launch {
                prevPending?.join()
                prevConnect?.join()
                if (roomToRelease != null) {
                    runCatching { roomToRelease.disconnect() }
                    runCatching { roomToRelease.release() }
                }
            }
            pendingCleanupJob.set(job)
        }
    }

    private fun closeInternal() = synchronized(lifecycleLock) {
        closedByUser.set(true)
        sessionReadyReceived.set(false)
        handshakeJob?.cancel()
        handshakeJob = null
        localAmplitudeChannel?.close()
        localAmplitudeChannel = null
        localAmplitudeJob?.cancel()
        localAmplitudeJob = null
        outboundChannel?.close()
        outboundChannel = null
        outboundJob?.cancel()
        outboundJob = null
        muteJob?.cancel()
        muteJob = null
        val prevConnect = connectJob
        connectJob = null
        prevConnect?.cancel()
        eventsJob?.cancel()
        eventsJob = null
        scope.coroutineContext.cancelChildren()
        val roomToRelease = roomRef.getAndSet(null)
        scheduleRoomRelease(prevConnect = prevConnect, roomToRelease = roomToRelease)
        eventCallback = null
        turnGate.reset()
        localSpeaking = false
        remoteSpeaking = false
        lastLocalAmplitude = 0f
        smoothedLocalAmplitude = 0f
        lastAmplitudeEmitMs = 0L
        remoteAudioVolume = 1.0f
    }

    override fun close() = closeInternal()

    override fun release() {
        closeInternal()
        scope.cancel()
        val pending = synchronized(lifecycleLock) { pendingCleanupJob.get() }
        if (pending == null || pending.isCompleted) cleanupScope.cancel() else pending.invokeOnCompletion { cleanupScope.cancel() }
    }
}
