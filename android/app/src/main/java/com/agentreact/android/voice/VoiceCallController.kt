package com.agentreact.android.voice

import android.content.Context
import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.audio.NativeAudioEngine
import com.agentreact.android.core.audio.VoiceCallForegroundService
import com.agentreact.android.core.network.AppPreferences
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.atomic.AtomicInteger

enum class CallVisualState {
    OFF,
    CONNECTING,
    MUTED,
    LISTENING_IDLE,
    LISTENING_ACTIVE,
    THINKING,
    SPEAKING,
    CHECKING_BARGE_IN,
}

enum class CaptionRole {
    USER,
    ASSISTANT,
}

data class CaptionEntry(
    val role: CaptionRole,
    val text: String,
)

data class VoiceCallUiState(
    val active: Boolean = false,
    val visualState: CallVisualState = CallVisualState.OFF,
    val muted: Boolean = false,
    val audioRoute: AudioRoute = AudioRoute.SPEAKER,
    val amplitude: Float = 0f,
    val bargeInHint: String? = null,
    val error: String? = null,
    val captions: List<CaptionEntry> = emptyList(),
)

/**
 * 实时语音通话状态机：
 * 统筹原生硬件 AEC 音频引擎、前台保活服务、全双工 WebSocket 通道与两层智能打断。
 */
class VoiceCallController(
    private val context: Context,
    private val wsTransport: WsVoiceTransport,
    private val prefsProvider: () -> AppPreferences,
    private val ensureThreadId: suspend () -> String,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val audioEngine = NativeAudioEngine(context)
    private val playbackQueue = ConcurrentLinkedQueue<Pair<ByteArray, String>>()
    private val pendingPcmChunks = AtomicInteger(0)

    private val _state = MutableStateFlow(VoiceCallUiState())
    val state: StateFlow<VoiceCallUiState> = _state.asStateFlow()

    private var activeThreadId: String? = null
    private var wsConnectJob: Job? = null
    private var bargeInJob: Job? = null
    private var currentAssistantText = StringBuilder()

    @Volatile
    private var wsConnected = false

    @Volatile
    private var isStreaming = false

    @Volatile
    private var isPlaying = false

    fun startCall(initialThreadId: String?) {
        if (_state.value.active) return
        activeThreadId = initialThreadId
        wsConnected = false
        pendingPcmChunks.set(0)
        _state.value = VoiceCallUiState(
            active = true,
            visualState = CallVisualState.CONNECTING,
        )

        runCatching { VoiceCallForegroundService.start(context) }
        audioEngine.configureCommunicationAudio(AudioRoute.SPEAKER)
        audioEngine.setMuted(false)

        wsConnectJob?.cancel()
        wsConnectJob = scope.launch {
            val threadId = activeThreadId ?: runCatching { ensureThreadId() }.getOrElse { err ->
                _state.update { it.copy(error = err.message ?: "无法创建会话") }
                return@launch
            }
            if (!_state.value.active) return@launch
            activeThreadId = threadId
            wsTransport.connect(
                threadId = threadId,
                prefs = prefsProvider(),
                onEvent = { event ->
                    scope.launch { handleTransportEvent(event) }
                },
            )
        }

        audioEngine.startCapture(
            scope = scope,
            onAmplitude = { amp -> _state.update { it.copy(amplitude = amp) } },
            onSpeakingChanged = { speaking ->
                val aiActive = isStreaming || isPlaying
                if (aiActive && !_state.value.muted) {
                    audioEngine.setPlaybackVolume(if (speaking) 0.35f else 1.0f)
                }
                refreshVisualState(userSpeaking = speaking)
            },
            onPcmFrame = { pcm ->
                if (wsConnected && !(isStreaming || isPlaying)) {
                    wsTransport.sendPcmFrame(pcm)
                }
            },
            onError = { msg ->
                _state.update { it.copy(error = msg) }
            },
            onUtteranceCaptured = { wavBytes, durationSec, rms ->
                scope.launch { handleUtterance(wavBytes, durationSec, rms) }
            },
        )
    }

    fun toggleMute() {
        val nextMuted = !_state.value.muted
        audioEngine.setMuted(nextMuted)
        if (nextMuted) audioEngine.setPlaybackVolume(1.0f)
        _state.update { it.copy(muted = nextMuted) }
        refreshVisualState(userSpeaking = false)
    }

    fun cycleAudioRoute() {
        val next = when (_state.value.audioRoute) {
            AudioRoute.SPEAKER -> AudioRoute.EARPIECE
            AudioRoute.EARPIECE -> AudioRoute.BLUETOOTH
            AudioRoute.BLUETOOTH -> AudioRoute.SPEAKER
        }
        audioEngine.configureCommunicationAudio(next)
        _state.update { it.copy(audioRoute = next) }
    }

    fun manualInterrupt() {
        cancelCurrentTurnAndAudio()
        _state.update { it.copy(bargeInHint = "已手动打断") }
        refreshVisualState(userSpeaking = false)
    }

    fun hangUp() {
        wsConnected = false
        wsConnectJob?.cancel()
        wsConnectJob = null
        bargeInJob?.cancel()
        bargeInJob = null
        scope.coroutineContext.cancelChildren()
        cancelCurrentTurnAndAudio()
        wsTransport.close()
        audioEngine.release()
        runCatching { VoiceCallForegroundService.stop(context) }
        _state.value = VoiceCallUiState(active = false, visualState = CallVisualState.OFF)
    }

    private suspend fun handleUtterance(wavBytes: ByteArray, durationSec: Float, rms: Float) {
        if (!_state.value.active || _state.value.muted || !wsConnected) return
        val aiActive = isStreaming || isPlaying

        if (aiActive) {
            if (durationSec < 0.45f || rms < 0.018f) {
                audioEngine.setPlaybackVolume(1.0f)
                return
            }
            bargeInJob?.cancel()
            bargeInJob = scope.launch {
                _state.update { it.copy(visualState = CallVisualState.CHECKING_BARGE_IN) }
                val prefs = prefsProvider()
                val verdict = runCatching {
                    wsTransport.evaluateBargeIn(
                        asrModelId = prefs.selectedAsrId,
                        wavBytes = wavBytes,
                        speakingContext = currentAssistantText.toString(),
                    )
                }.getOrNull()

                if (!_state.value.active) return@launch
                audioEngine.setPlaybackVolume(1.0f)
                if (verdict != null && verdict.action == "interrupt" && verdict.text.isNotBlank()) {
                    cancelCurrentTurnAndAudio()
                    _state.update { it.copy(bargeInHint = "已切换至新问题") }
                    startWsTurn { wsTransport.sendTextTurn(verdict.text) }
                } else {
                    val ignored = verdict?.text?.take(12).orEmpty()
                    if (ignored.isNotBlank()) {
                        _state.update { it.copy(bargeInHint = "已忽略附和「$ignored」") }
                    }
                    refreshVisualState(userSpeaking = false)
                }
            }
            return
        }

        startWsTurn { wsTransport.commitSpeech() }
    }

    private fun startWsTurn(trigger: () -> Unit) {
        isStreaming = true
        currentAssistantText = StringBuilder()
        _state.update { it.copy(error = null, bargeInHint = null) }
        refreshVisualState(userSpeaking = false)
        trigger()
    }

    private fun parsePcmSampleRate(mediaType: String): Int {
        val match = Regex("rate=(\\d+)", RegexOption.IGNORE_CASE).find(mediaType)
        return match?.groupValues?.getOrNull(1)?.toIntOrNull()?.coerceIn(8_000, 48_000)
            ?: NativeAudioEngine.DEFAULT_PCM_PLAYBACK_RATE
    }

    private fun handleTransportEvent(event: VoiceTransportEvent) {
        if (!_state.value.active) return
        when (event) {
            is VoiceTransportEvent.Connected -> {
                wsConnected = true
                _state.update { it.copy(error = null) }
                refreshVisualState(userSpeaking = false)
            }
            is VoiceTransportEvent.Transcript -> appendCaption(CaptionRole.USER, event.text)
            is VoiceTransportEvent.AssistantToken -> {
                currentAssistantText.append(event.delta)
                upsertLatestAssistantCaption(currentAssistantText.toString())
            }
            is VoiceTransportEvent.AudioChunk -> {
                if (event.mediaType.startsWith("audio/pcm", ignoreCase = true)) {
                    val sampleRate = parsePcmSampleRate(event.mediaType)
                    pendingPcmChunks.incrementAndGet()
                    isPlaying = true
                    refreshVisualState(userSpeaking = false)
                    audioEngine.writePcmChunk(event.bytes, sampleRate) {
                        scope.launch {
                            if (!_state.value.active) return@launch
                            val remaining = pendingPcmChunks.decrementAndGet().coerceAtLeast(0)
                            if (remaining == 0 && playbackQueue.isEmpty()) {
                                isPlaying = false
                                refreshVisualState(userSpeaking = false)
                            }
                        }
                    }
                } else {
                    playbackQueue.add(event.bytes to event.mediaType)
                    drainPlaybackQueue()
                }
            }
            is VoiceTransportEvent.AudioAbort -> {
                playbackQueue.clear()
                pendingPcmChunks.set(0)
                audioEngine.stopPlayback()
                isPlaying = false
                refreshVisualState(userSpeaking = false)
            }
            is VoiceTransportEvent.Error -> {
                _state.update { it.copy(error = event.message) }
            }
            is VoiceTransportEvent.Done -> {
                isStreaming = false
                refreshVisualState(userSpeaking = false)
            }
        }
    }

    private fun drainPlaybackQueue() {
        if (!_state.value.active || isPlaying) return
        val next = playbackQueue.poll() ?: run {
            refreshVisualState(userSpeaking = false)
            return
        }
        isPlaying = true
        refreshVisualState(userSpeaking = false)
        audioEngine.playEncodedChunk(next.first, next.second) {
            scope.launch {
                if (!_state.value.active) return@launch
                isPlaying = false
                drainPlaybackQueue()
            }
        }
    }

    private fun cancelCurrentTurnAndAudio() {
        wsTransport.sendInterrupt()
        playbackQueue.clear()
        pendingPcmChunks.set(0)
        audioEngine.stopPlayback()
        audioEngine.setPlaybackVolume(1.0f)
        isStreaming = false
        isPlaying = false
    }

    private fun appendCaption(role: CaptionRole, text: String) {
        _state.update { state ->
            state.copy(captions = (state.captions + CaptionEntry(role, text)).takeLast(24))
        }
    }

    private fun upsertLatestAssistantCaption(fullText: String) {
        _state.update { state ->
            val list = state.captions.toMutableList()
            if (list.isNotEmpty() && list.last().role == CaptionRole.ASSISTANT) {
                list[list.lastIndex] = CaptionEntry(CaptionRole.ASSISTANT, fullText)
            } else {
                list.add(CaptionEntry(CaptionRole.ASSISTANT, fullText))
            }
            state.copy(captions = list.takeLast(24))
        }
    }

    private fun refreshVisualState(userSpeaking: Boolean) {
        val current = _state.value
        if (!current.active) return
        val next = when {
            current.muted -> CallVisualState.MUTED
            !wsConnected -> CallVisualState.CONNECTING
            bargeInJob?.isActive == true -> CallVisualState.CHECKING_BARGE_IN
            isPlaying -> CallVisualState.SPEAKING
            isStreaming -> CallVisualState.THINKING
            userSpeaking -> CallVisualState.LISTENING_ACTIVE
            else -> CallVisualState.LISTENING_IDLE
        }
        _state.update { it.copy(visualState = next) }
    }
}
