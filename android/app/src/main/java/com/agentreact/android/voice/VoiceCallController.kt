package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.voice.OnDeviceSpeechProcessor
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.flow.updateAndGet
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.abs

enum class CallVisualState {
    OFF,
    CONNECTING,
    RECONNECTING,
    MUTED,
    LISTENING_IDLE,
    LISTENING_ACTIVE,
    THINKING,
    SPEAKING,
}

enum class CaptionRole {
    USER,
    ASSISTANT,
}

data class CaptionEntry(
    val role: CaptionRole,
    val text: String,
    val id: Long = 0L,
)

data class VoiceCallUiState(
    val active: Boolean = false,
    val visualState: CallVisualState = CallVisualState.OFF,
    val muted: Boolean = false,
    val audioRoute: AudioRoute = AudioRoute.SPEAKER,
    val bargeInHint: String? = null,
    val error: String? = null,
    val captions: List<CaptionEntry> = emptyList(),
    val transportLabel: String = "",
    val connectionQuality: String = "",
)

/**
 * 显式不可变通话状态机内核（纯 LiveKit WebRTC 通道，无旧 WS/本地播报残留）。
 */
internal data class CallSessionFsm(
    val active: Boolean = false,
    val connected: Boolean = false,
    val reconnecting: Boolean = false,
    val muted: Boolean = false,
    val isStreaming: Boolean = false,
    val isRemoteWebRtcSpeaking: Boolean = false,
    val userSpeaking: Boolean = false,
) {
    val isPlaying: Boolean
        get() = isRemoteWebRtcSpeaking

    val isAiActive: Boolean
        get() = isStreaming || isPlaying

    fun deriveVisualState(): CallVisualState = when {
        !active -> CallVisualState.OFF
        muted -> CallVisualState.MUTED
        reconnecting -> CallVisualState.RECONNECTING
        !connected -> CallVisualState.CONNECTING
        isPlaying -> CallVisualState.SPEAKING
        isStreaming -> CallVisualState.THINKING
        userSpeaking -> CallVisualState.LISTENING_ACTIVE
        else -> CallVisualState.LISTENING_IDLE
    }
}

/**
 * 实时语音通话控制器（纯 LiveKit WebRTC + 静态可插拔 ASR 策略）：
 * - 下行 TTS 固定走服务端 GPU（GPT-SoVITS 流式 → LiveKit 远端音轨）；
 * - 上行 ASR 在每次 `startCall()` 时由 [VoiceAsrStrategyFactory] 在 IO 线程静态选择一次，不做通话中热切换；
 * - 实时渲染服务端与端侧的流式字幕（`PartialTranscript` → `Transcript`）。
 */
class VoiceCallController(
    private val voiceTransport: VoiceTransport,
    private val foregroundGuard: CallForegroundGuard,
    private val prefsProvider: () -> AppPreferences,
    private val ensureThreadId: suspend () -> String,
    dispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
    onDeviceProcessor: OnDeviceSpeechProcessor? = null,
    private val asrStrategyFactory: VoiceAsrStrategyFactory = VoiceAsrStrategyFactory(onDeviceProcessor),
    private val nowMsProvider: () -> Long = { System.currentTimeMillis() },
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) {
    companion object {
        internal const val AMPLITUDE_THROTTLE_MS = 50L
        internal const val AMPLITUDE_CHANGE_THRESHOLD = 0.02f
    }

    private val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private val captionIdSeq = AtomicLong(0L)
    private val lastAmplitudeEmitMs = AtomicLong(0L)

    private val fsm = MutableStateFlow(CallSessionFsm())
    private val _state = MutableStateFlow(VoiceCallUiState())
    val state: StateFlow<VoiceCallUiState> = _state.asStateFlow()

    private val _amplitude = MutableStateFlow(0f)
    val amplitude: StateFlow<Float> = _amplitude.asStateFlow()

    private var activeThreadId: String? = null
    private var connectJob: Job? = null
    private var currentAssistantText = StringBuilder()
    private var liveUserCaptionId: Long? = null

    @Volatile
    private var activeAsrStrategy: VoiceAsrStrategy? = null

    fun startCall(initialThreadId: String?) {
        if (fsm.value.active) return
        activeThreadId = initialThreadId
        currentAssistantText = StringBuilder()
        liveUserCaptionId = null

        val prefs = prefsProvider()

        emitAmplitude(0f, force = true)
        fsm.value = CallSessionFsm(active = true)
        _state.value = VoiceCallUiState(
            active = true,
            visualState = CallVisualState.CONNECTING,
        )

        foregroundGuard.start()
        voiceTransport.setAudioRoute(AudioRoute.SPEAKER)

        connectJob?.cancel()
        connectJob = scope.launch {
            val strategy = withContext(ioDispatcher) {
                asrStrategyFactory.create(prefs)
            }
            if (!fsm.value.active) return@launch
            activeAsrStrategy = strategy
            _state.update {
                it.copy(
                    transportLabel = strategy.modeLabel,
                    bargeInHint = strategy.fallbackNotice,
                )
            }
            strategy.start(scope) { asrEvent ->
                scope.launch { handleAsrEvent(asrEvent) }
            }

            val threadId = activeThreadId ?: try {
                ensureThreadId()
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                val errorMessage = err.message?.takeIf { it.isNotBlank() } ?: "无法创建会话"
                hangUp()
                _state.update { it.copy(error = errorMessage) }
                return@launch
            }
            if (!fsm.value.active) return@launch
            activeThreadId = threadId
            voiceTransport.connect(
                threadId = threadId,
                prefs = prefs,
                clientAsr = strategy.usesClientAsr,
                onCapturedAudio = if (strategy.usesClientAsr) {
                    { samples, sampleRate, rms ->
                        if (fsm.value.active && !fsm.value.muted) {
                            strategy.onCapturedAudio(
                                samples = samples,
                                sampleRate = sampleRate,
                                rmsAmplitude = rms,
                                aiActive = fsm.value.isAiActive,
                            )
                        }
                    }
                } else {
                    null
                },
                onEvent = { event ->
                    scope.launch { handleTransportEvent(event) }
                },
            )
        }
    }

    /**
     * 通话中仅同步音色/语速/知识库到服务端；ASR 策略不做热切换，下次通话生效。
     */
    fun onPreferencesChanged(prefs: AppPreferences) {
        if (!fsm.value.active) return
        voiceTransport.updateSessionConfig(prefs)
    }

    fun toggleMute() {
        val nextMuted = !fsm.value.muted
        voiceTransport.setMuted(nextMuted)
        if (nextMuted) {
            activeAsrStrategy?.onInterrupt()
            voiceTransport.setRemoteAudioVolume(1.0f)
            emitAmplitude(0f, force = true)
        }
        updateFsm { it.copy(muted = nextMuted, userSpeaking = false) }
        _state.update { it.copy(muted = nextMuted) }
    }

    fun cycleAudioRoute(allowBluetooth: Boolean = true) {
        val next = when (_state.value.audioRoute) {
            AudioRoute.SPEAKER -> AudioRoute.EARPIECE
            AudioRoute.EARPIECE -> if (allowBluetooth) AudioRoute.BLUETOOTH else AudioRoute.SPEAKER
            AudioRoute.BLUETOOTH -> AudioRoute.SPEAKER
        }
        voiceTransport.setAudioRoute(next)
        _state.update { it.copy(audioRoute = next) }
    }

    fun manualInterrupt() {
        cancelCurrentTurnAndAudio()
        _state.update { it.copy(bargeInHint = "已手动打断") }
    }

    fun hangUp() {
        connectJob?.cancel()
        connectJob = null
        activeAsrStrategy?.stop()
        activeAsrStrategy = null
        liveUserCaptionId = null
        scope.coroutineContext.cancelChildren()
        voiceTransport.sendInterrupt()
        voiceTransport.setRemoteAudioVolume(1.0f)
        voiceTransport.close()
        foregroundGuard.stop()
        emitAmplitude(0f, force = true)
        fsm.value = CallSessionFsm(active = false)
        _state.value = VoiceCallUiState(active = false, visualState = CallVisualState.OFF)
    }

    fun release() {
        hangUp()
        voiceTransport.release()
        scope.cancel()
    }

    private fun handleAsrEvent(event: VoiceAsrEvent) {
        if (!fsm.value.active) return
        when (event) {
            is VoiceAsrEvent.SpeakingChanged -> {
                emitAmplitude(event.amplitude, force = true)
                val snapshot = updateFsm { it.copy(userSpeaking = event.speaking) }
                if (snapshot.isAiActive && !snapshot.muted) {
                    voiceTransport.setRemoteAudioVolume(if (event.speaking) 0.2f else 1.0f)
                }
            }
            is VoiceAsrEvent.BargeIn -> {
                cancelCurrentTurnAndAudio()
                _state.update { it.copy(bargeInHint = "已打断") }
            }
            is VoiceAsrEvent.PartialTranscript -> {
                upsertLiveUserCaption(event.text)
            }
            is VoiceAsrEvent.FinalTranscript -> {
                val cleaned = event.text.trim()
                if (cleaned.isEmpty()) return
                finalizeLiveUserCaption(cleaned)
                currentAssistantText = StringBuilder()
                updateFsm { it.copy(isStreaming = true, userSpeaking = false) }
                _state.update { it.copy(error = null, bargeInHint = null) }
                voiceTransport.sendTextTurn(cleaned)
            }
        }
    }

    private fun handleTransportEvent(event: VoiceTransportEvent) {
        if (!fsm.value.active) return
        when (event) {
            is VoiceTransportEvent.Connected -> {
                updateFsm { it.copy(connected = true, reconnecting = false, userSpeaking = false) }
                _state.update { it.copy(error = null) }
            }
            is VoiceTransportEvent.Reconnecting -> {
                emitAmplitude(0f, force = true)
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm { it.copy(reconnecting = true, isRemoteWebRtcSpeaking = false, userSpeaking = false) }
            }
            is VoiceTransportEvent.Reconnected -> {
                updateFsm { it.copy(reconnecting = false, connected = true) }
                _state.update { it.copy(error = null) }
            }
            is VoiceTransportEvent.ConnectionQualityChanged -> {
                _state.update { it.copy(connectionQuality = event.quality) }
            }
            is VoiceTransportEvent.PartialTranscript -> {
                upsertLiveUserCaption(event.text)
            }
            is VoiceTransportEvent.Transcript -> {
                currentAssistantText = StringBuilder()
                updateFsm { it.copy(isStreaming = true, userSpeaking = false) }
                finalizeLiveUserCaption(event.text)
            }
            is VoiceTransportEvent.AssistantToken -> {
                currentAssistantText.append(event.delta)
                upsertLatestAssistantCaption(currentAssistantText.toString())
            }
            is VoiceTransportEvent.AudioAbort -> {
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm { it.copy(isRemoteWebRtcSpeaking = false, userSpeaking = false) }
            }
            is VoiceTransportEvent.Error -> {
                _state.update { it.copy(error = event.message) }
            }
            is VoiceTransportEvent.Done -> {
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm { it.copy(isStreaming = false, isRemoteWebRtcSpeaking = false, userSpeaking = false) }
            }
            is VoiceTransportEvent.TransportModeChanged -> {
                val strategyLabel = activeAsrStrategy?.modeLabel
                _state.update { it.copy(transportLabel = strategyLabel ?: event.label) }
                voiceTransport.setAudioRoute(_state.value.audioRoute)
            }
            is VoiceTransportEvent.LocalAudioState -> {
                emitAmplitude(event.amplitude, force = true)
                val strategy = activeAsrStrategy
                if (strategy == null || !strategy.usesClientAsr) {
                    val snapshot = updateFsm { it.copy(userSpeaking = event.speaking) }
                    if (snapshot.isAiActive && !snapshot.muted) {
                        voiceTransport.setRemoteAudioVolume(if (event.speaking) 0.2f else 1.0f)
                    }
                }
            }
            is VoiceTransportEvent.RemoteSpeakingChanged -> {
                val snapshot = updateFsm { it.copy(isRemoteWebRtcSpeaking = event.speaking) }
                if (!event.speaking && !snapshot.isAiActive) {
                    voiceTransport.setRemoteAudioVolume(1.0f)
                }
            }
        }
    }

    private fun cancelCurrentTurnAndAudio() {
        activeAsrStrategy?.onInterrupt()
        liveUserCaptionId = null
        voiceTransport.sendInterrupt()
        voiceTransport.setRemoteAudioVolume(1.0f)
        updateFsm {
            it.copy(
                isStreaming = false,
                isRemoteWebRtcSpeaking = false,
                userSpeaking = false,
            )
        }
    }

    private fun emitAmplitude(raw: Float, force: Boolean = false) {
        val clamped = raw.coerceIn(0f, 1f)
        if (force) {
            lastAmplitudeEmitMs.set(if (clamped == 0f) 0L else nowMsProvider())
            _amplitude.value = clamped
            return
        }
        val now = nowMsProvider()
        val lastMs = lastAmplitudeEmitMs.get()
        if (lastMs != 0L && now - lastMs < AMPLITUDE_THROTTLE_MS) return
        val prev = _amplitude.value
        val changedEnough = abs(clamped - prev) >= AMPLITUDE_CHANGE_THRESHOLD ||
            (clamped == 0f && prev != 0f)
        if (!changedEnough) return
        if (lastAmplitudeEmitMs.compareAndSet(lastMs, now)) {
            _amplitude.value = clamped
        }
    }

    private fun upsertLiveUserCaption(text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return
        val targetId = liveUserCaptionId ?: captionIdSeq.incrementAndGet().also { liveUserCaptionId = it }
        _state.update { state ->
            val list = state.captions.toMutableList()
            val idx = list.indexOfLast { it.id == targetId && it.role == CaptionRole.USER }
            if (idx >= 0) {
                list[idx] = list[idx].copy(text = trimmed)
            } else {
                list.add(CaptionEntry(role = CaptionRole.USER, text = trimmed, id = targetId))
            }
            state.copy(captions = list.takeLast(24))
        }
    }

    private fun finalizeLiveUserCaption(text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) {
            liveUserCaptionId = null
            return
        }
        val targetId = liveUserCaptionId
        liveUserCaptionId = null
        _state.update { state ->
            val list = state.captions.toMutableList()
            if (targetId != null) {
                val idx = list.indexOfLast { it.id == targetId && it.role == CaptionRole.USER }
                if (idx >= 0) {
                    list[idx] = list[idx].copy(text = trimmed)
                    return@update state.copy(captions = list.takeLast(24))
                }
            }
            val last = list.lastOrNull()
            if (last != null && last.role == CaptionRole.USER && last.text == trimmed) {
                state
            } else {
                list.add(CaptionEntry(role = CaptionRole.USER, text = trimmed, id = captionIdSeq.incrementAndGet()))
                state.copy(captions = list.takeLast(24))
            }
        }
    }

    private fun upsertLatestAssistantCaption(fullText: String) {
        _state.update { state ->
            val list = state.captions.toMutableList()
            if (list.isNotEmpty() && list.last().role == CaptionRole.ASSISTANT) {
                list[list.lastIndex] = list.last().copy(text = fullText)
            } else {
                list.add(
                    CaptionEntry(
                        role = CaptionRole.ASSISTANT,
                        text = fullText,
                        id = captionIdSeq.incrementAndGet(),
                    ),
                )
            }
            state.copy(captions = list.takeLast(24))
        }
    }

    private fun updateFsm(transform: (CallSessionFsm) -> CallSessionFsm): CallSessionFsm {
        val latest = fsm.updateAndGet(transform)
        if (latest.active) {
            _state.update { it.copy(visualState = latest.deriveVisualState()) }
        }
        return latest
    }
}
