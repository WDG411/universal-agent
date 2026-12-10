package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.audio.NativeAudioEngine
import com.agentreact.android.core.network.AppPreferences
import kotlinx.coroutines.CoroutineDispatcher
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
 * 显式不可变通话状态机内核：
 * 将原分散的 @Volatile wsConnected / isStreaming / isPlaying / AtomicInteger pendingPcmChunks
 * 统一收口为单一原子状态快照，杜绝跨线程竞态与视觉状态漂移。
 */
internal data class CallSessionFsm(
    val active: Boolean = false,
    val wsConnected: Boolean = false,
    val muted: Boolean = false,
    val isStreaming: Boolean = false,
    val pendingPcmChunks: Int = 0,
    val isPlayingEncoded: Boolean = false,
    val checkingBargeIn: Boolean = false,
    val userSpeaking: Boolean = false,
) {
    val isPlaying: Boolean
        get() = pendingPcmChunks > 0 || isPlayingEncoded

    val isAiActive: Boolean
        get() = isStreaming || isPlaying

    val canStreamUserPcm: Boolean
        get() = active && wsConnected && !muted && !isAiActive

    fun deriveVisualState(): CallVisualState = when {
        !active -> CallVisualState.OFF
        muted -> CallVisualState.MUTED
        !wsConnected -> CallVisualState.CONNECTING
        checkingBargeIn -> CallVisualState.CHECKING_BARGE_IN
        isPlaying -> CallVisualState.SPEAKING
        isStreaming -> CallVisualState.THINKING
        userSpeaking -> CallVisualState.LISTENING_ACTIVE
        else -> CallVisualState.LISTENING_IDLE
    }
}

/**
 * 实时语音通话控制器（基于显式 FSM 与可测试端口注入）：
 * - 通过构造参数注入 [VoiceTransport]、[VoiceAudioPort]、[CallForegroundGuard] 与 [BargeInEvaluator]；
 * - 全部状态迁移通过 [updateFsm] 原子演进并同步投影至 [VoiceCallUiState]。
 */
class VoiceCallController(
    private val voiceTransport: VoiceTransport,
    private val audioPort: VoiceAudioPort,
    private val foregroundGuard: CallForegroundGuard,
    private val bargeInEvaluator: BargeInEvaluator,
    private val prefsProvider: () -> AppPreferences,
    private val ensureThreadId: suspend () -> String,
    dispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
) {
    private val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private val playbackQueue = ConcurrentLinkedQueue<Pair<ByteArray, String>>()

    private val fsm = MutableStateFlow(CallSessionFsm())
    private val _state = MutableStateFlow(VoiceCallUiState())
    val state: StateFlow<VoiceCallUiState> = _state.asStateFlow()

    private var activeThreadId: String? = null
    private var wsConnectJob: Job? = null
    private var bargeInJob: Job? = null
    private var currentAssistantText = StringBuilder()

    fun startCall(initialThreadId: String?) {
        if (fsm.value.active) return
        activeThreadId = initialThreadId
        playbackQueue.clear()
        currentAssistantText = StringBuilder()

        fsm.value = CallSessionFsm(active = true)
        _state.value = VoiceCallUiState(
            active = true,
            visualState = CallVisualState.CONNECTING,
        )

        foregroundGuard.start()
        audioPort.configureCommunicationAudio(AudioRoute.SPEAKER)
        audioPort.setMuted(false)

        wsConnectJob?.cancel()
        wsConnectJob = scope.launch {
            val threadId = activeThreadId ?: runCatching { ensureThreadId() }.getOrElse { err ->
                _state.update { it.copy(error = err.message ?: "无法创建会话") }
                return@launch
            }
            if (!fsm.value.active) return@launch
            activeThreadId = threadId
            voiceTransport.connect(
                threadId = threadId,
                prefs = prefsProvider(),
                onEvent = { event ->
                    scope.launch { handleTransportEvent(event) }
                },
            )
        }

        audioPort.startCapture(
            scope = scope,
            onAmplitude = { amp -> _state.update { it.copy(amplitude = amp) } },
            onSpeakingChanged = { speaking ->
                val snapshot = updateFsm { it.copy(userSpeaking = speaking) }
                if (snapshot.isAiActive && !snapshot.muted) {
                    audioPort.setPlaybackVolume(if (speaking) 0.35f else 1.0f)
                }
            },
            onPcmFrame = { pcm ->
                if (fsm.value.canStreamUserPcm) {
                    voiceTransport.sendPcmFrame(pcm)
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
        val nextMuted = !fsm.value.muted
        audioPort.setMuted(nextMuted)
        if (nextMuted) audioPort.setPlaybackVolume(1.0f)
        updateFsm { it.copy(muted = nextMuted, userSpeaking = false) }
        _state.update { it.copy(muted = nextMuted) }
    }

    fun cycleAudioRoute() {
        val next = when (_state.value.audioRoute) {
            AudioRoute.SPEAKER -> AudioRoute.EARPIECE
            AudioRoute.EARPIECE -> AudioRoute.BLUETOOTH
            AudioRoute.BLUETOOTH -> AudioRoute.SPEAKER
        }
        audioPort.configureCommunicationAudio(next)
        _state.update { it.copy(audioRoute = next) }
    }

    fun manualInterrupt() {
        bargeInJob?.cancel()
        bargeInJob = null
        cancelCurrentTurnAndAudio()
        _state.update { it.copy(bargeInHint = "已手动打断") }
    }

    fun hangUp() {
        wsConnectJob?.cancel()
        wsConnectJob = null
        bargeInJob?.cancel()
        bargeInJob = null
        scope.coroutineContext.cancelChildren()
        cancelCurrentTurnAndAudio()
        voiceTransport.close()
        audioPort.release()
        foregroundGuard.stop()
        fsm.value = CallSessionFsm(active = false)
        _state.value = VoiceCallUiState(active = false, visualState = CallVisualState.OFF)
    }

    private suspend fun handleUtterance(wavBytes: ByteArray, durationSec: Float, rms: Float) {
        val snapshot = fsm.value
        if (!snapshot.active || snapshot.muted || !snapshot.wsConnected) return

        if (snapshot.isAiActive) {
            if (durationSec < 0.45f || rms < 0.018f) {
                audioPort.setPlaybackVolume(1.0f)
                return
            }
            bargeInJob?.cancel()
            bargeInJob = scope.launch {
                updateFsm { it.copy(checkingBargeIn = true) }
                val prefs = prefsProvider()
                val verdict = runCatching {
                    bargeInEvaluator.evaluate(
                        asrModelId = prefs.selectedAsrId,
                        wavBytes = wavBytes,
                        speakingContext = currentAssistantText.toString(),
                    )
                }.getOrNull()

                if (!fsm.value.active) return@launch
                audioPort.setPlaybackVolume(1.0f)
                if (verdict != null && verdict.action == "interrupt" && verdict.text.isNotBlank()) {
                    cancelCurrentTurnAndAudio()
                    _state.update { it.copy(bargeInHint = "已切换至新问题") }
                    startWsTurn { voiceTransport.sendTextTurn(verdict.text) }
                } else {
                    val ignored = verdict?.text?.take(12).orEmpty()
                    if (ignored.isNotBlank()) {
                        _state.update { it.copy(bargeInHint = "已忽略附和「$ignored」") }
                    }
                    updateFsm { it.copy(checkingBargeIn = false, userSpeaking = false) }
                }
            }
            return
        }

        startWsTurn { voiceTransport.commitSpeech() }
    }

    private fun startWsTurn(trigger: () -> Unit) {
        currentAssistantText = StringBuilder()
        updateFsm {
            it.copy(
                isStreaming = true,
                checkingBargeIn = false,
                userSpeaking = false,
            )
        }
        _state.update { it.copy(error = null, bargeInHint = null) }
        trigger()
    }

    private fun parsePcmSampleRate(mediaType: String): Int {
        val match = Regex("rate=(\\d+)", RegexOption.IGNORE_CASE).find(mediaType)
        return match?.groupValues?.getOrNull(1)?.toIntOrNull()?.coerceIn(8_000, 48_000)
            ?: NativeAudioEngine.DEFAULT_PCM_PLAYBACK_RATE
    }

    private fun handleTransportEvent(event: VoiceTransportEvent) {
        if (!fsm.value.active) return
        when (event) {
            is VoiceTransportEvent.Connected -> {
                updateFsm { it.copy(wsConnected = true, userSpeaking = false) }
                _state.update { it.copy(error = null) }
            }
            is VoiceTransportEvent.Transcript -> appendCaption(CaptionRole.USER, event.text)
            is VoiceTransportEvent.AssistantToken -> {
                currentAssistantText.append(event.delta)
                upsertLatestAssistantCaption(currentAssistantText.toString())
            }
            is VoiceTransportEvent.AudioChunk -> {
                if (event.mediaType.startsWith("audio/pcm", ignoreCase = true)) {
                    val sampleRate = parsePcmSampleRate(event.mediaType)
                    updateFsm { it.copy(pendingPcmChunks = it.pendingPcmChunks + 1, userSpeaking = false) }
                    audioPort.writePcmChunk(event.bytes, sampleRate) {
                        scope.launch {
                            if (!fsm.value.active) return@launch
                            updateFsm { cur ->
                                cur.copy(
                                    pendingPcmChunks = (cur.pendingPcmChunks - 1).coerceAtLeast(0),
                                    userSpeaking = false,
                                )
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
                audioPort.stopPlayback()
                updateFsm {
                    it.copy(
                        pendingPcmChunks = 0,
                        isPlayingEncoded = false,
                        userSpeaking = false,
                    )
                }
            }
            is VoiceTransportEvent.Error -> {
                _state.update { it.copy(error = event.message) }
            }
            is VoiceTransportEvent.Done -> {
                updateFsm { it.copy(isStreaming = false, userSpeaking = false) }
            }
        }
    }

    private fun drainPlaybackQueue() {
        val snapshot = fsm.value
        if (!snapshot.active || snapshot.isPlayingEncoded) return
        val next = playbackQueue.poll() ?: run {
            updateFsm { it.copy(userSpeaking = false) }
            return
        }
        updateFsm { it.copy(isPlayingEncoded = true, userSpeaking = false) }
        audioPort.playEncodedChunk(next.first, next.second) {
            scope.launch {
                if (!fsm.value.active) return@launch
                updateFsm { it.copy(isPlayingEncoded = false) }
                drainPlaybackQueue()
            }
        }
    }

    private fun cancelCurrentTurnAndAudio() {
        voiceTransport.sendInterrupt()
        playbackQueue.clear()
        audioPort.stopPlayback()
        audioPort.setPlaybackVolume(1.0f)
        updateFsm {
            it.copy(
                isStreaming = false,
                pendingPcmChunks = 0,
                isPlayingEncoded = false,
                checkingBargeIn = false,
                userSpeaking = false,
            )
        }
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

    private fun updateFsm(transform: (CallSessionFsm) -> CallSessionFsm): CallSessionFsm {
        var latest = fsm.value
        fsm.update { current ->
            transform(current).also { latest = it }
        }
        if (latest.active) {
            _state.update { it.copy(visualState = latest.deriveVisualState()) }
        }
        return latest
    }
}
