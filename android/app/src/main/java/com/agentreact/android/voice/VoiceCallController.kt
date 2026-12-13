package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.audio.NativeAudioEngine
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
    SOFT_PAUSED,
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
    val softPaused: Boolean = false,
    val playbackEpoch: Long = 0L,
    val lastTtfaMs: Int? = null,
    val lastE2eMs: Int? = null,
)

/**
 * 显式不可变通话状态机内核（纯 LiveKit WebRTC 通道 + 双阶段柔和打断状态）。
 */
internal data class CallSessionFsm(
    val active: Boolean = false,
    val connected: Boolean = false,
    val reconnecting: Boolean = false,
    val muted: Boolean = false,
    val isStreaming: Boolean = false,
    val isRemoteWebRtcSpeaking: Boolean = false,
    val isSoftPaused: Boolean = false,
    val userSpeaking: Boolean = false,
) {
    val isPlaying: Boolean
        get() = isRemoteWebRtcSpeaking && !isSoftPaused

    val isAiActive: Boolean
        get() = isStreaming || isRemoteWebRtcSpeaking || isSoftPaused

    fun deriveVisualState(): CallVisualState = when {
        !active -> CallVisualState.OFF
        muted -> CallVisualState.MUTED
        reconnecting -> CallVisualState.RECONNECTING
        !connected -> CallVisualState.CONNECTING
        isSoftPaused -> CallVisualState.SOFT_PAUSED
        isPlaying -> CallVisualState.SPEAKING
        isStreaming -> CallVisualState.THINKING
        userSpeaking -> CallVisualState.LISTENING_ACTIVE
        else -> CallVisualState.LISTENING_IDLE
    }
}

/**
 * 实时语音通话控制器（纯 LiveKit WebRTC + 双阶段柔和打断 + 静态可插拔 ASR 策略）：
 * - 下行 TTS 固定走服务端指定音色（绝不静默跨音色/跨引擎回退）；
 * - 支持双阶段柔和打断：`soft_pause`（30ms 平滑淡出暂停但不清队列）→ `resume_playback`（平滑淡入续播）或 `hard_cancel`（清空 PCM 队列、递增 `playbackEpoch` 并中止轮次）；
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
    val audioEngine: NativeAudioEngine = NativeAudioEngine(),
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
            playbackEpoch = audioEngine.playbackEpoch,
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
        audioEngine.hardCancel()
        voiceTransport.sendInterrupt()
        voiceTransport.setRemoteAudioVolume(1.0f)
        voiceTransport.close()
        foregroundGuard.stop()
        emitAmplitude(0f, force = true)
        fsm.value = CallSessionFsm(active = false)
        _state.value = VoiceCallUiState(
            active = false,
            visualState = CallVisualState.OFF,
            playbackEpoch = audioEngine.playbackEpoch,
        )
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
                if (snapshot.isAiActive && !snapshot.muted && !snapshot.isSoftPaused) {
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
                updateFsm { it.copy(isStreaming = true, isSoftPaused = false, userSpeaking = false) }
                _state.update { it.copy(error = null, bargeInHint = null, softPaused = false) }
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
            is VoiceTransportEvent.SessionReady -> {
                audioEngine.configure(event.outputSampleRate)
                updateFsm { it.copy(connected = true, reconnecting = false) }
                _state.update { it.copy(error = null) }
            }
            is VoiceTransportEvent.Reconnecting -> {
                emitAmplitude(0f, force = true)
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm {
                    it.copy(
                        reconnecting = true,
                        isRemoteWebRtcSpeaking = false,
                        isSoftPaused = false,
                        userSpeaking = false,
                    )
                }
                _state.update { it.copy(softPaused = false) }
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
                updateFsm { it.copy(isStreaming = true, isSoftPaused = false, userSpeaking = false) }
                _state.update { it.copy(softPaused = false) }
                finalizeLiveUserCaption(event.text)
            }
            is VoiceTransportEvent.SoftPause -> {
                audioEngine.softPause(event.fadeOutMs)
                voiceTransport.setRemoteAudioVolume(0f)
                updateFsm { it.copy(isSoftPaused = true) }
                _state.update {
                    it.copy(
                        softPaused = true,
                        bargeInHint = "已暂停播报",
                    )
                }
            }
            is VoiceTransportEvent.ResumePlayback -> {
                audioEngine.resumePlayback()
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm { it.copy(isSoftPaused = false, isRemoteWebRtcSpeaking = true) }
                _state.update {
                    it.copy(
                        softPaused = false,
                        bargeInHint = null,
                    )
                }
            }
            is VoiceTransportEvent.HardCancel -> {
                val nextEpoch = audioEngine.hardCancel()
                activeAsrStrategy?.onInterrupt()
                liveUserCaptionId = null
                currentAssistantText = StringBuilder()
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm {
                    it.copy(
                        isStreaming = false,
                        isRemoteWebRtcSpeaking = false,
                        isSoftPaused = false,
                        userSpeaking = false,
                    )
                }
                _state.update {
                    it.copy(
                        softPaused = false,
                        playbackEpoch = nextEpoch,
                        bargeInHint = "已打断",
                    )
                }
            }
            is VoiceTransportEvent.AssistantToken -> {
                currentAssistantText.append(event.delta)
                upsertLatestAssistantCaption(currentAssistantText.toString())
            }
            is VoiceTransportEvent.AudioAbort -> {
                val nextEpoch = audioEngine.hardCancel()
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm {
                    it.copy(
                        isRemoteWebRtcSpeaking = false,
                        isSoftPaused = false,
                        userSpeaking = false,
                    )
                }
                _state.update {
                    it.copy(
                        softPaused = false,
                        playbackEpoch = nextEpoch,
                    )
                }
            }
            is VoiceTransportEvent.Error -> {
                _state.update { it.copy(error = event.message) }
            }
            is VoiceTransportEvent.TurnDone -> {
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm {
                    it.copy(
                        isStreaming = false,
                        isRemoteWebRtcSpeaking = false,
                        isSoftPaused = false,
                        userSpeaking = false,
                    )
                }
                _state.update {
                    it.copy(
                        softPaused = false,
                        lastTtfaMs = event.ttfaMs ?: it.lastTtfaMs,
                        lastE2eMs = event.e2eMs ?: it.lastE2eMs,
                    )
                }
            }
            is VoiceTransportEvent.Done -> {
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm {
                    it.copy(
                        isStreaming = false,
                        isRemoteWebRtcSpeaking = false,
                        isSoftPaused = false,
                        userSpeaking = false,
                    )
                }
                _state.update { it.copy(softPaused = false) }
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
                    if (snapshot.isAiActive && !snapshot.muted && !snapshot.isSoftPaused) {
                        voiceTransport.setRemoteAudioVolume(if (event.speaking) 0.2f else 1.0f)
                    }
                }
            }
            is VoiceTransportEvent.RemoteSpeakingChanged -> {
                val snapshot = updateFsm { it.copy(isRemoteWebRtcSpeaking = event.speaking) }
                if (!event.speaking && !snapshot.isAiActive && !snapshot.isSoftPaused) {
                    voiceTransport.setRemoteAudioVolume(1.0f)
                }
            }
        }
    }

    private fun cancelCurrentTurnAndAudio() {
        val nextEpoch = audioEngine.hardCancel()
        activeAsrStrategy?.onInterrupt()
        liveUserCaptionId = null
        currentAssistantText = StringBuilder()
        voiceTransport.sendInterrupt()
        voiceTransport.setRemoteAudioVolume(1.0f)
        updateFsm {
            it.copy(
                isStreaming = false,
                isRemoteWebRtcSpeaking = false,
                isSoftPaused = false,
                userSpeaking = false,
            )
        }
        _state.update {
            it.copy(
                softPaused = false,
                playbackEpoch = nextEpoch,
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
