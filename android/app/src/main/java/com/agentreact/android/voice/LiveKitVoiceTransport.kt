package com.agentreact.android.voice

import android.content.Context
import android.util.Log
import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.VoiceWebRtcSessionRequest
import com.agentreact.android.core.network.VoiceWebRtcSessionResponse
import com.twilio.audioswitch.AudioDevice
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
import io.livekit.android.room.track.LocalAudioTrack
import io.livekit.android.room.track.LocalAudioTrackOptions
import io.livekit.android.room.track.RemoteAudioTrack
import io.livekit.android.room.track.Track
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
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import livekit.org.webrtc.AudioTrackSink
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs
import kotlin.math.sqrt

/**
 * 基于 LiveKit Android SDK（libwebrtc）的全双工实时语音传输层：
 * - 通过 `POST /api/voice/sessions` 获取房间令牌并加入自托管 LiveKit SFU；
 * - 启用 libwebrtc 原生 3A（AEC3 回声消除 / NS 降噪 / AGC 自动增益）+ Opus SPEECH（dtx = false / RED）全双工音频轨；
 * - 集成 LiveKit [AudioSwitchHandler] 统一管理听筒/扬声器/蓝牙路由；
 * - 通过 [LocalAudioTrack.addSink] 或 [AudioProcessorInterface] 本地实时计算采集 RMS 波形（直接字节索引零临时分配），并支持远端音轨音量压低（ducking）；
 * - 通过单消费者 FIFO [Channel] 严格保序发送可靠 DataChannel 信令，并透传全部 10 种标准 DataChannel 事件、重连与网络质量事件。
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
        private const val LOCAL_SPEAKING_AMPLITUDE_THRESHOLD = 0.12f
        private const val SPEECH_RMS_NORM_INT16 = 8_000f
        private const val SPEECH_RMS_NORM_FLOAT = 0.25f
        private const val VOLUME_EPSILON = 0.001f
        private const val CODE_SESSION_REVOKED = "SESSION_REVOKED"
        private val IS_LITTLE_ENDIAN = ByteOrder.nativeOrder() == ByteOrder.LITTLE_ENDIAN
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val cleanupScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val closedByUser = AtomicBoolean(true)
    private val turnGate = VoiceTurnGate()

    private val lifecycleLock = Any()
    private val roomRef = AtomicReference<Room?>(null)
    private val attachedLocalAudioTrackRef = AtomicReference<LocalAudioTrack?>(null)
    private val pendingCleanupJob = AtomicReference<Job?>(null)

    @Volatile
    private var eventCallback: ((VoiceTransportEvent) -> Unit)? = null

    @Volatile
    private var capturedAudioCallback: ((FloatArray, Int, Float) -> Unit)? = null

    @Volatile
    private var clientAsrActive: Boolean = false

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

    @Volatile
    private var desiredAudioRoute: AudioRoute = AudioRoute.SPEAKER

    @Volatile
    private var remoteAudioVolume: Float = 1.0f

    @Volatile
    private var lastLocalAmplitude: Float = 0f

    @Volatile
    private var smoothedLocalAmplitude: Float = 0f

    @Volatile
    private var lastAmplitudeEmitMs: Long = 0L

    private var connectJob: Job? = null
    private var eventsJob: Job? = null
    private var outboundJob: Job? = null
    private var outboundChannel: Channel<JsonObject>? = null
    private var localAudioJob: Job? = null
    private var localAudioChannel: Channel<VoiceTransportEvent.LocalAudioState>? = null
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

        val speakingNow = cleanAmplitude >= LOCAL_SPEAKING_AMPLITUDE_THRESHOLD
        localAudioChannel?.trySend(
            VoiceTransportEvent.LocalAudioState(
                speaking = speakingNow,
                amplitude = cleanAmplitude,
            ),
        )
    }

    private val localAudioCaptureSink = AudioTrackSink { audioData, bitsPerSample, sampleRate, numberOfChannels, numberOfFrames, _ ->
        if (closedByUser.get() || isMuted || !clientAsrActive) return@AudioTrackSink
        val audioConsumer = capturedAudioCallback ?: return@AudioTrackSink
        if (bitsPerSample != 16 || sampleRate <= 0 || numberOfFrames <= 0 || numberOfChannels <= 0) return@AudioTrackSink
        extractPcm16MonoAndRms(audioData, numberOfFrames, numberOfChannels) { samples, amp ->
            publishSmoothedLocalAmplitude(amp)
            audioConsumer.invoke(samples, sampleRate, amp)
        }
    }

    private fun attachLocalAudioSink(targetRoom: Room?) {
        if (!clientAsrActive || targetRoom == null) return
        val localTrack = targetRoom.localParticipant
            .getTrackPublication(Track.Source.MICROPHONE)
            ?.track as? LocalAudioTrack ?: return
        val prev = attachedLocalAudioTrackRef.getAndSet(localTrack)
        if (prev === localTrack) return
        if (prev != null) {
            runCatching { prev.removeSink(localAudioCaptureSink) }
        }
        runCatching { localTrack.addSink(localAudioCaptureSink) }
            .onFailure { err -> Log.w(TAG, "Failed to attach LocalAudioTrack sink: ${err.message}", err) }
    }

    private fun detachLocalAudioSink() {
        val prev = attachedLocalAudioTrackRef.getAndSet(null) ?: return
        runCatching { prev.removeSink(localAudioCaptureSink) }
    }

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
            // 端侧 ASR 模式下由 localAudioCaptureSink 单次计算 PCM 与 RMS，跳过此处避免 100Hz 重复计算
            if (closedByUser.get() || isMuted || clientAsrActive || numFrames <= 0) return
            val rawAmplitude = computeNormalizedRms(buffer, numFrames)
            publishSmoothedLocalAmplitude(rawAmplitude)
        }
    }

    override fun connect(
        threadId: String,
        prefs: AppPreferences,
        clientAsr: Boolean,
        onCapturedAudio: ((samples: FloatArray, sampleRate: Int, rmsAmplitude: Float) -> Unit)?,
        onEvent: (VoiceTransportEvent) -> Unit,
    ) {
        closeInternal()
        closedByUser.set(false)
        lastThreadId = threadId
        lastPrefs = prefs
        clientAsrActive = clientAsr
        capturedAudioCallback = onCapturedAudio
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

        val audioStateChannel = Channel<VoiceTransportEvent.LocalAudioState>(Channel.CONFLATED)
        localAudioChannel = audioStateChannel
        localAudioJob = scope.launch {
            for (audioState in audioStateChannel) {
                if (closedByUser.get()) break
                eventCallback?.invoke(audioState)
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
                    asrMode = prefs.serverAsrMode.wireValue,
                    voiceId = if (prefs.selectedVoiceIsSystem) null else prefs.selectedVoiceId,
                    systemModelId = if (prefs.selectedVoiceIsSystem) prefs.selectedVoiceId else null,
                    speed = prefs.speechSpeed,
                    kbIds = prefs.mountedKbIds.toList(),
                    models = prefs.selectedModels.filterValues { it.isNotBlank() },
                    clientAsr = clientAsr,
                    clientTts = false,
                )
                val session = transport.postJson<VoiceWebRtcSessionRequest, VoiceWebRtcSessionResponse>(
                    path = "/voice/sessions",
                    body = request,
                )
                if (closedByUser.get()) return@launch

                val audioSwitchHandler = AudioSwitchHandler(appContext).apply {
                    preferredDeviceList = preferredDevicesFor(desiredAudioRoute)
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

                lkRoom.localParticipant.setMicrophoneEnabled(!isMuted)
                attachLocalAudioSink(lkRoom)
                applyAudioRoute(lkRoom, desiredAudioRoute)
                applyRemoteAudioVolume(lkRoom, remoteAudioVolume)
                startOutboundSignalingLoop(lkRoom, signalingChannel)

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
                eventCallback?.invoke(VoiceTransportEvent.Error(msg))
                eventCallback?.invoke(VoiceTransportEvent.Done)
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
                    if (!closedByUser.get() && lkRoom === roomRef.get()) {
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
                val nowLocalSpeaking = !isMuted && event.speakers.any { it.identity?.value == localId }
                val nowRemoteSpeaking = event.speakers.any { it.identity?.value != localId }

                if (nowRemoteSpeaking != remoteSpeaking) {
                    remoteSpeaking = nowRemoteSpeaking
                    eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(nowRemoteSpeaking))
                }

                // 语音切分与打断已由服务端实时 PCM VAD 直接驱动（零 SFU ActiveSpeakers 滞后），
                // 此处始终同步 localSpeaking 状态，避免停播后状态卡死为 true。
                if (nowLocalSpeaking != localSpeaking) {
                    localSpeaking = nowLocalSpeaking
                    eventCallback?.invoke(
                        VoiceTransportEvent.LocalAudioState(
                            speaking = nowLocalSpeaking,
                            amplitude = if (nowLocalSpeaking) maxOf(lastLocalAmplitude, 0.35f) else 0f,
                        ),
                    )
                }
            }
            is RoomEvent.Reconnecting -> {
                eventCallback?.invoke(VoiceTransportEvent.Reconnecting)
            }
            is RoomEvent.TrackPublished -> {
                if (event.participant === lkRoom.localParticipant) {
                    attachLocalAudioSink(lkRoom)
                }
            }
            is RoomEvent.TrackUnpublished -> {
                if (event.participant === lkRoom.localParticipant &&
                    (event.publication.source == Track.Source.MICROPHONE ||
                        event.publication.track === attachedLocalAudioTrackRef.get())
                ) {
                    detachLocalAudioSink()
                }
            }
            is RoomEvent.Reconnected -> {
                attachLocalAudioSink(lkRoom)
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
            if (clientAsrActive) return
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
            if (!clientAsrActive && msg.text.isNotBlank()) {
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
            is VoiceSignalingMessage.AudioAbort -> {
                remoteSpeaking = false
                eventCallback?.invoke(VoiceTransportEvent.RemoteSpeakingChanged(false))
                eventCallback?.invoke(VoiceTransportEvent.AudioAbort)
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
            is VoiceSignalingMessage.AudioMeta,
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

    private fun preferredDevicesFor(route: AudioRoute): List<Class<out AudioDevice>> = when (route) {
        AudioRoute.SPEAKER -> listOf(
            AudioDevice.Speakerphone::class.java,
            AudioDevice.WiredHeadset::class.java,
            AudioDevice.BluetoothHeadset::class.java,
            AudioDevice.Earpiece::class.java,
        )
        AudioRoute.EARPIECE -> listOf(
            AudioDevice.Earpiece::class.java,
            AudioDevice.WiredHeadset::class.java,
            AudioDevice.BluetoothHeadset::class.java,
            AudioDevice.Speakerphone::class.java,
        )
        AudioRoute.BLUETOOTH -> listOf(
            AudioDevice.BluetoothHeadset::class.java,
            AudioDevice.WiredHeadset::class.java,
            AudioDevice.Speakerphone::class.java,
            AudioDevice.Earpiece::class.java,
        )
    }

    private fun applyAudioRoute(targetRoom: Room?, route: AudioRoute) {
        val handler = targetRoom?.audioHandler as? AudioSwitchHandler ?: return
        runCatching {
            handler.preferredDeviceList = preferredDevicesFor(route)
            val available = handler.availableAudioDevices
            val targetDevice = when (route) {
                AudioRoute.SPEAKER -> available.firstOrNull { it is AudioDevice.Speakerphone }
                AudioRoute.EARPIECE -> available.firstOrNull { it is AudioDevice.Earpiece }
                    ?: available.firstOrNull { it is AudioDevice.WiredHeadset }
                AudioRoute.BLUETOOTH -> available.firstOrNull { it is AudioDevice.BluetoothHeadset }
            }
            if (targetDevice != null) {
                handler.selectDevice(targetDevice)
            }
        }.onFailure { err ->
            Log.w(TAG, "Failed to apply LiveKit audio route $route: ${err.message}", err)
        }
    }

    private fun applyRemoteAudioVolume(targetRoom: Room?, volume: Float) {
        val currentRoom = targetRoom ?: return
        val clamped = volume.coerceIn(0f, 1f).toDouble()
        currentRoom.remoteParticipants.values.forEach { participant ->
            participant.audioTrackPublications.forEach { (_, track) ->
                val audioTrack = track as? RemoteAudioTrack
                if (audioTrack != null) {
                    runCatching { audioTrack.setVolume(clamped) }
                }
            }
        }
    }

    private fun readNativeShort(buffer: ByteBuffer, byteOffset: Int): Short {
        return if (IS_LITTLE_ENDIAN) {
            val lo = buffer.get(byteOffset).toInt() and 0xFF
            val hi = buffer.get(byteOffset + 1).toInt()
            ((hi shl 8) or lo).toShort()
        } else {
            val hi = buffer.get(byteOffset).toInt()
            val lo = buffer.get(byteOffset + 1).toInt() and 0xFF
            ((hi shl 8) or lo).toShort()
        }
    }

    private fun readNativeFloat(buffer: ByteBuffer, byteOffset: Int): Float {
        val bits = if (IS_LITTLE_ENDIAN) {
            (buffer.get(byteOffset).toInt() and 0xFF) or
                ((buffer.get(byteOffset + 1).toInt() and 0xFF) shl 8) or
                ((buffer.get(byteOffset + 2).toInt() and 0xFF) shl 16) or
                ((buffer.get(byteOffset + 3).toInt() and 0xFF) shl 24)
        } else {
            ((buffer.get(byteOffset).toInt() and 0xFF) shl 24) or
                ((buffer.get(byteOffset + 1).toInt() and 0xFF) shl 16) or
                ((buffer.get(byteOffset + 2).toInt() and 0xFF) shl 8) or
                (buffer.get(byteOffset + 3).toInt() and 0xFF)
        }
        return java.lang.Float.intBitsToFloat(bits)
    }

    private inline fun extractPcm16MonoAndRms(
        buffer: ByteBuffer,
        numberOfFrames: Int,
        numberOfChannels: Int,
        onExtracted: (samples: FloatArray, rmsAmplitude: Float) -> Unit,
    ) {
        val basePos = buffer.position()
        val remainingBytes = buffer.remaining()
        val availableShorts = remainingBytes / Short.SIZE_BYTES
        val availableFrames = availableShorts / numberOfChannels
        val count = minOf(numberOfFrames, availableFrames)
        if (count <= 0) return

        val out = FloatArray(count)
        var sumSq = 0.0
        if (numberOfChannels == 1) {
            var byteOffset = basePos
            for (i in 0 until count) {
                val sample = readNativeShort(buffer, byteOffset).toFloat()
                byteOffset += Short.SIZE_BYTES
                out[i] = (sample / 32768f).coerceIn(-1f, 1f)
                sumSq += sample * sample
            }
        } else {
            val frameStrideBytes = numberOfChannels * Short.SIZE_BYTES
            var frameByteOffset = basePos
            for (i in 0 until count) {
                var acc = 0f
                var chByteOffset = frameByteOffset
                for (ch in 0 until numberOfChannels) {
                    acc += readNativeShort(buffer, chByteOffset).toFloat()
                    chByteOffset += Short.SIZE_BYTES
                }
                frameByteOffset += frameStrideBytes
                val avg = acc / numberOfChannels
                out[i] = (avg / 32768f).coerceIn(-1f, 1f)
                sumSq += avg * avg
            }
        }
        val rms = sqrt(sumSq / count).toFloat()
        onExtracted(out, (rms / SPEECH_RMS_NORM_INT16).coerceIn(0f, 1f))
    }

    private fun computeNormalizedRms(buffer: ByteBuffer, numFrames: Int): Float {
        val basePos = buffer.position()
        val remaining = buffer.remaining()
        if (remaining <= 0) return 0f

        return when {
            remaining >= numFrames * Float.SIZE_BYTES -> {
                val count = minOf(numFrames, remaining / Float.SIZE_BYTES)
                if (count <= 0) return 0f
                var sumSq = 0.0
                var maxAbs = 0f
                var byteOffset = basePos
                for (i in 0 until count) {
                    val sample = readNativeFloat(buffer, byteOffset)
                    byteOffset += Float.SIZE_BYTES
                    val a = abs(sample)
                    if (a > maxAbs) maxAbs = a
                    sumSq += sample * sample
                }
                val rms = sqrt(sumSq / count).toFloat()
                val divisor = if (maxAbs > 1.5f) SPEECH_RMS_NORM_INT16 else SPEECH_RMS_NORM_FLOAT
                (rms / divisor).coerceIn(0f, 1f)
            }
            remaining >= numFrames * Short.SIZE_BYTES -> {
                val count = minOf(numFrames, remaining / Short.SIZE_BYTES)
                if (count <= 0) return 0f
                var sumSq = 0.0
                var byteOffset = basePos
                for (i in 0 until count) {
                    val sample = readNativeShort(buffer, byteOffset).toFloat()
                    byteOffset += Short.SIZE_BYTES
                    sumSq += sample * sample
                }
                val rms = sqrt(sumSq / count).toFloat()
                (rms / SPEECH_RMS_NORM_INT16).coerceIn(0f, 1f)
            }
            else -> 0f
        }
    }

    override fun updateSessionConfig(prefs: AppPreferences) {
        lastPrefs = prefs
        val tid = lastThreadId ?: return
        val payload = VoiceSignalingCodec.encodeSessionStart(
            threadId = tid,
            prefs = prefs,
            clientTts = false,
            streamPcm = false,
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

    private fun handleSignalingError(msg: VoiceSignalingMessage.Error) {
        if (msg.code == CODE_SESSION_REVOKED) {
            val callback = eventCallback
            close()
            transport.notifySessionExpired()
            callback?.invoke(VoiceTransportEvent.Error(msg.message, msg.code))
            callback?.invoke(VoiceTransportEvent.Done)
        } else {
            eventCallback?.invoke(VoiceTransportEvent.Error(msg.message, msg.code))
        }
    }

    private fun cleanupRoom(target: Room? = null) {
        detachLocalAudioSink()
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
        localAudioChannel?.close()
        localAudioChannel = null
        localAudioJob?.cancel()
        localAudioJob = null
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
        detachLocalAudioSink()
        val roomToRelease = roomRef.getAndSet(null)
        scheduleRoomRelease(prevConnect = prevConnect, roomToRelease = roomToRelease)
        eventCallback = null
        capturedAudioCallback = null
        clientAsrActive = false
        turnGate.reset()
        localSpeaking = false
        remoteSpeaking = false
        lastLocalAmplitude = 0f
        smoothedLocalAmplitude = 0f
        lastAmplitudeEmitMs = 0L
        remoteAudioVolume = 1.0f
    }

    override fun close() {
        closeInternal()
    }

    override fun release() {
        closeInternal()
        scope.cancel()
        val pending = synchronized(lifecycleLock) { pendingCleanupJob.get() }
        if (pending == null || pending.isCompleted) {
            cleanupScope.cancel()
        } else {
            pending.invokeOnCompletion { cleanupScope.cancel() }
        }
    }
}
