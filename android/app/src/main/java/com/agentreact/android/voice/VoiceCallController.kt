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
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.util.concurrent.ConcurrentLinkedQueue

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

data class CaptionEntry(
    val role: String, // "user" | "assistant"
    val text: String,
)

data class VoiceCallUiState(
    val active: Boolean = false,
    val visualState: CallVisualState = CallVisualState.OFF,
    val muted: Boolean = false,
    val audioRoute: AudioRoute = AudioRoute.SPEAKER,
    val amplitude: Float = 0f,
    val transportLabel: String = "WebSocket 全双工",
    val bargeInHint: String? = null,
    val error: String? = null,
    val captions: List<CaptionEntry> = emptyList(),
)

/**
 * 实时语音通话状态机：
 * 统筹原生硬件 AEC 音频引擎、前台保活服务、传输层（WebSocket / SSE / WebRTC）与两层智能打断。
 */
class VoiceCallController(
    private val context: Context,
    private val transportProvider: () -> VoiceTransport,
    private val prefsProvider: () -> AppPreferences,
    private val ensureThreadId: suspend () -> String,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val audioEngine = NativeAudioEngine(context)
    private val playbackQueue = ConcurrentLinkedQueue<Pair<ByteArray, String>>()

    private val _state = MutableStateFlow(VoiceCallUiState())
    val state: StateFlow<VoiceCallUiState> = _state.asStateFlow()

    private var activeTransport: VoiceTransport? = null
    private var activeThreadId: String? = null
    private var wsConnectJob: Job? = null
    private var activeTurnJob: Job? = null
    private var bargeInJob: Job? = null
    private var currentAssistantText = StringBuilder()

    @Volatile
    private var isStreaming = false

    @Volatile
    private var isPlaying = false

    fun startCall(initialThreadId: String?) {
        if (_state.value.active) return
        activeThreadId = initialThreadId
        val transport = transportProvider()
        activeTransport = transport
        _state.value = VoiceCallUiState(
            active = true,
            visualState = CallVisualState.CONNECTING,
            transportLabel = transport.transportLabel,
        )

        runCatching { VoiceCallForegroundService.start(context) }
        audioEngine.configureCommunicationAudio(AudioRoute.SPEAKER)
        audioEngine.setMuted(false)

        if (transport is WsVoiceTransport) {
            wsConnectJob?.cancel()
            wsConnectJob = scope.launch {
                val threadId = activeThreadId ?: runCatching { ensureThreadId() }.getOrElse { err ->
                    _state.update { it.copy(error = err.message ?: "无法创建会话") }
                    refreshVisualState(userSpeaking = false)
                    return@launch
                }
                activeThreadId = threadId
                transport.connect(
                    threadId = threadId,
                    prefs = prefsProvider(),
                    onEvent = { event ->
                        scope.launch { handleTransportEvent(event) }
                    },
                )
            }
        }

        audioEngine.startCapture(
            scope = scope,
            onAmplitude = { amp -> _state.update { it.copy(amplitude = amp) } },
            onSpeakingChanged = { speaking ->
                val aiActive = isStreaming || isPlaying
                if (aiActive && !_state.value.muted) {
                    // 播报期间检测到人声：柔和闪避音量不粗暴停播
                    audioEngine.setPlaybackVolume(if (speaking) 0.35f else 1.0f)
                }
                refreshVisualState(userSpeaking = speaking)
            },
            onPcmFrame = { pcm ->
                val ws = activeTransport as? WsVoiceTransport
                if (ws != null && !(isStreaming || isPlaying)) {
                    ws.sendPcmFrame(pcm)
                }
            },
            onUtteranceCaptured = { wavBytes, durationSec, rms ->
                scope.launch { handleUtterance(wavBytes, durationSec, rms) }
            },
        )
        refreshVisualState(userSpeaking = false)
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
        wsConnectJob?.cancel()
        wsConnectJob = null
        cancelCurrentTurnAndAudio()
        (activeTransport as? WsVoiceTransport)?.close()
        activeTransport = null
        bargeInJob?.cancel()
        bargeInJob = null
        audioEngine.release()
        runCatching { VoiceCallForegroundService.stop(context) }
        _state.value = VoiceCallUiState(active = false, visualState = CallVisualState.OFF)
    }

    private suspend fun handleUtterance(wavBytes: ByteArray, durationSec: Float, rms: Float) {
        if (!_state.value.active || _state.value.muted) return
        val aiActive = isStreaming || isPlaying
        val transport = activeTransport ?: transportProvider()

        if (aiActive) {
            // 第一层：声学门控，过滤短促杂音/咳嗽
            if (durationSec < 0.45f || rms < 0.018f) {
                audioEngine.setPlaybackVolume(1.0f)
                return
            }
            // 第二层：后台语义打断判定，期间不中断播报
            bargeInJob?.cancel()
            bargeInJob = scope.launch {
                _state.update { it.copy(visualState = CallVisualState.CHECKING_BARGE_IN) }
                val prefs = prefsProvider()
                val verdict = runCatching {
                    transport.evaluateBargeIn(
                        asrModelId = prefs.selectedAsrId,
                        wavBytes = wavBytes,
                        speakingContext = currentAssistantText.toString(),
                    )
                }.getOrNull()

                audioEngine.setPlaybackVolume(1.0f)
                if (verdict != null && verdict.action == "interrupt" && verdict.text.isNotBlank()) {
                    cancelCurrentTurnAndAudio()
                    _state.update { it.copy(bargeInHint = "已切换至新问题") }
                    if (transport is WsVoiceTransport) {
                        startWsTurn { transport.sendTextTurn(verdict.text) }
                    } else {
                        launchVoiceTurn(wavBytes = null, preTranscribedText = verdict.text)
                    }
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

        if (transport is WsVoiceTransport) {
            startWsTurn { transport.commitSpeech() }
        } else {
            launchVoiceTurn(wavBytes = wavBytes, preTranscribedText = null)
        }
    }

    private fun startWsTurn(trigger: () -> Unit) {
        isStreaming = true
        currentAssistantText = StringBuilder()
        _state.update { it.copy(error = null) }
        refreshVisualState(userSpeaking = false)
        trigger()
    }

    private fun launchVoiceTurn(wavBytes: ByteArray?, preTranscribedText: String?) {
        cancelCurrentTurnAndAudio()
        isStreaming = true
        currentAssistantText = StringBuilder()
        _state.update { it.copy(error = null) }
        refreshVisualState(userSpeaking = false)

        activeTurnJob = scope.launch {
            val threadId = activeThreadId ?: runCatching { ensureThreadId() }.getOrElse { err ->
                isStreaming = false
                _state.update { it.copy(error = err.message ?: "无法创建会话") }
                refreshVisualState(userSpeaking = false)
                return@launch
            }
            activeThreadId = threadId
            val prefs = prefsProvider()
            val req = VoiceTurnRequest(
                threadId = threadId,
                asrModelId = prefs.selectedAsrId,
                voiceId = if (prefs.selectedVoiceIsSystem) null else prefs.selectedVoiceId,
                systemModelId = if (prefs.selectedVoiceIsSystem) prefs.selectedVoiceId else null,
                speed = prefs.speechSpeed,
                kbIds = prefs.mountedKbIds,
                wavBytes = wavBytes,
                preTranscribedText = preTranscribedText,
            )

            (activeTransport ?: transportProvider()).streamTurn(req).collect { event ->
                handleTransportEvent(event)
            }
            isStreaming = false
            refreshVisualState(userSpeaking = false)
        }
    }

    private fun handleTransportEvent(event: VoiceTransportEvent) {
        when (event) {
            is VoiceTransportEvent.Transcript -> appendCaption("user", event.text)
            is VoiceTransportEvent.AssistantToken -> {
                currentAssistantText.append(event.delta)
                upsertLatestAssistantCaption(currentAssistantText.toString())
            }
            is VoiceTransportEvent.AudioChunk -> {
                playbackQueue.add(event.bytes to event.mediaType)
                drainPlaybackQueue()
            }
            is VoiceTransportEvent.AudioAbort -> {
                playbackQueue.clear()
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
        if (isPlaying) return
        val next = playbackQueue.poll() ?: run {
            refreshVisualState(userSpeaking = false)
            return
        }
        isPlaying = true
        refreshVisualState(userSpeaking = false)
        audioEngine.playEncodedChunk(next.first, next.second) {
            scope.launch {
                isPlaying = false
                drainPlaybackQueue()
            }
        }
    }

    private fun cancelCurrentTurnAndAudio() {
        activeTurnJob?.cancel()
        activeTurnJob = null
        (activeTransport ?: transportProvider()).cancelActiveTurn()
        playbackQueue.clear()
        audioEngine.stopPlayback()
        audioEngine.setPlaybackVolume(1.0f)
        isStreaming = false
        isPlaying = false
    }

    private fun appendCaption(role: String, text: String) {
        _state.update { state ->
            state.copy(captions = (state.captions + CaptionEntry(role, text)).takeLast(24))
        }
    }

    private fun upsertLatestAssistantCaption(fullText: String) {
        _state.update { state ->
            val list = state.captions.toMutableList()
            if (list.isNotEmpty() && list.last().role == "assistant") {
                list[list.lastIndex] = CaptionEntry("assistant", fullText)
            } else {
                list.add(CaptionEntry("assistant", fullText))
            }
            state.copy(captions = list.takeLast(24))
        }
    }

    private fun refreshVisualState(userSpeaking: Boolean) {
        val current = _state.value
        if (!current.active) return
        val next = when {
            current.muted -> CallVisualState.MUTED
            bargeInJob?.isActive == true -> CallVisualState.CHECKING_BARGE_IN
            isPlaying -> CallVisualState.SPEAKING
            isStreaming -> CallVisualState.THINKING
            userSpeaking -> CallVisualState.LISTENING_ACTIVE
            else -> CallVisualState.LISTENING_IDLE
        }
        _state.update { it.copy(visualState = next) }
    }
}
