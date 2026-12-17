package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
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
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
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
        !connected -> CallVisualState.CONNECTING
        reconnecting -> CallVisualState.RECONNECTING
        muted -> CallVisualState.MUTED
        isSoftPaused -> CallVisualState.SOFT_PAUSED
        isPlaying -> CallVisualState.SPEAKING
        isStreaming -> CallVisualState.THINKING
        userSpeaking -> CallVisualState.LISTENING_ACTIVE
        else -> CallVisualState.LISTENING_IDLE
    }
}

/**
 * 实时语音通话控制器（纯 LiveKit WebRTC + 双阶段柔和打断）：
 * - 下行 TTS 固定走服务端指定音色（绝不静默跨音色/跨引擎回退）；
 * - 支持双阶段柔和打断：`soft_pause`（静音暂停远端播放）→ `resume_playback`（恢复远端播放）或 `hard_cancel`（中止当前轮次）；
 * - 实时渲染服务端的流式字幕（`PartialTranscript` → `Transcript`）。
 */
class VoiceCallController(
    private val voiceTransport: VoiceTransport,
    private val foregroundGuard: CallForegroundGuard,
    private val prefsProvider: () -> AppPreferences,
    private val ensureThreadId: suspend () -> String,
    private val knowledgeEnabledProvider: () -> Boolean = { true },
    dispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
    private val nowMsProvider: () -> Long = { System.currentTimeMillis() },
) {
    companion object {
        internal const val AMPLITUDE_THROTTLE_MS = 50L
        internal const val AMPLITUDE_CHANGE_THRESHOLD = 0.02f
        internal const val SESSION_READY_TIMEOUT_MS = 8_000L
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
    private var sessionReadyFallbackJob: Job? = null
    private var currentAssistantText = StringBuilder()
    private var liveUserCaptionId: Long? = null

    fun startCall(initialThreadId: String?) {
        if (fsm.value.active) return
        activeThreadId = initialThreadId
        currentAssistantText = StringBuilder()
        liveUserCaptionId = null

        val rawPrefs = prefsProvider()
        val prefs = if (knowledgeEnabledProvider()) rawPrefs else rawPrefs.copy(mountedKbIds = emptySet())

        emitAmplitude(0f, force = true)
        fsm.value = CallSessionFsm(active = true)
        _state.value = VoiceCallUiState(
            active = true,
            visualState = CallVisualState.CONNECTING,
            transportLabel = "WebRTC · 服务端语音识别",
        )

        foregroundGuard.start()
        voiceTransport.setAudioRoute(AudioRoute.SPEAKER)

        connectJob?.cancel()
        connectJob = scope.launch {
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
                onEvent = { event ->
                    scope.launch { handleTransportEvent(event) }
                },
            )
        }
    }

    /**
     * 通话中同步音色/语速/知识库到服务端。
     */
    fun onPreferencesChanged(prefs: AppPreferences) {
        if (!fsm.value.active) return
        val effective = if (knowledgeEnabledProvider()) prefs else prefs.copy(mountedKbIds = emptySet())
        voiceTransport.updateSessionConfig(effective)
    }

    fun toggleMute() {
        val nextMuted = !fsm.value.muted
        voiceTransport.setMuted(nextMuted)
        if (nextMuted) {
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

    fun hangUp(terminalError: String? = null) {
        connectJob?.cancel()
        connectJob = null
        sessionReadyFallbackJob?.cancel()
        sessionReadyFallbackJob = null
        liveUserCaptionId = null
        scope.coroutineContext.cancelChildren()
        voiceTransport.sendInterrupt()
        voiceTransport.setRemoteAudioVolume(1.0f)
        voiceTransport.close()
        foregroundGuard.stop()
        emitAmplitude(0f, force = true)
        fsm.value = CallSessionFsm(active = false)
        _state.value = VoiceCallUiState(
            active = false,
            visualState = CallVisualState.OFF,
            error = terminalError,
        )
    }

    fun release() {
        hangUp()
        voiceTransport.release()
        scope.cancel()
    }

    private fun handleTransportEvent(event: VoiceTransportEvent) {
        if (!fsm.value.active) return
        when (event) {
            is VoiceTransportEvent.Connected -> {
                // 严格等待服务端订阅上行音轨并下发 SessionReady 后再进入 LISTENING_IDLE；
                // 若超时仍未收到 SessionReady，严禁假装连接就绪，明确报错并清理房间。
                _state.update { it.copy(error = null) }
                if (!fsm.value.connected) {
                    sessionReadyFallbackJob?.cancel()
                    sessionReadyFallbackJob = scope.launch {
                        delay(SESSION_READY_TIMEOUT_MS)
                        if (fsm.value.active && !fsm.value.connected) {
                            hangUp(terminalError = "语音服务响应超时，未收到服务端就绪信号")
                        }
                    }
                }
            }
            is VoiceTransportEvent.SessionReady -> {
                sessionReadyFallbackJob?.cancel()
                sessionReadyFallbackJob = null
                updateFsm { it.copy(connected = true, reconnecting = false) }
                _state.update { it.copy(error = null) }
            }
            is VoiceTransportEvent.Reconnecting -> {
                emitAmplitude(0f, force = true)
                voiceTransport.setRemoteAudioVolume(1.0f)
                updateFsm {
                    it.copy(
                        reconnecting = true,
                        isStreaming = false,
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
            is VoiceTransportEvent.Disconnected -> {
                connectJob?.cancel()
                connectJob = null
                sessionReadyFallbackJob?.cancel()
                sessionReadyFallbackJob = null
                liveUserCaptionId = null
                currentAssistantText = StringBuilder()
                voiceTransport.setRemoteAudioVolume(1.0f)
                voiceTransport.close()
                foregroundGuard.stop()
                emitAmplitude(0f, force = true)
                val latest = fsm.updateAndGet {
                    it.copy(
                        active = false,
                        connected = false,
                        reconnecting = false,
                        isStreaming = false,
                        isRemoteWebRtcSpeaking = false,
                        isSoftPaused = false,
                        userSpeaking = false,
                    )
                }
                _state.update {
                    it.copy(
                        active = false,
                        visualState = latest.deriveVisualState(),
                        softPaused = false,
                        error = event.reason?.takeIf { msg -> msg.isNotBlank() } ?: it.error,
                    )
                }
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
                if (!fsm.value.isAiActive) return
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
                if (!fsm.value.isSoftPaused) return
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
                        bargeInHint = "已打断",
                    )
                }
            }
            is VoiceTransportEvent.AssistantToken -> {
                currentAssistantText.append(event.delta)
                upsertLatestAssistantCaption(currentAssistantText.toString())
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
                _state.update { it.copy(transportLabel = event.label) }
                voiceTransport.setAudioRoute(_state.value.audioRoute)
            }
            is VoiceTransportEvent.LocalAmplitudeChanged -> {
                emitAmplitude(event.amplitude)
            }
            is VoiceTransportEvent.LocalAudioState -> {
                emitAmplitude(event.amplitude, force = true)
                val snapshot = updateFsm { it.copy(userSpeaking = event.speaking) }
                if (snapshot.isAiActive && !snapshot.muted && !snapshot.isSoftPaused) {
                    voiceTransport.setRemoteAudioVolume(if (event.speaking) 0.2f else 1.0f)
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
